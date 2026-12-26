//! Each system's own keyring behind `Keyring`. The usual tests never run it: they must not touch
//! the user's real one. `round_trip` does, on a throwaway session bus:
//!
//! ```text
//! HOME=$(mktemp -d) XDG_DATA_HOME= dbus-run-session -- sh -c 'printf x |
//!   gnome-keyring-daemon --unlock --components=secrets && BEEKUMI_TEST_KEYRING=throwaway \
//!   cargo test -p beekumi-secrets round_trip -- --ignored'
//! ```

use crate::Keyring;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
use crate::{KeyringError, Secret, OLD_SERVICE, SERVICE};
use beekumi_i18n::t;

/// This system's keyring; whether it runs shows on the first call.
pub fn system() -> Option<Box<dyn Keyring>> {
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    return Some(Box::new(Renamed {
        new: System { service: SERVICE },
        old: System {
            service: OLD_SERVICE,
        },
    }));
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    None
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
struct System {
    /// The name our entries are kept under.
    service: &'static str,
}

/// Tokens saved while the app was called Wraithgrid are under that name: read there until the
/// next `set` moves them.
struct Renamed<K> {
    new: K,
    old: K,
}

impl<K: Keyring> Keyring for Renamed<K> {
    fn set(&self, name: &str, secret: &Secret) -> Result<(), KeyringError> {
        self.new.set(name, secret)?;
        // Only the new one is read from now on; what stays behind is found by `delete`.
        let _ = self.old.delete(name);
        Ok(())
    }

    fn get(&self, name: &str) -> Result<Option<Secret>, KeyringError> {
        match self.new.get(name)? {
            Some(found) => Ok(Some(found)),
            None => self.old.get(name),
        }
    }

    fn delete(&self, name: &str) -> Result<(), KeyringError> {
        self.old.delete(name)?;
        self.new.delete(name)
    }
}

/// The bytes a keyring gave back. Someone else may have edited the entry: never trusted.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn read(bytes: &[u8]) -> Result<Secret, KeyringError> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|s| Secret::parse(s).ok())
        .ok_or_else(|| KeyringError::Refused(t!("the saved token is damaged").into()))
}

/// The Secret Service (GNOME Keyring, KWallet, KeePassXC) over D-Bus.
#[cfg(target_os = "linux")]
mod linux {
    use std::future::Future;
    use std::time::Duration;

    use oo7::dbus::{Collection, Error, Service};

    use super::*;

    /// Long enough to type the keyring's password in its unlock dialog.
    const WAIT: Duration = Duration::from_secs(120);

    /// Any error once the keyring has answered.
    fn failed(e: Error) -> KeyringError {
        KeyringError::Refused(match e {
            Error::Dismissed => t!("it is locked").into(),
            e => e.to_string(),
        })
    }

    /// No session bus, nothing on it that keeps secrets, or no default keyring made yet.
    async fn open() -> Result<Collection, KeyringError> {
        let service = Service::new().await.map_err(|_| KeyringError::Missing)?;
        let keys = match service.default_collection().await {
            Ok(k) => k,
            Err(Error::NotFound(_)) => return Err(KeyringError::Missing),
            Err(e) => return Err(failed(e)),
        };
        keys.unlock(None).await.map_err(failed)?;
        Ok(keys)
    }

    fn run<T>(job: impl Future<Output = Result<T, KeyringError>>) -> Result<T, KeyringError> {
        async_io::block_on(futures_lite::future::or(job, async {
            async_io::Timer::after(WAIT).await;
            Err(KeyringError::Refused(t!("it did not answer").into()))
        }))
    }

    fn attributes<'a>(service: &'a str, name: &'a str) -> [(&'static str, &'a str); 2] {
        [("application", service), ("name", name)]
    }

    impl Keyring for System {
        fn set(&self, name: &str, secret: &Secret) -> Result<(), KeyringError> {
            run(async {
                open()
                    .await?
                    .create_item(
                        &format!("Beekumi: {name}"),
                        &attributes(self.service, name),
                        secret.expose(),
                        true,
                        None,
                    )
                    .await
                    .map(|_| ())
                    .map_err(failed)
            })
        }

        fn get(&self, name: &str) -> Result<Option<Secret>, KeyringError> {
            run(async {
                let found = open()
                    .await?
                    .search_items(&attributes(self.service, name))
                    .await
                    .map_err(failed)?;
                let Some(item) = found.first() else {
                    return Ok(None);
                };
                item.unlock(None).await.map_err(failed)?;
                read(item.secret().await.map_err(failed)?.as_bytes()).map(Some)
            })
        }

        fn delete(&self, name: &str) -> Result<(), KeyringError> {
            run(async {
                let found = open()
                    .await?
                    .search_items(&attributes(self.service, name))
                    .await
                    .map_err(failed)?;
                for item in found {
                    item.delete(None).await.map_err(failed)?;
                }
                Ok(())
            })
        }
    }
}

/// The login keychain.
#[cfg(target_os = "macos")]
mod mac {
    use security_framework::base::Error;
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    use super::*;

    const ITEM_NOT_FOUND: i32 = -25300;
    /// errSecNotAvailable, errSecNoSuchKeychain, errSecNoDefaultKeychain.
    const NO_KEYCHAIN: [i32; 3] = [-25291, -25294, -25307];

    fn failed(e: Error) -> KeyringError {
        if NO_KEYCHAIN.contains(&e.code()) {
            KeyringError::Missing
        } else {
            KeyringError::Refused(e.to_string())
        }
    }

    impl Keyring for System {
        fn set(&self, name: &str, secret: &Secret) -> Result<(), KeyringError> {
            set_generic_password(self.service, name, secret.expose().as_bytes()).map_err(failed)
        }

        fn get(&self, name: &str) -> Result<Option<Secret>, KeyringError> {
            match get_generic_password(self.service, name) {
                Ok(bytes) => read(&bytes).map(Some),
                Err(e) if e.code() == ITEM_NOT_FOUND => Ok(None),
                Err(e) => Err(failed(e)),
            }
        }

        fn delete(&self, name: &str) -> Result<(), KeyringError> {
            match delete_generic_password(self.service, name) {
                Err(e) if e.code() != ITEM_NOT_FOUND => Err(failed(e)),
                _ => Ok(()),
            }
        }
    }
}

/// Credential Manager: generic credentials named `beekumi/<name>`, on this computer only.
#[cfg(windows)]
mod win {
    use windows::core::{Error, HSTRING, PWSTR};
    use windows::Win32::Foundation::{ERROR_NOT_FOUND, ERROR_NO_SUCH_LOGON_SESSION};
    use windows::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    use super::*;

    fn target(service: &str, name: &str) -> HSTRING {
        HSTRING::from(format!("{service}/{name}"))
    }

    fn failed(e: Error) -> KeyringError {
        if e.code() == ERROR_NO_SUCH_LOGON_SESSION.to_hresult() {
            KeyringError::Missing
        } else {
            KeyringError::Refused(e.message())
        }
    }

    impl Keyring for System {
        fn set(&self, name: &str, secret: &Secret) -> Result<(), KeyringError> {
            let (target, user) = (target(self.service, name), HSTRING::from(name));
            let blob = secret.expose().as_bytes();
            let cred = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(target.as_ptr().cast_mut()),
                UserName: PWSTR(user.as_ptr().cast_mut()),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_ptr().cast_mut(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..Default::default()
            };
            // SAFETY: `target`, `user` and `blob` outlive the call, which only reads them.
            unsafe { CredWriteW(&cred, 0) }.map_err(failed)
        }

        fn get(&self, name: &str) -> Result<Option<Secret>, KeyringError> {
            let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
            // SAFETY: on success `cred` points at one credential until CredFree, and its blob is
            // `CredentialBlobSize` bytes long (null when empty).
            unsafe {
                match CredReadW(
                    &target(self.service, name),
                    CRED_TYPE_GENERIC,
                    None,
                    &mut cred,
                ) {
                    Ok(()) => {}
                    Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(None),
                    Err(e) => return Err(failed(e)),
                }
                let (blob, len) = ((*cred).CredentialBlob, (*cred).CredentialBlobSize);
                let found = if blob.is_null() {
                    read(&[])
                } else {
                    read(std::slice::from_raw_parts(blob, len as usize))
                };
                CredFree(cred.cast_const().cast());
                found.map(Some)
            }
        }

        fn delete(&self, name: &str) -> Result<(), KeyringError> {
            // SAFETY: the name outlives the call.
            match unsafe { CredDeleteW(&target(self.service, name), CRED_TYPE_GENERIC, None) } {
                Err(e) if e.code() != ERROR_NOT_FOUND.to_hresult() => Err(failed(e)),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs a throwaway keyring, see the top of the file"]
    fn round_trip() {
        assert_eq!(
            std::env::var("BEEKUMI_TEST_KEYRING").as_deref(),
            Ok("throwaway"),
            "never against the user's real keyring"
        );
        let k = System {
            service: "beekumi-test",
        };
        let (a, b) = (Secret::parse("one").unwrap(), Secret::parse("two").unwrap());
        assert_eq!(k.get("test-only"), Ok(None));
        k.set("test-only", &a).unwrap();
        k.set("test-only", &b).unwrap();
        k.set("test-other", &a).unwrap();
        assert_eq!(k.get("test-only"), Ok(Some(b)));
        k.delete("test-only").unwrap();
        assert_eq!(k.get("test-only"), Ok(None));
        assert_eq!(k.get("test-other"), Ok(Some(a)));
        k.delete("test-other").unwrap();
    }

    #[test]
    #[ignore = "needs a session bus with nothing on it: dbus-run-session"]
    fn no_keyring_is_missing() {
        assert_eq!(
            std::env::var("BEEKUMI_TEST_KEYRING").as_deref(),
            Ok("throwaway"),
            "never against the user's real keyring"
        );
        let k = System {
            service: "beekumi-test",
        };
        assert_eq!(k.get("test-only"), Err(KeyringError::Missing));
    }
}

#[cfg(test)]
mod renamed {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake(Mutex<HashMap<String, Secret>>);

    impl Keyring for Fake {
        fn set(&self, name: &str, secret: &Secret) -> Result<(), KeyringError> {
            self.0.lock().unwrap().insert(name.into(), secret.clone());
            Ok(())
        }
        fn get(&self, name: &str) -> Result<Option<Secret>, KeyringError> {
            Ok(self.0.lock().unwrap().get(name).cloned())
        }
        fn delete(&self, name: &str) -> Result<(), KeyringError> {
            self.0.lock().unwrap().remove(name);
            Ok(())
        }
    }

    #[test]
    fn a_token_from_before_the_rename_is_found_and_moves_on_the_next_save() {
        let k = Renamed {
            new: Fake::default(),
            old: Fake::default(),
        };
        let (a, b) = (Secret::parse("one").unwrap(), Secret::parse("two").unwrap());
        k.old.set("linear", &a).unwrap();
        assert_eq!(k.get("linear"), Ok(Some(a.clone())));
        k.set("linear", &b).unwrap();
        assert_eq!(k.get("linear"), Ok(Some(b)));
        assert_eq!(k.old.get("linear"), Ok(None));
        k.old.set("linear", &a).unwrap();
        k.delete("linear").unwrap();
        assert_eq!(k.get("linear"), Ok(None));
    }
}
