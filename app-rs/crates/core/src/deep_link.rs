//! `beekumi://` links: the website's "Open in Beekumi" (`beekumi://clone?repo=…`),
//! parsed (2.16's `deep-link.ts` + `desktop-rs/src/ipc/links.rs`). Anyone can make one, so a
//! link only fills in New project for the user to confirm: nothing is cloned before they press
//! Clone, and its question waits in the first chat's message box, never sent by itself.
//!
//! A link arrives in argv (first launch on Linux/Windows), from a second launch over the
//! single-instance socket (one line, so no control characters), or as macOS's open-URL event.

use crate::git_url::{normalize_clone_url, valid_branch_name};

pub const SCHEME: &str = "beekumi://";
/// From when the app was called Wraithgrid: links already on web pages and in READMEs.
const OLD_SCHEME: &str = "wraithgrid://";

/// What follows our scheme, under either name.
fn after_scheme(link: &str) -> Option<&str> {
    [SCHEME, OLD_SCHEME].iter().find_map(|scheme| {
        link.get(..scheme.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
            .then(|| &link[scheme.len()..])
    })
}
/// The longest link kept at all; longer ones are dropped unread.
pub const LINK_MAX: usize = 8192;
/// The longest question kept from a link (`LINK_PROMPT_MAX`).
pub const LINK_PROMPT_MAX: usize = 4000;

/// A `beekumi://clone` link: what New project → A Git repository is filled in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneLink {
    /// The URL to clone, as `normalize_clone_url` gives it.
    pub repo: String,
    pub branch: Option<String>,
    /// For the first chat's box; empty when the link has none.
    pub prompt: String,
}

/// Why a link was not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// Not ours, too long, or more than one line.
    NotALink,
    /// Ours, but not `clone`.
    UnknownAction,
    /// A `%` escape that isn't one, or text that isn't UTF-8.
    BadEncoding,
    MissingRepo,
    BadRepo,
    BadBranch,
}

/// A link worth keeping and handing over: our scheme, bounded, one line.
pub fn is_link(link: &str) -> bool {
    link.len() <= LINK_MAX && after_scheme(link).is_some() && !link.chars().any(char::is_control)
}

/// The link this process was started with (`beekumi %U`), never the program itself.
pub fn link_in_args<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter()
        .skip(1)
        .map(|a| a.as_ref().to_string())
        .find(|a| is_link(a))
}

/// `beekumi://clone?repo=<url>[&branch=<b>][&prompt=<text>]`. The repository must be a
/// remote https/ssh URL (or GitHub's `owner/repo`) and a branch a plain branch name; the
/// question loses control characters (tabs and newlines stay) and is cut to
/// `LINK_PROMPT_MAX` characters.
pub fn parse_clone_link(link: &str) -> Result<CloneLink, LinkError> {
    let link = link.trim();
    let Some(rest) = after_scheme(link).filter(|_| is_link(link)) else {
        return Err(LinkError::NotALink);
    };
    let rest = rest.split('#').next().unwrap_or("");
    let (action, query) = rest.split_once('?').unwrap_or((rest, ""));
    if !action.trim_end_matches('/').eq_ignore_ascii_case("clone") {
        return Err(LinkError::UnknownAction);
    }
    // The first of each, as URLSearchParams.get does.
    let (mut repo, mut branch, mut prompt) = (None, None, None);
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let slot = match decode(k)?.as_str() {
            "repo" => &mut repo,
            "branch" => &mut branch,
            "prompt" => &mut prompt,
            _ => continue,
        };
        if slot.is_none() {
            *slot = Some(decode(v)?);
        }
    }
    let repo = repo.filter(|r| !r.trim().is_empty());
    let repo =
        normalize_clone_url(&repo.ok_or(LinkError::MissingRepo)?).ok_or(LinkError::BadRepo)?;
    let branch = match branch.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
        None => None,
        Some(b) if valid_branch_name(b) => Some(b.to_string()),
        Some(_) => return Err(LinkError::BadBranch),
    };
    let prompt: String = prompt
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n'))
        .collect::<String>()
        .trim()
        .chars()
        .take(LINK_PROMPT_MAX)
        .collect();
    Ok(CloneLink {
        repo,
        branch,
        prompt,
    })
}

/// `application/x-www-form-urlencoded`: `+` is a space, `%XX` a byte; the bytes must be UTF-8.
fn decode(s: &str) -> Result<String, LinkError> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = b.get(i + 1..i + 3).ok_or(LinkError::BadEncoding)?;
                let hex = std::str::from_utf8(hex).map_err(|_| LinkError::BadEncoding)?;
                out.push(u8::from_str_radix(hex, 16).map_err(|_| LinkError::BadEncoding)?);
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8(out).map_err(|_| LinkError::BadEncoding)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(link: &str) -> CloneLink {
        parse_clone_link(link).unwrap_or_else(|e| panic!("{link}: {e:?}"))
    }

    #[test]
    fn reads_a_clone_link() {
        assert_eq!(
            ok("beekumi://clone?repo=https%3A%2F%2Fgithub.com%2Fo%2Fr.git&branch=dev&prompt=Fix+the+%22tests%22%0Aplease"),
            CloneLink {
                repo: "https://github.com/o/r.git".into(),
                branch: Some("dev".into()),
                prompt: "Fix the \"tests\"\nplease".into(),
            }
        );
        // Links made while the app was called Wraithgrid.
        assert_eq!(
            ok("wraithgrid://clone?repo=o/r&branch=dev"),
            ok("beekumi://clone?repo=o/r&branch=dev")
        );
        // Case of the scheme and action, a trailing slash, a fragment, GitHub's shorthand.
        assert_eq!(
            ok("Beekumi://Clone/?repo=o/r#x"),
            CloneLink {
                repo: "https://github.com/o/r.git".into(),
                branch: None,
                prompt: String::new(),
            }
        );
        // ssh forms, an empty branch, unknown keys, the first of a repeated key.
        let l = ok("beekumi://clone?x=1&repo=git%40github.com%3Ao%2Fr.git&branch=&repo=evil/x");
        assert_eq!(l.repo, "git@github.com:o/r.git");
        assert_eq!(l.branch, None);
    }

    #[test]
    fn rejects_anything_but_beekumi_clone() {
        use LinkError::*;
        for (link, why) in [
            ("https://github.com/o/r", NotALink),
            ("beekumi:/clone?repo=o/r", NotALink),
            ("beekumi://clone\n?repo=o/r", NotALink),
            ("beekumi://open?repo=o/r", UnknownAction),
            ("beekumi://?repo=o/r", UnknownAction),
            ("beekumi://clonex?repo=o/r", UnknownAction),
            ("beekumi://clone", MissingRepo),
            ("beekumi://clone?repo=", MissingRepo),
            ("beekumi://clone?repo=%zz", BadEncoding),
            ("beekumi://clone?repo=%ff", BadEncoding),
            ("beekumi://clone?repo=o/r&prompt=%E2%82", BadEncoding),
        ] {
            assert_eq!(parse_clone_link(link), Err(why), "{link:?}");
        }
        let long = format!("beekumi://clone?repo=o/r&prompt={}", "a".repeat(LINK_MAX));
        assert_eq!(parse_clone_link(&long), Err(NotALink));
    }

    #[test]
    fn rejects_repositories_git_should_not_be_given() {
        for repo in [
            "file%3A%2F%2F%2Fetc",
            "%2Fhome%2Fme%2Frepo",
            "..%2Frepo",
            "http%3A%2F%2Fgithub.com%2Fo%2Fr",
            "ftp%3A%2F%2Fh%2Fo%2Fr",
            "ext%3A%3Ash%20-c%20touch%20x",
            "--upload-pack%3Dtouch%20x",
            "-uhttps%3A%2F%2Fh%2Fo%2Fr",
            "ssh%3A%2F%2F-oProxyCommand%3Dx%2Fy",
            "https%3A%2F%2Fgithub.com%2Fo%2Fr%20two",
        ] {
            let link = format!("beekumi://clone?repo={repo}");
            assert_eq!(parse_clone_link(&link), Err(LinkError::BadRepo), "{link}");
        }
    }

    #[test]
    fn rejects_odd_branch_names() {
        for b in [
            "-x",
            "--upload-pack%3Dx",
            "a..b",
            "a%20b",
            "x.lock",
            "x%2F",
            "a~1",
            "%E2%9C%93",
            "a%0Ab",
        ] {
            let link = format!("beekumi://clone?repo=o/r&branch={b}");
            assert_eq!(parse_clone_link(&link), Err(LinkError::BadBranch), "{link}");
        }
    }

    #[test]
    fn the_question_loses_control_characters_and_is_bounded() {
        let l = ok("beekumi://clone?repo=o/r&prompt=%1B%5B31mhi%07%09there%0D%0A%00");
        assert_eq!(l.prompt, "[31mhi\tthere");
        let long = format!(
            "beekumi://clone?repo=o/r&prompt={}",
            "a".repeat(LINK_PROMPT_MAX + 10)
        );
        assert_eq!(ok(&long).prompt.chars().count(), LINK_PROMPT_MAX);
    }

    #[test]
    fn finds_the_link_among_the_arguments_but_never_the_program() {
        assert_eq!(
            link_in_args(["beekumi", "--x", "beekumi://clone?repo=a"]),
            Some("beekumi://clone?repo=a".into())
        );
        assert_eq!(link_in_args(["beekumi://clone"]), None);
        assert_eq!(link_in_args(["beekumi", "/home/me"]), None);
        assert!(is_link("BEEKUMI://clone"));
        assert!(!is_link("beekumi://clone\topen"));
    }
}
