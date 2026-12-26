//! What a plugin may read or reach (ADR 0007, section 4). `Asks` is what a manifest wants;
//! `Grant` is what the user agreed to, minus what was turned off since. The broker looks at the
//! grant at every call, so turning something off works at once.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use url::{Host, Url};

pub const HOSTS_MAX: usize = 10;

/// The permissions a manifest asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Asks {
    /// `chats.read`
    pub chats: bool,
    /// `files.read`
    pub files: bool,
    /// `net`: these exact hosts.
    pub hosts: BTreeSet<String>,
}

/// One entry of `permissions` in a manifest or the catalog.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Wanted {
    kind: String,
    #[serde(default)]
    hosts: Vec<String>,
}

/// One permission as the dialogs and Settings list it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Permission {
    Chats,
    Files,
    Host(String),
}

/// A public name such as `api.example.com`: no address, no wildcard, no port, nothing local.
pub fn is_host(s: &str) -> bool {
    let part = |p: &str| !p.is_empty() && !p.starts_with('-') && !p.ends_with('-');
    let names = s.contains('.') && s.len() <= 253 && s.split('.').all(part);
    let local = [
        ".local",
        ".localhost",
        ".internal",
        ".lan",
        ".home",
        ".arpa",
        ".onion",
    ];
    names
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
        && !local.iter().any(|l| s.ends_with(l))
        && Url::parse(&format!("https://{s}/"))
            .is_ok_and(|u| matches!(u.host(), Some(Host::Domain(d)) if d == s))
}

impl Asks {
    pub(crate) fn parse(list: &[Wanted]) -> Result<Asks, String> {
        let mut out = Asks::default();
        for w in list {
            match w.kind.as_str() {
                "chats.read" => out.chats = true,
                "files.read" => out.files = true,
                "net" => {
                    if w.hosts.is_empty() {
                        return Err("The net permission names no host.".into());
                    }
                    for h in &w.hosts {
                        if !is_host(h) {
                            return Err(format!(
                                "“{}” is not a host a plugin can ask for.",
                                crate::text::line(h, 80)
                            ));
                        }
                        out.hosts.insert(h.clone());
                    }
                }
                other => {
                    return Err(format!(
                        "This version of Wraithgrid doesn't know the permission “{}”.",
                        crate::text::line(other, 40)
                    ))
                }
            }
        }
        if out.hosts.len() > HOSTS_MAX {
            return Err(format!("A plugin can ask for {HOSTS_MAX} hosts at most."));
        }
        Ok(out)
    }

    pub fn is_empty(&self) -> bool {
        *self == Asks::default()
    }

    pub fn reads(&self) -> bool {
        self.chats || self.files
    }

    pub fn list(&self) -> Vec<Permission> {
        let mut out = Vec::new();
        if self.chats {
            out.push(Permission::Chats);
        }
        if self.files {
            out.push(Permission::Files);
        }
        out.extend(self.hosts.iter().cloned().map(Permission::Host));
        out
    }

    pub fn has(&self, p: &Permission) -> bool {
        match p {
            Permission::Chats => self.chats,
            Permission::Files => self.files,
            Permission::Host(h) => self.hosts.contains(h),
        }
    }

    fn set(&mut self, p: &Permission, on: bool) {
        match p {
            Permission::Chats => self.chats = on,
            Permission::Files => self.files = on,
            Permission::Host(h) if on => {
                self.hosts.insert(h.clone());
            }
            Permission::Host(h) => {
                self.hosts.remove(h);
            }
        }
    }

    /// What of this isn't in `other`.
    pub fn beyond(&self, other: &Asks) -> Vec<Permission> {
        self.list().into_iter().filter(|p| !other.has(p)).collect()
    }
}

/// What the user agreed to for one plugin.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Grant {
    pub agreed: Asks,
    /// Agreed to, then turned off in Settings.
    pub off: Asks,
    /// The projects whose chats and files it may read (their ids).
    pub projects: BTreeSet<String>,
    /// It could read something once: its storage may hold that still.
    pub ever_read: bool,
}

impl Grant {
    /// Agreed at an install or an update: exactly what this version asks.
    pub fn agree(&mut self, asks: &Asks, projects: BTreeSet<String>) {
        self.agreed = asks.clone();
        self.off = Asks {
            chats: self.off.chats && asks.chats,
            files: self.off.files && asks.files,
            hosts: self.off.hosts.intersection(&asks.hosts).cloned().collect(),
        };
        self.projects = if asks.reads() {
            projects
        } else {
            BTreeSet::new()
        };
        self.ever_read |= asks.reads();
    }

    pub fn allows(&self, p: &Permission) -> bool {
        self.agreed.has(p) && !self.off.has(p)
    }

    pub fn switch(&mut self, p: &Permission, on: bool) {
        self.off.set(p, !on && self.agreed.has(p));
    }

    pub fn in_project(&self, project: &str) -> bool {
        self.projects.contains(project)
    }

    /// What a new version wants that wasn't agreed to: the user is asked again. A grant that
    /// once read and now gains the network counts as new in whole (`warns`).
    pub fn new_in(&self, asks: &Asks) -> Vec<Permission> {
        asks.beyond(&self.agreed)
    }
}

/// Whether the dialog has to say that what is read can be sent away: a plugin that reads, or
/// ever read, with a host to send it to. A host doesn't say whose account receives it.
pub fn can_send_away(asks: &Asks, ever_read: bool) -> bool {
    !asks.hosts.is_empty() && (asks.reads() || ever_read)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(chats: bool, files: bool, hosts: &[&str]) -> Asks {
        Asks {
            chats,
            files,
            hosts: hosts.iter().map(|h| h.to_string()).collect(),
        }
    }

    #[test]
    fn only_public_names_are_hosts() {
        for ok in ["api.github.com", "hooks.slack.com", "a-b.example.co"] {
            assert!(is_host(ok), "{ok}");
        }
        for bad in [
            "localhost",
            "127.0.0.1",
            "10.0.0.1",
            "2130706433",
            "0x7f.1",
            "[::1]",
            "*.example.com",
            "example.com:8080",
            "example.com/x",
            "user@example.com",
            "EXAMPLE.com",
            "router.local",
            "metadata.google.internal",
            "example.com.",
            "",
            ".",
            "a..b",
            "x.localhost",
        ] {
            assert!(!is_host(bad), "{bad}");
        }
    }

    #[test]
    fn an_update_that_asks_for_more_is_seen() {
        let mut g = Grant::default();
        g.agree(&asks(true, false, &["a.com"]), ["p".to_string()].into());
        assert!(g.new_in(&asks(true, false, &[])).is_empty());
        assert_eq!(
            g.new_in(&asks(true, true, &["a.com", "b.com"])),
            [Permission::Files, Permission::Host("b.com".into())]
        );
        // The grant shrinks to what the new version asks, and what it read is remembered.
        g.agree(&asks(false, false, &["a.com"]), BTreeSet::new());
        assert!(!g.allows(&Permission::Chats) && g.projects.is_empty() && g.ever_read);
        assert_eq!(
            g.new_in(&asks(true, false, &["a.com"])),
            [Permission::Chats]
        );
        assert!(can_send_away(&g.agreed, g.ever_read));
        assert!(!can_send_away(&g.agreed, false));
    }

    #[test]
    fn turned_off_stays_off_through_an_update() {
        let mut g = Grant::default();
        let a = asks(true, false, &["a.com"]);
        g.agree(&a, BTreeSet::new());
        g.switch(&Permission::Chats, false);
        assert!(!g.allows(&Permission::Chats) && g.allows(&Permission::Host("a.com".into())));
        g.agree(&a, BTreeSet::new());
        assert!(!g.allows(&Permission::Chats));
        g.switch(&Permission::Chats, true);
        assert!(g.allows(&Permission::Chats));
        // Nothing the user never agreed to can be switched on.
        g.switch(&Permission::Files, true);
        assert!(!g.allows(&Permission::Files));
    }
}
