//! Tokens the user gives Beekumi for other services (#276: Linear and Jira; #288: bots), the
//! first third-party secrets the app keeps. Each is kept under a name in the system keyring
//! (Secret Service, macOS Keychain, Windows Credential Manager); where there is none, in a file
//! only the user can read (`<userData>/secrets/<name>`, 0600), and the settings page says so
//! (`Place`). A secret is never in config.json, a settings export, a log or a `Debug` print, and
//! never goes to Beekumi's server: only this crate writes it down.
//!
//! Every call may wait on the system (even on its "unlock your keyring" dialog): never call it
//! on the UI thread.

use beekumi_i18n::t;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

mod keyring;

/// Windows Credential Manager takes 2560 bytes; the tokens we keep are far shorter.
pub const SECRET_MAX: usize = 2048;
/// The keyring's service name; the entry's own name is beside it.
const SERVICE: &str = "beekumi";
const OLD_SERVICE: &str = "wraithgrid";
const DIR: &str = "secrets";

/// A token. It has no `Display` and no `Serialize`, and its `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// What the user pasted, trimmed. Printable ASCII only, without spaces: a token goes into an
    /// HTTP header, so a line break in it must never get through.
    pub fn parse(text: &str) -> Result<Secret, String> {
        let t = text.trim();
        if t.is_empty() {
            return Err(t!("Paste the token first.").into());
        }
        if t.len() > SECRET_MAX {
            return Err(t!("That is too long for a token.").into());
        }
        if !t.bytes().all(|b| b.is_ascii_graphic()) {
            return Err(t!("A token has no spaces or special characters. Copy it again.").into());
        }
        Ok(Secret(t.to_string()))
    }

    /// The token itself, for the request that needs it. Never put it in a message or a log.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(hidden)")
    }
}

/// Where a secret is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Keyring,
    /// No keyring here: a file only the user can read, in the user-data folder.
    File,
}

impl Place {
    /// For the settings page, after a connection.
    pub fn words(self) -> &'static str {
        match self {
            Place::Keyring => t!("The token is in your system keyring."),
            Place::File => t!("No system keyring was used: the token is in a file only your user account can read, in Beekumi\u{2019}s data folder."),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyringError {
    /// There is no keyring on this computer (or it isn't running).
    Missing,
    /// There is one and it said no: locked and the unlock dialog was closed, or it failed.
    Refused(String),
}

/// One system's keyring; tests give the store one of their own.
pub trait Keyring: Send + Sync {
    fn set(&self, name: &str, secret: &Secret) -> Result<(), KeyringError>;
    fn get(&self, name: &str) -> Result<Option<Secret>, KeyringError>;
    /// Fine when there is nothing under that name.
    fn delete(&self, name: &str) -> Result<(), KeyringError>;
}

/// Named secrets of this user.
pub struct Store {
    keyring: Option<Box<dyn Keyring>>,
    dir: PathBuf,
}

impl Store {
    /// The store of this process's user-data folder. A folder set by `BEEKUMI_USER_DATA_DIR`
    /// (a test copy) never meets the user's real keyring: its secrets are files.
    pub fn open() -> Store {
        let dir = beekumi_core::paths::current_user_data_dir();
        let own = std::env::var_os("BEEKUMI_USER_DATA_DIR").is_some_and(|v| !v.is_empty());
        if own {
            Store::with(&dir, None)
        } else {
            Store::with(&dir, keyring::system())
        }
    }

    /// A store over `keyring` (None: files only, as the tests of other crates use it).
    pub fn with(user_data: &Path, keyring: Option<Box<dyn Keyring>>) -> Store {
        Store {
            keyring,
            dir: user_data.join(DIR),
        }
    }

    /// Keeps `secret` under `name`, replacing what was there, and says where it went. Only a
    /// computer without a keyring gets the file: one that refuses is an error to show, so the
    /// token never lands in a file the user wasn't told about.
    pub fn set(&self, name: &str, secret: &Secret) -> Result<Place, String> {
        let file = self.file(name)?;
        match self.keyring(|k| k.set(name, secret)) {
            Ok(()) => {
                remove(&file)?;
                Ok(Place::Keyring)
            }
            Err(KeyringError::Missing) => {
                self.write(&file, secret)?;
                Ok(Place::File)
            }
            Err(KeyringError::Refused(e)) => Err(refused(&e)),
        }
    }

    /// The secret under `name`, None when there is none. An error when it isn't in our file and
    /// the keyring can't be asked: that is not the same as having none.
    pub fn get(&self, name: &str) -> Result<Option<Secret>, String> {
        match fs::read_to_string(self.file(name)?) {
            Ok(text) => return Secret::parse(&text).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(t!("Could not read the saved token ({e}).", e = e)),
        }
        match self.keyring(|k| k.get(name)) {
            Ok(found) => Ok(found),
            Err(KeyringError::Missing) if self.keyring.is_none() => Ok(None),
            Err(KeyringError::Missing) => {
                Err(t!("The system keyring can\u{2019}t be reached, so the token can\u{2019}t be read. Start it, or connect again.").into())
            }
            Err(KeyringError::Refused(e)) => Err(refused(&e)),
        }
    }

    /// Forgets the secret, wherever it is.
    pub fn delete(&self, name: &str) -> Result<(), String> {
        let file = self.file(name)?;
        let in_file = file.exists();
        remove(&file)?;
        match self.keyring(|k| k.delete(name)) {
            Ok(()) => Ok(()),
            Err(KeyringError::Missing) if in_file || self.keyring.is_none() => Ok(()),
            Err(KeyringError::Missing) => Err(t!(
                "The system keyring can\u{2019}t be reached, so the token is still in it."
            )
            .into()),
            Err(KeyringError::Refused(e)) => Err(refused(&e)),
        }
    }

    fn keyring<T>(
        &self,
        job: impl FnOnce(&dyn Keyring) -> Result<T, KeyringError>,
    ) -> Result<T, KeyringError> {
        self.keyring
            .as_deref()
            .map_or(Err(KeyringError::Missing), job)
    }

    /// Names are our own constants (`linear`, `telegram-bot`), and a file name here.
    fn file(&self, name: &str) -> Result<PathBuf, String> {
        let ok = (1..=64).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if ok {
            Ok(self.dir.join(name))
        } else {
            Err(t!("Not a valid name for a secret.").into())
        }
    }

    fn write(&self, file: &Path, secret: &Secret) -> Result<(), String> {
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&self.dir)
            .and_then(|()| beekumi_core::store::write_file_atomic(file, secret.expose()))
            .map_err(|e| t!("Could not save the token ({e}).", e = e))
    }
}

fn refused(e: &str) -> String {
    t!(
        "The system keyring said no: {e}. Unlock it and try again.",
        e = e
    )
}

fn remove(file: &Path) -> Result<(), String> {
    match fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(t!("Could not delete the saved token ({e}).", e = e))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    /// A keyring in memory; `fail` is what every call answers instead.
    #[derive(Clone, Default)]
    struct Fake {
        kept: Arc<Mutex<HashMap<String, Secret>>>,
        fail: Arc<Mutex<Option<KeyringError>>>,
    }

    impl Fake {
        fn ok(&self) -> Result<(), KeyringError> {
            self.fail.lock().unwrap().clone().map_or(Ok(()), Err)
        }
        fn fails(&self, e: Option<KeyringError>) {
            *self.fail.lock().unwrap() = e;
        }
    }

    impl Keyring for Fake {
        fn set(&self, name: &str, secret: &Secret) -> Result<(), KeyringError> {
            self.ok()?;
            self.kept
                .lock()
                .unwrap()
                .insert(name.into(), secret.clone());
            Ok(())
        }
        fn get(&self, name: &str) -> Result<Option<Secret>, KeyringError> {
            self.ok()?;
            Ok(self.kept.lock().unwrap().get(name).cloned())
        }
        fn delete(&self, name: &str) -> Result<(), KeyringError> {
            self.ok()?;
            self.kept.lock().unwrap().remove(name);
            Ok(())
        }
    }

    fn secret(s: &str) -> Secret {
        Secret::parse(s).unwrap()
    }

    #[test]
    fn a_keyring_holds_the_secret_and_no_file_does() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        let s = Store::with(dir.path(), Some(Box::new(fake.clone())));
        assert_eq!(s.get("linear"), Ok(None));
        assert_eq!(s.set("linear", &secret("lin_1")), Ok(Place::Keyring));
        assert_eq!(s.get("linear"), Ok(Some(secret("lin_1"))));
        assert!(!dir.path().join("secrets").exists());
        assert_eq!(s.delete("linear"), Ok(()));
        assert!(fake.kept.lock().unwrap().is_empty());
        assert_eq!(s.delete("linear"), Ok(()));
    }

    #[test]
    fn without_a_keyring_a_private_file_holds_it() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::with(dir.path(), None);
        assert_eq!(s.set("jira-cloud", &secret("one")), Ok(Place::File));
        assert_eq!(s.set("jira-cloud", &secret("two")), Ok(Place::File));
        assert_eq!(s.get("jira-cloud"), Ok(Some(secret("two"))));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&dir.path().join("secrets")), 0o700);
            assert_eq!(mode(&dir.path().join("secrets/jira-cloud")), 0o600);
        }
        assert_eq!(s.delete("jira-cloud"), Ok(()));
        assert_eq!(s.get("jira-cloud"), Ok(None));
    }

    #[test]
    fn a_keyring_that_turns_up_later_takes_the_secret_out_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        let s = Store::with(dir.path(), Some(Box::new(fake.clone())));
        fake.fails(Some(KeyringError::Missing));
        assert_eq!(s.set("linear", &secret("a")), Ok(Place::File));
        assert_eq!(s.get("linear"), Ok(Some(secret("a"))));
        fake.fails(None);
        assert_eq!(s.set("linear", &secret("b")), Ok(Place::Keyring));
        assert!(!dir.path().join("secrets/linear").exists());
        assert_eq!(s.get("linear"), Ok(Some(secret("b"))));
        // It went away again: that is not "no token".
        fake.fails(Some(KeyringError::Missing));
        assert!(s.get("linear").unwrap_err().contains("reached"));
        assert!(s.delete("linear").is_err());
    }

    #[test]
    fn a_keyring_that_refuses_is_an_error_never_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::default();
        fake.fails(Some(KeyringError::Refused("it is locked".into())));
        let s = Store::with(dir.path(), Some(Box::new(fake)));
        let e = s.set("linear", &secret("lin_secret")).unwrap_err();
        assert!(e.contains("it is locked") && !e.contains("lin_secret"));
        assert!(!dir.path().join("secrets").exists());
        assert!(s.get("linear").is_err() && s.delete("linear").is_err());
    }

    #[test]
    fn a_secret_never_prints_and_must_fit_a_header() {
        let s = secret("  tok_123\n");
        assert_eq!(s.expose(), "tok_123");
        assert_eq!(
            format!("{s:?} {:?}", Some(&s)),
            "Secret(hidden) Some(Secret(hidden))"
        );
        for bad in [
            "",
            "  ",
            "a b",
            "a\r\nX: y",
            "t\u{e9}",
            &"x".repeat(SECRET_MAX + 1),
        ] {
            assert!(Secret::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn names_stay_inside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::with(dir.path(), None);
        for bad in ["", "../x", "a/b", "A", "a.b", &"x".repeat(65)] {
            assert!(s.set(bad, &secret("t")).is_err(), "{bad:?}");
            assert!(s.get(bad).is_err() && s.delete(bad).is_err());
        }
    }
}
