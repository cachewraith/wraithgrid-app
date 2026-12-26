//! Which systems computer use works on, and what to say on the others.

use wraithgrid_i18n::{mark, t, tr};

/// What the check reads, so that every case is tested.
pub struct Session<'a> {
    pub os: &'a str,
    pub env: &'a dyn Fn(&str) -> Option<String>,
}

/// Why it doesn't work here; Ok when it does.
///
/// Wayland: what the desktop portals give is less than the rules need. RemoteDesktop types and
/// clicks into whatever is in front, for the whole desktop, and tells the app neither which
/// window that is nor whose; ScreenCast shows the window the *user* picks, without saying which
/// process it belongs to. So "only the allowed app" and "never a password prompt" can't be
/// checked right before an action, and nothing tells the app that the user moved the mouse.
/// GlobalShortcuts could stop it, where a desktop has it.
pub fn support(s: &Session) -> Result<(), &'static str> {
    let set = |k: &str| (s.env)(k).is_some_and(|v| !v.is_empty());
    match s.os {
        "linux" => {
            let session = (s.env)("XDG_SESSION_TYPE").unwrap_or_default();
            if set("WAYLAND_DISPLAY") || session.eq_ignore_ascii_case("wayland") {
                return Err(tr(WAYLAND));
            }
            if !set("DISPLAY") {
                return Err(t!(
                    "Computer use needs an X11 session: there is no display here."
                ));
            }
            Ok(())
        }
        "macos" => Err(t!("Not available on macOS yet: only on Linux with X11.")),
        "windows" => Err(t!("Not available on Windows yet: only on Linux with X11.")),
        _ => Err(t!(
            "Not available on this system yet: only on Linux with X11."
        )),
    }
}

pub const WAYLAND: &str = mark!("Not available in a Wayland session. Wayland doesn’t tell an app which \
    window is in front or whose it is, nor that you moved the mouse, so Wraithgrid could not keep \
    an agent to the apps you allowed or pause for you. The desktop’s own sharing (the RemoteDesktop \
    and ScreenCast portals) only gives control of the whole desktop, or a picture of a window you \
    pick. Log in with an X11 session to use it.");

/// This process's own session.
pub fn here() -> Result<(), &'static str> {
    support(&Session {
        os: std::env::consts::OS,
        env: &|k| std::env::var(k).ok(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(os: &str, env: &[(&str, &str)]) -> Result<(), &'static str> {
        support(&Session {
            os,
            env: &|k| {
                env.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            },
        })
    }

    #[test]
    fn only_linux_on_x11_and_the_rest_says_why() {
        assert_eq!(
            at("linux", &[("DISPLAY", ":0"), ("XDG_SESSION_TYPE", "x11")]),
            Ok(())
        );
        assert_eq!(
            at("linux", &[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "")]),
            Ok(())
        );
        for wayland in [
            &[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-1")][..],
            &[("DISPLAY", ":0"), ("XDG_SESSION_TYPE", "wayland")],
        ] {
            assert!(at("linux", wayland).unwrap_err().contains("portals"));
        }
        assert!(at("linux", &[]).is_err());
        for os in ["macos", "windows", "freebsd"] {
            assert!(at(os, &[("DISPLAY", ":0")]).unwrap_err().contains("yet"));
        }
    }
}
