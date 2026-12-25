//! macOS in-app updates (#188): the release's `Wraithgrid-<ver>-mac-<arch>.zip` (made by
//! `app-rs/packaging/macos/package.sh` with `ditto`) replaces the installed `Wraithgrid.app`.
//!
//! No Developer ID is needed: that was Squirrel.Mac's rule, and this is our own updater. The zip
//! is downloaded by the app itself, so it never gets `com.apple.quarantine` and Gatekeeper
//! doesn't look at it; an ad-hoc signed app replacing an ad-hoc signed app is allowed (Apple
//! Silicon only needs signed code, which package.sh does).
//!
//! The steps (`install`): unzip next to the bundle (same disk, so the swap is a rename), check the
//! new app's signature, move the old app aside, move the new one in, and only then delete the old
//! one; any failure puts the old one back. A folder we can't write to (an admin's /Applications)
//! does the same steps once as admin through `osascript`. A copy macOS runs from a random
//! read-only path (App Translocation: opened from the dmg or Downloads) changes nothing and asks
//! to be moved to Applications. Commands run through an injected runner, so all of this is
//! tested on any OS with real folders.

use std::path::{Path, PathBuf};
use wraithgrid_i18n::mark;

/// Shown for a translocated copy; nothing is downloaded or changed.
pub const MOVE_TO_APPLICATIONS: &str = mark!("Move Wraithgrid to Applications, then update.");
/// Shown when the swap failed: the old app is back and still works.
pub const SWAP_FAILED: &str = mark!(
    "The update could not be installed. Wraithgrid is unchanged; download the new version instead."
);
/// The admin password was refused (or the prompt cancelled): download it by hand instead.
pub const ADMIN_REFUSED: &str =
    mark!("Wraithgrid needs your password to replace itself in this folder. Download the new version instead.");

/// The `.app` this executable runs from (`…/Wraithgrid.app/Contents/MacOS/wraithgrid`); None for
/// a build run from `target/` (those stay manual).
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let is_app = app
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"));
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && is_app)
        .then(|| app.to_path_buf())
}

/// App Translocation: macOS runs a quarantined app opened from the dmg or Downloads from a
/// random read-only folder; replacing that copy would replace nothing the user keeps.
pub fn is_translocated(bundle: &Path) -> bool {
    bundle
        .components()
        .any(|c| c.as_os_str() == "AppTranslocation")
}

/// The release file for this Mac: Apple Silicon or Intel.
pub fn asset_name(version: &str, arm: bool) -> String {
    format!(
        "Wraithgrid-{version}-mac-{}.zip",
        if arm { "arm64" } else { "x64" }
    )
}

/// Runs a command (program, args); Err carries what it said, or why it didn't run.
pub type Runner<'a> = &'a dyn Fn(&str, &[String]) -> Result<(), String>;

/// The usual runner: the program's exit status.
pub fn run(program: &str, args: &[String]) -> Result<(), String> {
    match std::process::Command::new(program).args(args).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!(
            "{program} exited with {}: {}",
            o.status,
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => Err(format!("{program}: {e}")),
    }
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// The only `.app` in a folder (the zip holds `Wraithgrid.app`, made with `--keepParent`).
fn app_in(dir: &Path) -> Option<PathBuf> {
    let mut apps = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "app") && p.is_dir());
    let first = apps.next()?;
    apps.next().is_none().then_some(first)
}

/// Where the old app waits while the new one moves in.
fn backup_of(bundle: &Path) -> PathBuf {
    let name = bundle
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Wraithgrid.app".into());
    bundle.with_file_name(format!(".{name}.old-{}", std::process::id()))
}

/// How the update went.
#[derive(Debug, PartialEq, Eq)]
pub enum Installed {
    /// Done by this process.
    Yes,
    /// Done by the admin prompt's script.
    AsAdmin,
}

/// Replaces `bundle` with the app in the downloaded `zip`. On any Err the old app is in place.
pub fn install(zip: &Path, bundle: &Path, run: Runner) -> Result<Installed, String> {
    install_with(zip, bundle, run, &|a, b| std::fs::rename(a, b))
}

/// Moves a folder (a rename on one disk).
type Mover<'a> = &'a dyn Fn(&Path, &Path) -> std::io::Result<()>;

fn install_with(zip: &Path, bundle: &Path, run: Runner, mv: Mover) -> Result<Installed, String> {
    if is_translocated(bundle) {
        return Err(MOVE_TO_APPLICATIONS.into());
    }
    let parent = bundle.parent().ok_or(SWAP_FAILED)?;
    // Unzipped next to the bundle: the same disk, so moving it in is a rename.
    let staging = parent.join(format!(".wraithgrid-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    match std::fs::create_dir(&staging) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            return install_as_admin(zip, bundle, run)
        }
        Err(e) => return Err(format!("{SWAP_FAILED} ({e})")),
    }
    let result = install_from(zip, bundle, &staging, run, mv);
    let _ = std::fs::remove_dir_all(&staging);
    match result {
        Err(Swap::Denied) => install_as_admin(zip, bundle, run),
        Err(Swap::Failed(e)) => Err(e),
        Ok(()) => Ok(Installed::Yes),
    }
}

enum Swap {
    /// The folder can't be changed by this user: try as admin.
    Denied,
    Failed(String),
}

fn install_from(
    zip: &Path,
    bundle: &Path,
    staging: &Path,
    run: Runner,
    mv: Mover,
) -> Result<(), Swap> {
    let failed = |what: &str, e: String| Swap::Failed(format!("{SWAP_FAILED} ({what}: {e})"));
    run("ditto", &["-x".into(), "-k".into(), s(zip), s(staging)])
        .map_err(|e| failed("unzip", e))?;
    let new = app_in(staging).ok_or_else(|| failed("unzip", "no app in the zip".into()))?;
    run("codesign", &["--verify".into(), s(&new)]).map_err(|e| failed("signature", e))?;
    let backup = backup_of(bundle);
    let _ = std::fs::remove_dir_all(&backup);
    if let Err(e) = mv(bundle, &backup) {
        return Err(if e.kind() == std::io::ErrorKind::PermissionDenied {
            Swap::Denied
        } else {
            failed("move aside", e.to_string())
        });
    }
    if let Err(e) = mv(&new, bundle) {
        // Put the old one back: it must keep working.
        let _ = mv(&backup, bundle);
        return Err(failed("move in", e.to_string()));
    }
    let _ = std::fs::remove_dir_all(&backup);
    // A new date on the bundle: Finder and Launch Services read it again.
    let _ = run("touch", &[s(bundle)]);
    Ok(())
}

/// A path for /bin/sh, in single quotes.
fn sh_quote(p: &Path) -> String {
    format!("'{}'", s(p).replace('\'', r"'\''"))
}

/// The same steps as one shell script, for `do shell script … with administrator privileges`.
pub fn admin_script(zip: &Path, bundle: &Path) -> String {
    let parent = bundle.parent().unwrap_or(Path::new("/Applications"));
    let (z, b, k) = (
        sh_quote(zip),
        sh_quote(bundle),
        sh_quote(&backup_of(bundle)),
    );
    format!(
        "set -e; d=$(mktemp -d {p}/.wraithgrid-update.XXXXXX); trap 'rm -rf \"$d\"' EXIT; \
         ditto -x -k {z} \"$d\"; a=$(ls -d \"$d\"/*.app | head -n 1); codesign --verify \"$a\"; \
         rm -rf {k}; mv {b} {k}; if mv \"$a\" {b}; then rm -rf {k}; else mv {k} {b}; exit 1; fi; \
         touch {b}",
        p = sh_quote(parent)
    )
}

/// `osascript` arguments that run `script` as admin (macOS asks for the password once).
pub fn osascript_args(script: &str) -> Vec<String> {
    let quoted = script.replace('\\', r"\\").replace('"', "\\\"");
    vec![
        "-e".into(),
        format!("do shell script \"{quoted}\" with administrator privileges"),
    ]
}

fn install_as_admin(zip: &Path, bundle: &Path, run: Runner) -> Result<Installed, String> {
    match run("osascript", &osascript_args(&admin_script(zip, bundle))) {
        Ok(()) => Ok(Installed::AsAdmin),
        // Refused, cancelled (-128), or the script failed with the old app put back.
        Err(_) => Err(ADMIN_REFUSED.into()),
    }
}

/// Starts the new app once this process (`pid`) has quit: a second copy started earlier would
/// hand over to this one over the single-instance socket and close.
pub fn relaunch_command(pid: u32, bundle: &Path) -> (String, Vec<String>) {
    (
        "/bin/sh".into(),
        vec![
            "-c".into(),
            format!(
                "while kill -0 {pid} 2>/dev/null; do sleep 0.2; done; open -n {}",
                sh_quote(bundle)
            ),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn finds_the_bundle_and_translocation() {
        assert_eq!(
            bundle_of(Path::new(
                "/Applications/Wraithgrid.app/Contents/MacOS/wraithgrid"
            )),
            Some(PathBuf::from("/Applications/Wraithgrid.app"))
        );
        assert_eq!(
            bundle_of(Path::new("/Users/a/Applications/W.App/Contents/MacOS/w")),
            Some(PathBuf::from("/Users/a/Applications/W.App"))
        );
        assert_eq!(
            bundle_of(Path::new("/src/desktop-rs/target/release/wraithgrid")),
            None
        );
        assert_eq!(bundle_of(Path::new("/Contents/MacOS/w")), None);
        assert_eq!(bundle_of(Path::new("wraithgrid")), None);
        let t =
            Path::new("/private/var/folders/xy/abc/T/AppTranslocation/1D2E-33/d/Wraithgrid.app");
        assert!(is_translocated(t));
        assert!(!is_translocated(Path::new("/Applications/Wraithgrid.app")));
        assert!(!is_translocated(Path::new(
            "/Applications/AppTranslocationFan.app"
        )));
    }

    #[test]
    fn asset_names() {
        assert_eq!(
            asset_name("2.13.0", true),
            "Wraithgrid-2.13.0-mac-arm64.zip"
        );
        assert_eq!(asset_name("2.13.0", false), "Wraithgrid-2.13.0-mac-x64.zip");
    }

    /// An Applications folder with an old app, a "zip", and a runner that plays ditto (writes the
    /// new app), codesign and touch, failing whichever step `fail` names.
    struct Mac {
        root: PathBuf,
        bundle: PathBuf,
        zip: PathBuf,
        calls: RefCell<Vec<String>>,
    }

    impl Mac {
        fn new(tag: &str) -> Mac {
            let root = std::env::temp_dir().join(format!("wg-mac-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let apps = root.join("Applications");
            let bundle = apps.join("Wraithgrid.app");
            std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
            std::fs::write(bundle.join("Contents/MacOS/wraithgrid"), "old").unwrap();
            let zip = root.join("Wraithgrid-2.13.0-mac-arm64.zip");
            std::fs::write(&zip, "zip").unwrap();
            Mac {
                root,
                bundle,
                zip,
                calls: RefCell::default(),
            }
        }

        fn run(&self, fail: &'static str) -> impl Fn(&str, &[String]) -> Result<(), String> + '_ {
            move |program: &str, args: &[String]| {
                self.calls.borrow_mut().push(program.to_string());
                if program == fail {
                    return Err(format!("{program} failed"));
                }
                if program == "ditto" {
                    let app = Path::new(&args[3]).join("Wraithgrid.app/Contents/MacOS");
                    std::fs::create_dir_all(&app).unwrap();
                    std::fs::write(app.join("wraithgrid"), "new").unwrap();
                }
                Ok(())
            }
        }

        fn binary(&self) -> String {
            std::fs::read_to_string(self.bundle.join("Contents/MacOS/wraithgrid")).unwrap()
        }

        /// Nothing left beside the bundle: no staging folder, no backup.
        fn leftovers(&self) -> Vec<String> {
            std::fs::read_dir(self.bundle.parent().unwrap())
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n != "Wraithgrid.app")
                .collect()
        }
    }

    impl Drop for Mac {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn swaps_in_the_new_app_and_cleans_up() {
        let m = Mac::new("ok");
        assert_eq!(install(&m.zip, &m.bundle, &m.run("")), Ok(Installed::Yes));
        assert_eq!(m.binary(), "new");
        assert_eq!(m.leftovers(), Vec::<String>::new());
        assert_eq!(*m.calls.borrow(), ["ditto", "codesign", "touch"]);
    }

    #[test]
    fn a_failed_unzip_or_signature_leaves_the_old_app() {
        for step in ["ditto", "codesign"] {
            let m = Mac::new(step);
            let e = install(&m.zip, &m.bundle, &m.run(step)).unwrap_err();
            assert!(e.starts_with(SWAP_FAILED), "{e}");
            assert_eq!(m.binary(), "old");
            assert_eq!(m.leftovers(), Vec::<String>::new());
        }
    }

    #[test]
    fn a_failed_move_in_puts_the_old_app_back() {
        let m = Mac::new("movein");
        let moves = RefCell::new(0);
        // The old app moves aside, then moving the new one in fails.
        let mv = |a: &Path, b: &Path| {
            *moves.borrow_mut() += 1;
            if *moves.borrow() == 2 {
                return Err(std::io::Error::other("disk full"));
            }
            std::fs::rename(a, b)
        };
        let e = install_with(&m.zip, &m.bundle, &m.run(""), &mv).unwrap_err();
        assert!(e.starts_with(SWAP_FAILED) && e.contains("move in"), "{e}");
        assert_eq!(m.binary(), "old");
        assert_eq!(m.leftovers(), Vec::<String>::new());
        assert_eq!(*moves.borrow(), 3);
    }

    #[test]
    fn translocated_changes_nothing() {
        let m = Mac::new("transloc");
        let t = m.root.join("AppTranslocation/X/d/Wraithgrid.app");
        std::fs::create_dir_all(&t).unwrap();
        assert_eq!(
            install(&m.zip, &t, &m.run("")),
            Err(MOVE_TO_APPLICATIONS.to_string())
        );
        assert!(m.calls.borrow().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_we_cannot_write_asks_as_admin_once() {
        use std::os::unix::fs::PermissionsExt;
        // Root can write anywhere: nothing to prove there.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let m = Mac::new("admin");
        let apps = m.bundle.parent().unwrap().to_path_buf();
        std::fs::set_permissions(&apps, std::fs::Permissions::from_mode(0o555)).unwrap();
        let ok = install(&m.zip, &m.bundle, &m.run(""));
        let refused = install(&m.zip, &m.bundle, &m.run("osascript"));
        std::fs::set_permissions(&apps, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(ok, Ok(Installed::AsAdmin));
        assert_eq!(refused, Err(ADMIN_REFUSED.to_string()));
        assert_eq!(*m.calls.borrow(), ["osascript", "osascript"]);
        assert_eq!(m.binary(), "old");
    }

    #[test]
    fn the_admin_script_quotes_paths() {
        let bundle = Path::new("/Applications/Wraith's \"grid\".app");
        let script = admin_script(Path::new("/tmp/u p.zip"), bundle);
        assert!(script.contains(r"ditto -x -k '/tmp/u p.zip'"));
        assert!(script.contains(r"'/Applications/Wraith'\''s"));
        assert!(script.contains("codesign --verify"));
        assert!(script.contains("else mv"));
        let args = osascript_args(&script);
        assert_eq!(args[0], "-e");
        assert!(args[1].starts_with("do shell script \""));
        assert!(args[1].ends_with("\" with administrator privileges"));
        // Every double quote inside is escaped for AppleScript.
        let inner = &args[1]
            ["do shell script \"".len()..args[1].len() - "\" with administrator privileges".len()];
        assert!(!inner.replace("\\\"", "").contains('"'));
    }

    #[test]
    fn relaunches_after_this_process_quits() {
        let (sh, args) = relaunch_command(4242, Path::new("/Applications/Wraithgrid.app"));
        assert_eq!(sh, "/bin/sh");
        assert_eq!(
            args[1],
            "while kill -0 4242 2>/dev/null; do sleep 0.2; done; open -n '/Applications/Wraithgrid.app'"
        );
    }
}
