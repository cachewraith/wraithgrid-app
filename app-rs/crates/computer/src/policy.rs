//! Which app a window belongs to, and the ones no user can allow (#289): decided by the process
//! that owns the window, never by its title. What the window says of itself (its class) can only
//! add a reason to refuse.
//!
//! It guards against an agent going where the user didn't send it, not against a program that
//! runs as the user and hides what it is: that can already do what it likes.

use std::path::Path;

/// A process as the system describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    /// Tells it from a later process with the same id.
    pub started: u64,
    /// The program file; None when the system won't say (another user's process).
    pub exe: Option<String>,
    /// Its arguments, without the program itself; with it for a Windows one, which Wine runs.
    pub args: Vec<String>,
    pub uid: u32,
    /// Its controlling terminal, 0 for none.
    pub tty: i32,
}

/// Asks the system about processes.
pub trait Processes {
    fn get(&self, pid: u32) -> Option<Process>;
    /// Its children, theirs, and so on.
    fn below(&self, pid: u32) -> Vec<Process>;
}

/// Wraithgrid itself.
#[derive(Clone, Debug, Default)]
pub struct Me {
    pub pid: u32,
    pub uid: u32,
    pub exe: String,
}

/// An app the user can allow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// The program file; for a script also the interpreter's whole command line, so allowing one
    /// Python program doesn't allow the next.
    pub id: String,
    /// What the user and the agent call it.
    pub name: String,
}

impl App {
    /// The file or command that runs, to tell apps with the same name apart.
    pub fn path(&self) -> String {
        self.id.replace('\0', " ")
    }
}

/// Never allowed, whatever the user says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Never {
    Wraithgrid,
    PasswordManager,
    Security,
    Permission,
    Terminal,
    Browser,
    Desktop,
    OtherUser,
    Unknown,
}

impl Never {
    pub fn why(self) -> &'static str {
        match self {
            Never::Wraithgrid => "it is Wraithgrid itself, where the user allows what agents do",
            Never::PasswordManager => "it keeps passwords",
            Never::Security => "it changes system or security settings",
            Never::Permission => "it asks the user for permission or a password",
            Never::Terminal => "it is a terminal: use your own tools for commands",
            Never::Browser => {
                "it is a web browser, with the user's sessions and saved passwords: use the \
                 preview for the project's own pages"
            }
            Never::Desktop => "it is part of the desktop itself",
            Never::OtherUser => "it runs as another user",
            Never::Unknown => "the system doesn't say which program it is",
        }
    }
}

/// Program names, in lower case. A name also matches with a suffix (`keepassxc-2.7`,
/// `bitwarden-app`), so none here may be a common word.
const WRAITHGRID: &[&str] = &["wraithgrid"];
const PASSWORDS: &[&str] = &[
    "1password",
    "authenticator",
    "authy",
    "bitwarden",
    "buttercup",
    "com.bitwarden.desktop",
    "dashlane",
    "enpass",
    "ente-auth",
    "gnome-authenticator",
    "gnome-keyring",
    "gnome-passwordsafe",
    "gopass-ui",
    "gopassui",
    "gorilla",
    "gpa",
    "gpass",
    "keepass",
    "keepass2",
    "keepassx",
    "keepassxc",
    "keeperpasswordmanager",
    "keeweb",
    "kgpg",
    "kleopatra",
    "ksecretd",
    "kwalletd",
    "kwalletd5",
    "kwalletd6",
    "kwalletmanager",
    "kwalletmanager5",
    "lastpass",
    "nordpass",
    "otpclient",
    "padloc",
    "pasaffe",
    "passbolt",
    "passky",
    "proton-pass",
    "protonpass",
    "psono",
    "pwsafe",
    "qtpass",
    "revelation",
    "roboform",
    "safeincloud",
    "seahorse",
    "secrets",
    "strongbox",
    "yubico-authenticator",
    "yubioath-desktop",
];
const SECURITY: &[&str] = &[
    "blivet-gui",
    "cinnamon-settings",
    "cinnamon-settings-users",
    "dconf-editor",
    "deepin-control-center",
    "dde-control-center",
    "firewall-applet",
    "firewall-config",
    "flatseal",
    "gnome-control-center",
    "gnome-disks",
    "gnome-tweaks",
    "gparted",
    "gufw",
    "io.elementary.settings",
    "io.elementary.switchboard",
    "kcmshell5",
    "kcmshell6",
    "kde-systemsettings",
    "kinfocenter",
    "lightdm-gtk-greeter-settings",
    "lxqt-admin-user",
    "lxqt-config",
    "mate-control-center",
    "nm-applet",
    "nm-connection-editor",
    "opensnitch",
    "opensnitch-ui",
    "partitionmanager",
    "system-config-printer",
    "systemsettings",
    "systemsettings5",
    "ufw",
    "unity-control-center",
    "users-admin",
    "xfce4-session-settings",
    "xfce4-settings-manager",
    "xfconf-query",
    "yast2",
];
const PERMISSION: &[&str] = &[
    "gcr-prompter",
    "gcr-ssh-askpass",
    "gcr4-ssh-askpass",
    "gksu",
    "gksudo",
    "gnome-ssh-askpass",
    "gnome-ssh-askpass2",
    "gnome-ssh-askpass3",
    "hyprpolkitagent",
    "kdesu",
    "kdesudo",
    "ksshaskpass",
    "lxpolkit",
    "lxqt-openssh-askpass",
    "lxqt-policykit-agent",
    "lxqt-sudo",
    "mate-polkit",
    "pinentry",
    "pkexec",
    "pkttyagent",
    "polkit",
    "polkit-dumb-agent",
    "polkit-gnome-authentication-agent-1",
    "polkit-kde-authentication-agent-1",
    "polkit-mate-authentication-agent-1",
    "ssh-askpass",
    "x11-ssh-askpass",
    "xdg-desktop-portal",
    "xfce-polkit",
];
const TERMINALS: &[&str] = &[
    "alacritty",
    "blackbox",
    "blackbox-terminal",
    "cool-retro-term",
    "deepin-terminal",
    "foot",
    "footclient",
    "ghostty",
    "gnome-console",
    "gnome-terminal",
    "gnome-terminal-server",
    "guake",
    "hyper",
    "io.elementary.terminal",
    "kgx",
    "kitty",
    "konsole",
    "lxterminal",
    "mate-terminal",
    "ptyxis",
    "qterminal",
    "rio",
    "rxvt",
    "sakura",
    "st",
    "tabby",
    "terminator",
    "terminology",
    "termite",
    "tilda",
    "tilix",
    "urxvt",
    "urxvtd",
    "uxterm",
    "warp-terminal",
    "wave",
    "waveterm",
    "wezterm",
    "wezterm-gui",
    "xfce4-terminal",
    "xterm",
    "yakuake",
];
const BROWSERS: &[&str] = &[
    "brave",
    "brave-browser",
    "chrome",
    "chromium",
    "chromium-browser",
    "epiphany",
    "falkon",
    "firefox",
    "firefox-bin",
    "firefox-esr",
    "floorp",
    "google-chrome",
    "konqueror",
    "librewolf",
    "microsoft-edge",
    "midori",
    "min",
    "msedge",
    "mullvadbrowser",
    "navigator",
    "opera",
    "palemoon",
    "qutebrowser",
    "surf",
    "thorium",
    "thorium-browser",
    "tor-browser",
    "ungoogled-chromium",
    "vivaldi",
    "vivaldi-bin",
    "waterfox",
    "zen",
    "zen-bin",
    "zen-browser",
];
const DESKTOP: &[&str] = &[
    "budgie-panel",
    "cinnamon",
    "cinnamon-screensaver",
    "gnome-shell",
    "i3lock",
    "kded5",
    "kded6",
    "krunner",
    "kscreenlocker_greet",
    "ksmserver",
    "kwin_x11",
    "light-locker",
    "lxqt-panel",
    "lxqt-runner",
    "marco",
    "mate-panel",
    "mate-screensaver",
    "mutter",
    "muffin",
    "plasmashell",
    "rofi",
    "ulauncher",
    "xfce4-appfinder",
    "xfce4-panel",
    "xfce4-screensaver",
    "xfdesktop",
    "xscreensaver",
];

/// Lists whose names also count as a folder on a script's path (`/usr/lib/bitwarden/app.asar`)
/// or as a window's class.
const LISTS: &[(&[&str], Never)] = &[
    (WRAITHGRID, Never::Wraithgrid),
    (PASSWORDS, Never::PasswordManager),
    (SECURITY, Never::Security),
    (PERMISSION, Never::Permission),
    (TERMINALS, Never::Terminal),
    (BROWSERS, Never::Browser),
    (DESKTOP, Never::Desktop),
];

/// Programs that run another one: what they run is the app.
const RUNNERS: &[&str] = &[
    "bash",
    "bun",
    "dash",
    "deno",
    "dotnet",
    "electron",
    "fish",
    "gjs",
    "gjs-console",
    "guile",
    "java",
    "ld-linux",
    "lua",
    "luajit",
    "mono",
    "mono-sgen",
    "node",
    "nw",
    "perl",
    "php",
    "pypy",
    "python",
    "qml",
    "qmlscene",
    "ruby",
    "sh",
    "tclsh",
    "wine",
    "wine64",
    "wine64-preloader",
    "wine-preloader",
    "wish",
    "zsh",
];

/// The last part of a path of either kind, in lower case, without what packaging adds to it.
fn base(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    // NixOS wraps `x` as `.x-wrapped`; a file replaced while it runs is `x (deleted)`.
    let name = name.strip_suffix(" (deleted)").unwrap_or(name);
    let name = name.trim_start_matches('.').to_lowercase();
    for end in [
        ".exe",
        ".py",
        ".js",
        ".jar",
        ".appimage",
        ".sh",
        ".pl",
        ".rb",
    ] {
        if let Some(n) = name.strip_suffix(end) {
            return n.into();
        }
    }
    name
}

fn listed(name: &str, list: &[&str]) -> bool {
    list.iter().any(|l| {
        name.strip_prefix(l).is_some_and(|rest| {
            rest.is_empty()
                || rest.starts_with(['-', '_', '.', ' '])
                || rest.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        })
    })
}

/// Short names match only as they are: `st-link` is no terminal.
fn named(name: &str) -> Option<Never> {
    LISTS
        .iter()
        .find(|(list, _)| {
            list.contains(&name)
                || listed(
                    name,
                    &list
                        .iter()
                        .copied()
                        .filter(|l| l.len() > 4)
                        .collect::<Vec<_>>(),
                )
        })
        .map(|(_, why)| *why)
}

/// A program or window by what it is called: a password manager nobody listed says so mostly.
fn called(name: &str) -> Option<Never> {
    let says = ["password", "passwd", "keyring", "keychain"];
    named(name).or_else(|| {
        let it = says.iter().any(|w| name.contains(w));
        it.then_some(Never::PasswordManager)
    })
}

fn runs_another(exe: &str) -> bool {
    listed(&base(exe), RUNNERS)
}

/// What a runner runs, by name.
fn script(p: &Process) -> Option<String> {
    let mut args = p.args.iter();
    while let Some(a) = args.next() {
        if a == "-m" || a == "-jar" {
            let a = args.next()?;
            return Some(base(a));
        }
        if a == "-c" || a == "-e" {
            return None;
        }
        if a.starts_with('-') {
            continue;
        }
        let name = base(a);
        // An app's own folder says more than the file every such app has.
        let plain = matches!(
            name.as_str(),
            "app.asar" | "app" | "main" | "index" | "__main__"
        );
        let folder = a.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).nth(1);
        let name = match folder.filter(|f| plain && !f.is_empty()) {
            Some(f) => base(f),
            None => name,
        };
        return Some(name);
    }
    None
}

/// Folders of a script's path that may name its app; not the user's own (`/home/firefox/…`).
fn folders(path: &str) -> Vec<String> {
    let mut parts: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    if parts.first() == Some(&"home") {
        parts.drain(..parts.len().min(2));
    }
    parts.into_iter().map(base).collect()
}

/// What the program calls itself by its file: for a runner, what it runs.
pub fn program(p: &Process) -> String {
    let exe = p.exe.as_deref().unwrap_or_default();
    let name = match script(p).filter(|_| runs_another(exe)) {
        Some(n) => n,
        None => base(exe),
    };
    name.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// The app a process is, or why it is never allowed. `below` are the processes it started.
pub fn judge(p: &Process, below: &[Process], class: &str, me: &Me) -> Result<App, Never> {
    if p.pid == me.pid {
        return Err(Never::Wraithgrid);
    }
    if p.uid != me.uid {
        return Err(Never::OtherUser);
    }
    let exe = p.exe.as_deref().filter(|e| !e.is_empty());
    let exe = exe.ok_or(Never::Unknown)?;
    if !me.exe.is_empty() && exe == me.exe {
        return Err(Never::Wraithgrid);
    }
    if let Some(why) = called(&base(exe)) {
        return Err(why);
    }
    let mut id = exe.to_string();
    if runs_another(exe) {
        // Every argument that is a path could be the program (or its profile).
        for a in p
            .args
            .iter()
            .filter(|a| !a.starts_with('-') || a.contains('='))
        {
            let a = a.split_once('=').map_or(a.as_str(), |(_, v)| v);
            let what = folders(a);
            // The project's own folder may be called wraithgrid; its app is judged by its file.
            let last = what.len().saturating_sub(1);
            let hit = what.iter().enumerate().find_map(|(i, f)| {
                named(f).filter(|w| {
                    i == last
                        || matches!(
                            w,
                            Never::PasswordManager | Never::Permission | Never::Security
                        )
                })
            });
            if let Some(why) = hit {
                return Err(why);
            }
        }
        if let Some(why) = script(p).as_deref().and_then(called) {
            return Err(why);
        }
        for a in &p.args {
            id.push('\0');
            id.push_str(a);
        }
    }
    for word in class.split('\0').filter(|w| !w.is_empty()) {
        if let Some(why) = called(&base(word)) {
            return Err(why);
        }
        // `org.keepassxc.KeePassXC`
        if let Some(why) = word.rsplit('.').next().and_then(|w| called(&base(w))) {
            return Err(why);
        }
    }
    for c in below {
        // Whatever started it, an app with a shell in it can run commands past the agent's own
        // rules; one with Wraithgrid or its host in it can answer for the user.
        let runs = c.exe.as_deref().map(base).unwrap_or_default();
        if (c.tty != 0 && c.tty != p.tty) || named(&runs) == Some(Never::Wraithgrid) {
            return Err(Never::Terminal);
        }
    }
    Ok(App {
        id,
        name: program(p),
    })
}

/// [`judge`] for a live process.
pub fn judge_pid(
    pid: u32,
    class: &str,
    procs: &dyn Processes,
    me: &Me,
) -> Result<(App, Process), Never> {
    let p = procs.get(pid).ok_or(Never::Unknown)?;
    judge(&p, &procs.below(pid), class, me).map(|app| (app, p))
}

/// The program file's folder and name as a person reads it, for the card that asks.
pub fn short_path(app: &App) -> String {
    let path = app.path();
    let home = std::env::var("HOME").unwrap_or_default();
    match Path::new(&path).strip_prefix(&home) {
        Ok(rest) if !home.is_empty() => format!("~/{}", rest.display()),
        _ => path,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Me {
        Me {
            pid: 1,
            uid: 1000,
            exe: "/opt/Wraithgrid/app".into(),
        }
    }

    fn proc(exe: &str, args: &[&str]) -> Process {
        Process {
            pid: 50,
            started: 7,
            exe: Some(exe.into()),
            args: args.iter().map(|s| s.to_string()).collect(),
            uid: 1000,
            tty: 0,
        }
    }

    fn of(exe: &str, args: &[&str]) -> Result<String, Never> {
        judge(&proc(exe, args), &[], "", &me()).map(|a| a.name)
    }

    #[test]
    fn password_managers_and_their_kind_are_never_allowed() {
        for (exe, why) in [
            ("/usr/bin/keepassxc", Never::PasswordManager),
            ("/app/bin/keepassxc", Never::PasswordManager),
            (
                "/nix/store/x/bin/.keepassxc-wrapped",
                Never::PasswordManager,
            ),
            ("/opt/1Password/1password", Never::PasswordManager),
            ("/tmp/.mount_BitwarX/bitwarden-app", Never::PasswordManager),
            ("/usr/bin/kwalletmanager5", Never::PasswordManager),
            ("/usr/bin/seahorse", Never::PasswordManager),
            ("/usr/bin/revelation", Never::PasswordManager),
            ("/usr/bin/pwsafe", Never::PasswordManager),
            ("/usr/bin/pasaffe", Never::PasswordManager),
            ("/usr/bin/password-gorilla", Never::PasswordManager),
            ("/opt/x/MyPasswords", Never::PasswordManager),
            ("/usr/bin/gnome-control-center", Never::Security),
            ("/usr/bin/systemsettings", Never::Security),
            (
                "/usr/lib/polkit-kde-authentication-agent-1",
                Never::Permission,
            ),
            (
                "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1",
                Never::Permission,
            ),
            ("/usr/bin/pinentry-gtk-2", Never::Permission),
            ("/usr/lib/gcr-prompter", Never::Permission),
            ("/usr/lib/xdg-desktop-portal-gtk", Never::Permission),
            ("/usr/bin/gnome-shell", Never::Desktop),
            ("/usr/bin/konsole", Never::Terminal),
            ("/usr/lib/gnome-terminal-server", Never::Terminal),
            ("/usr/bin/st", Never::Terminal),
            ("/opt/brave.com/brave/brave", Never::Browser),
            ("/usr/lib/firefox/firefox", Never::Browser),
            ("/home/me/bin/wraithgrid", Never::Wraithgrid),
            ("/usr/bin/wraithgrid-host (deleted)", Never::Wraithgrid),
            ("/opt/Wraithgrid/app", Never::Wraithgrid),
        ] {
            assert_eq!(of(exe, &[]), Err(why), "{exe}");
        }
    }

    #[test]
    fn a_script_or_a_shell_app_is_what_it_runs() {
        for args in [
            &["/usr/lib/bitwarden/app.asar"][..],
            &["--no-sandbox", "/opt/Enpass/resources/app.asar"],
            &["/usr/lib/keepass2/KeePass.exe"],
            &["-jar", "/opt/strongbox/x.jar"],
            &["C:\\Program Files\\KeePass\\KeePass.exe"],
        ] {
            assert_eq!(
                of("/usr/bin/electron37", args),
                Err(Never::PasswordManager),
                "{args:?}"
            );
        }
        assert_eq!(
            of("/usr/bin/python3.14", &["/usr/bin/firewall-config"]),
            Err(Never::Security)
        );
        assert_eq!(of("/usr/bin/python3", &["/x/notes.py"]).unwrap(), "notes");
        assert_eq!(
            of("/usr/bin/python3", &["-m", "idlelib"]).unwrap(),
            "idlelib"
        );
        assert_eq!(
            of("/usr/bin/electron", &["/usr/lib/drawio/app.asar"]).unwrap(),
            "drawio"
        );
        // Allowing one script isn't allowing the next.
        let id = |a: &str| {
            judge(&proc("/usr/bin/python3", &[a]), &[], "", &me())
                .unwrap()
                .id
        };
        assert_ne!(id("/x/a.py"), id("/y/a.py"));
    }

    #[test]
    fn other_apps_can_be_allowed_whatever_they_have_open() {
        assert_eq!(of("/usr/bin/gedit", &["bitwarden.txt"]).unwrap(), "gedit");
        assert_eq!(of("/usr/bin/st-link", &[]).unwrap(), "st-link");
        assert_eq!(of("/usr/bin/minetest", &[]).unwrap(), "minetest");
        assert_eq!(of("/usr/bin/gimp-3.0", &[]).unwrap(), "gimp-3.0");
        assert_eq!(
            of(
                "/usr/bin/python3",
                &["/home/firefox/wraithgrid-src/tool.py"]
            )
            .unwrap(),
            "tool"
        );
        assert_eq!(
            of("/home/me/wraithgrid-app/target/debug/shop", &[]).unwrap(),
            "shop"
        );
    }

    #[test]
    fn who_runs_it_and_what_it_started_count() {
        let mut p = proc("/usr/bin/gedit", &[]);
        p.uid = 0;
        assert_eq!(judge(&p, &[], "", &me()), Err(Never::OtherUser));
        p = proc("/usr/bin/gedit", &[]);
        p.exe = None;
        assert_eq!(judge(&p, &[], "", &me()), Err(Never::Unknown));
        p.pid = 1;
        assert_eq!(judge(&p, &[], "", &me()), Err(Never::Wraithgrid));

        // An editor with a shell open in it, or a terminal nobody has heard of.
        let editor = proc("/usr/share/code/code", &[]);
        let mut shell = proc("/usr/bin/bash", &[]);
        assert!(judge(&editor, &[shell.clone()], "", &me()).is_ok());
        shell.tty = 34817;
        assert_eq!(
            judge(&editor, &[shell.clone()], "", &me()),
            Err(Never::Terminal)
        );
        // Started from a terminal, its children share that one.
        let mut from = editor.clone();
        from.tty = 34817;
        assert!(judge(&from, &[shell], "", &me()).is_ok());
        let host = proc("/usr/bin/wraithgrid-host", &[]);
        assert_eq!(judge(&editor, &[host], "", &me()), Err(Never::Terminal));
    }

    #[test]
    fn the_windows_own_word_only_adds_a_refusal() {
        let p = proc("/tmp/renamed", &[]);
        let as_class = |c: &str| judge(&p, &[], c, &me()).map(|a| a.name);
        assert_eq!(
            as_class("keepassxc\0KeePassXC\0"),
            Err(Never::PasswordManager)
        );
        assert_eq!(
            as_class("org.keepassxc.KeePassXC"),
            Err(Never::PasswordManager)
        );
        assert_eq!(
            as_class("Polkit-gnome-authentication-agent-1"),
            Err(Never::Permission)
        );
        assert_eq!(as_class("gedit\0Gedit\0").unwrap(), "renamed");
        // A password manager that calls itself something else stays one.
        let p = proc("/usr/bin/keepassxc", &[]);
        assert!(judge(&p, &[], "gedit\0Gedit\0", &me()).is_err());
    }
}
