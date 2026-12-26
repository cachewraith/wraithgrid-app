//! The Wraithgrid account (wraithgrid-cloud), as the Tauri app's `desktop-rs/src/ipc/cloud.rs`
//! without Tauri: the session in `cloud-session.json`, rotated at start and once a day;
//! sign-in in the browser (PKCE + a loopback port) or with email and password. The window is
//! gated until signed in (`auth_gate.rs`); once signed in it opens offline from the saved
//! session.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use wraithgrid_cloud::{
    authorize_url, device_name, install_id, platform, server_url, ApiError, Callback, Client,
    DeviceInfo, Listener, Pkce, SavedSession, TokenGrant, SESSION_FILE,
};
use wraithgrid_core::paths::current_user_data_dir;

/// The server keeps a sign-in request for 10 minutes.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
pub const ROTATE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

pub struct Cloud {
    pub client: Client,
    file: PathBuf,
    session: Mutex<Option<SavedSession>>,
}

impl Cloud {
    pub fn load() -> Arc<Cloud> {
        let server = server_url(std::env::var("WRAITHGRID_SERVER_URL").ok().as_deref());
        let file = current_user_data_dir().join(SESSION_FILE);
        let session = SavedSession::load(&file, &server);
        Arc::new(Cloud {
            client: Client::live(server, crate::runtime::APP_VERSION.to_owned()),
            file,
            session: Mutex::new(session),
        })
    }

    pub fn signed_in(&self) -> bool {
        self.session.lock().unwrap().is_some()
    }

    /// The signed-in user as the server sent it (`User`: name, email, image, plan…).
    pub fn user(&self) -> Option<serde_json::Value> {
        self.session
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.user.clone())
    }

    /// The user after a profile change, unless the session was replaced or ended meanwhile.
    pub fn keep_user(&self, token: &str, user: serde_json::Value) -> bool {
        self.update_if(token, |s| s.user = user)
    }

    pub fn token(&self) -> Option<String> {
        self.session
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.token.clone())
    }

    /// This computer's device on the server (Signed-in devices marks it "This computer").
    pub fn device_id(&self) -> Option<String> {
        self.session
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.device_id.clone())
    }

    fn store(&self, s: Option<SavedSession>) {
        match &s {
            Some(s) => {
                if let Err(e) = s.save(&self.file) {
                    eprintln!("wraithgrid: couldn't save the Wraithgrid session: {e}");
                }
            }
            None => SavedSession::remove(&self.file),
        }
        *self.session.lock().unwrap() = s;
    }

    /// Applies a change to the saved session, unless it was replaced or signed out meanwhile.
    fn update_if(&self, token: &str, f: impl FnOnce(&mut SavedSession)) -> bool {
        let mut next = match self.session.lock().unwrap().as_ref() {
            Some(s) if s.token == token => s.clone(),
            _ => return false,
        };
        f(&mut next);
        self.store(Some(next));
        true
    }

    fn keep(&self, grant: TokenGrant) {
        self.store(Some(SavedSession {
            server: self.client.server.clone(),
            token: grant.token,
            expires_at: grant.expires_at,
            device_id: grant.device_id,
            user: grant.user,
        }));
    }

    /// A fresh token (a computer used once a month stays signed in) and the user's plan.
    /// Blocking; true when the session changed.
    pub fn rotate(&self) -> bool {
        let Some(token) = self.token() else {
            return false;
        };
        match self.client.refresh(&token) {
            Ok((fresh, expires_at)) => {
                let kept = self.update_if(&token, |s| {
                    s.token = fresh.clone();
                    s.expires_at = expires_at;
                });
                if kept {
                    if let Ok(user) = self.client.me(&fresh) {
                        self.update_if(&fresh, |s| s.user = user);
                    }
                }
                true
            }
            Err(e) if e.is_signed_out() => {
                if self.update_if(&token, |_| {}) {
                    self.store(None);
                    return true;
                }
                false
            }
            Err(_) => false,
        }
    }

    /// Sign-in in the browser with `provider` (google, github). Blocking until the browser
    /// comes back, `cancel` is set, or 10 minutes pass.
    pub fn sign_in_browser(&self, provider: &str, cancel: &AtomicBool) -> Result<(), String> {
        let pkce = Pkce::new().map_err(|e| e.to_string())?;
        let listener = Listener::bind().map_err(|e| t!("Couldn't start sign-in: {e}", e = e))?;
        let url = authorize_url(&self.client.server, provider, &listener.redirect_uri, &pkce);
        if !open_url(&url) {
            return Err(t!("Couldn't open your browser.").into());
        }
        let code = match listener.wait(&pkce.state, Instant::now() + SIGN_IN_TIMEOUT, cancel) {
            Callback::Code(code) => code,
            Callback::Error(e) => {
                return Err(match e.as_str() {
                    "access_denied" => t!("Sign-in was canceled or refused.").into(),
                    "login_required" => t!("Sign-in didn't finish in the browser.").into(),
                    other => t!("Sign-in failed ({other}).", other = other),
                })
            }
            Callback::TimedOut => return Err(t!("Sign-in timed out. Try again.").into()),
            Callback::Cancelled => return Err(t!("Sign-in canceled.").into()),
        };
        let grant = self
            .client
            .exchange(
                &code,
                &pkce.verifier,
                &listener.redirect_uri,
                &this_device(),
            )
            .map_err(|e| e.message)?;
        self.keep(grant);
        Ok(())
    }

    /// Email and password. Blocking.
    pub fn sign_in_email(&self, email: &str, password: &str) -> Result<(), ApiError> {
        let grant = self
            .client
            .email_sign_in(email.trim(), password, &this_device())?;
        self.keep(grant);
        Ok(())
    }

    /// Creates an account; the server emails a 6-digit code. Blocking.
    pub fn sign_up_email(&self, name: &str, email: &str, password: &str) -> Result<(), ApiError> {
        self.client.email_sign_up(name, email, password)
    }

    /// The emailed code confirms the address and signs this computer in. Blocking.
    pub fn verify_email(&self, email: &str, otp: &str) -> Result<(), ApiError> {
        let grant = self.client.email_verify(email, otp, &this_device())?;
        self.keep(grant);
        Ok(())
    }

    /// Code + new password: every other device is signed out, this one signed in. Blocking.
    pub fn reset_password(&self, email: &str, otp: &str, password: &str) -> Result<(), ApiError> {
        let grant = self
            .client
            .email_reset_confirm(email, otp, password, &this_device())?;
        self.keep(grant);
        Ok(())
    }

    /// The sign-in providers the server has set up (`google`, `github`); none offline.
    pub fn providers(&self) -> Vec<String> {
        self.client
            .config()
            .ok()
            .and_then(|c| {
                c.get("providers")?.as_array().map(|a| {
                    a.iter()
                        .filter_map(|p| p.as_str().map(str::to_string))
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    /// Whether the server takes files with feedback (`uploads.feedbackFiles`); no offline.
    /// Blocking.
    pub fn feedback_files(&self) -> bool {
        self.client
            .config()
            .is_ok_and(|c| c["uploads"]["feedbackFiles"] == serde_json::Value::Bool(true))
    }

    /// Ends the session here, and this device on the server (offline the token just expires).
    /// Blocking.
    pub fn sign_out(&self) {
        let session = self.session.lock().unwrap().clone();
        self.store(None);
        if let Some(s) = session {
            let _ = self.client.revoke_device(&s.token, &s.device_id);
        }
    }
}

fn this_device() -> DeviceInfo {
    DeviceInfo {
        name: device_name(),
        platform: platform().into(),
        app_version: crate::runtime::APP_VERSION.into(),
        install_id: install_id(&current_user_data_dir()),
    }
}

/// Opens `url` in the default browser.
pub fn open_url(url: &str) -> bool {
    let (cmd, args): (&str, Vec<&str>) = if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else if cfg!(windows) {
        // Not `cmd /c start`: cmd reads `&` and `^` in the address as its own.
        ("rundll32", vec!["url.dll,FileProtocolHandler", url])
    } else {
        ("xdg-open", vec![url])
    };
    wraithgrid_process::background(cmd)
        .args(args)
        .spawn()
        .is_ok()
}
