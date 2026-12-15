//! Which repository URLs and branch names Wraithgrid hands to `git` (`src/shared/git-url.ts`
//! in 2.16). Here rather than in the git crate because a `wraithgrid://clone` link (deep_link.rs)
//! is checked with the same rules before any dialog opens; the git crate re-exports them. The
//! URL may come from a web page, so only remote https/ssh forms pass: no local paths,
//! `file://`, `ext::` helpers or anything git would take as an option.

use std::sync::LazyLock;

use regex::Regex;

pub const CLONE_URL_MAX: usize = 2000;
pub const BRANCH_MAX: usize = 100;

/// `https://[user[:token]@]host[:port]/path`, `ssh://[user@]host[:port]/path`, or scp-like
/// `user@host:path` (git's own short ssh form).
static HTTPS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^https://(?:[^@/\s]+@)?[A-Za-z0-9][A-Za-z0-9.-]*(?::[0-9]{1,5})?/[A-Za-z0-9._~%/+-]+$",
    )
    .unwrap()
});
static SSH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^ssh://(?:[A-Za-z0-9._-]+@)?[A-Za-z0-9][A-Za-z0-9.-]*(?::[0-9]{1,5})?/[A-Za-z0-9._~%/+-]+$")
        .unwrap()
});
static SCP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z0-9._-]+@[A-Za-z0-9][A-Za-z0-9.-]*:[A-Za-z0-9._~/+][A-Za-z0-9._~%/+-]*$")
        .unwrap()
});

/// Whether `url` is a remote repository URL Wraithgrid will clone.
pub fn valid_clone_url(url: &str) -> bool {
    (1..=CLONE_URL_MAX).contains(&url.len())
        && !url.starts_with('-')
        && (HTTPS.is_match(url) || SSH.is_match(url) || SCP.is_match(url))
        && !url.contains("::")
}

/// What was typed (or a link gave), as the URL to clone (`normalizeCloneUrl`): trimmed,
/// GitHub's `owner/repo` as its https URL; None when it is not one Wraithgrid clones.
pub fn normalize_clone_url(input: &str) -> Option<String> {
    let url = input.trim();
    if let Some((owner, name)) = url.split_once('/') {
        let owner_ok = (1..=39).contains(&owner.len())
            && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let name_ok = (1..=100).contains(&name.len())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            && name != "."
            && name != "..";
        if owner_ok && name_ok {
            let name = name.strip_suffix(".git").unwrap_or(name);
            return Some(format!("https://github.com/{owner}/{name}.git"));
        }
    }
    valid_clone_url(url).then(|| url.to_string())
}

/// Branch names Wraithgrid passes to git: plain characters (`[A-Za-z0-9._/-]{1,100}`), no
/// leading `-`, no `..` or `//`, no `.lock`, `.` or `/` at the end.
pub fn valid_branch_name(name: &str) -> bool {
    (1..=BRANCH_MAX).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
        && !name.starts_with('-')
        && !name.contains("..")
        && !name.contains("//")
        && !name.ends_with(".lock")
        && !name.ends_with(['.', '/'])
}

/// A short `host/owner/repo` for a repository URL (`repoLabel`: "Cloning github.com/o/r…").
pub fn repo_label(url: &str) -> String {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
        .map(|r| {
            r.split_once('@')
                .filter(|(u, _)| !u.contains('/'))
                .map_or(r, |(_, h)| h)
        })
        .or_else(|| url.split_once('@').map(|(_, h)| h));
    let Some(rest) = rest else {
        return url.to_string();
    };
    let Some(at) = rest.find(['/', ':']) else {
        return url.to_string();
    };
    let (host, mut path) = (&rest[..at], &rest[at + 1..]);
    // `host:2222/o/r`: the port is no part of the label.
    if rest[at..].starts_with(':') {
        if let Some((port, p)) = path.split_once('/') {
            if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
                path = p;
            }
        }
    }
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty() || path.is_empty() {
        return url.to_string();
    }
    format!("{host}/{path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_remote_https_and_ssh_urls_only() {
        for ok in [
            "https://github.com/cachewraith/wraithgrid.git",
            "https://gitlab.example.com:8443/group/sub/repo.git",
            "https://user:tok@github.com/o/r.git",
            "ssh://git@host:2222/o/r",
            "git@github.com:o/r.git",
        ] {
            assert!(valid_clone_url(ok), "{ok}");
        }
        for bad in [
            "",
            "--upload-pack=touch /tmp/x",
            "file:///etc",
            "/home/me/repo",
            "ext::sh -c touch% /tmp/pwned",
            "http://github.com/o/r",
            "https://github.com/o/r\n",
            "ssh://-oProxyCommand=x/y",
            "git@-oProxyCommand:o/r",
        ] {
            assert!(!valid_clone_url(bad), "{bad:?}");
        }
    }

    #[test]
    fn clone_urls_as_typed() {
        let n = normalize_clone_url;
        assert_eq!(
            n(" owner/repo "),
            Some("https://github.com/owner/repo.git".into())
        );
        assert_eq!(n("o/r.git"), Some("https://github.com/o/r.git".into()));
        assert_eq!(
            n("git@github.com:o/r.git"),
            Some("git@github.com:o/r.git".into())
        );
        assert_eq!(n("file:///etc"), None);
        assert_eq!(n("o/.."), None);
        assert_eq!(n("-x/y z"), None);
        assert_eq!(n(""), None);
    }

    #[test]
    fn branch_names_stay_plain() {
        for ok in ["main", "feat/x-1", "release/2.18", "a_b.c"] {
            assert!(valid_branch_name(ok), "{ok}");
        }
        for bad in [
            "",
            "-x",
            "--upload-pack=x",
            "a..b",
            "a//b",
            "x.lock",
            "x/",
            "x.",
            "a b",
            "a~1",
            "a^",
            "a:b",
            "ü",
            &"a".repeat(BRANCH_MAX + 1),
        ] {
            assert!(!valid_branch_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn labels_a_repository_by_host_and_path() {
        assert_eq!(repo_label("https://github.com/o/r.git"), "github.com/o/r");
        assert_eq!(
            repo_label("https://u:t@gitlab.com/g/s/r/"),
            "gitlab.com/g/s/r"
        );
        assert_eq!(repo_label("ssh://git@host:2222/o/r"), "host/o/r");
        assert_eq!(repo_label("git@github.com:o/r.git"), "github.com/o/r");
        assert_eq!(repo_label("nothing"), "nothing");
    }
}
