//! The naming rules of the Add account dialog (`AddAccountDialog.tsx`): a name nobody has yet,
//! a name taken from the login's email, and the other account already on that login. Pure, so
//! the dialog only draws.

use crate::agent_cli::AgentCli;
use crate::config::Account;

/// Account names are kept to 64 characters (`add_account`, `rename_account`).
const NAME_MAX: usize = 64;
/// The email's local part kept for a name (`local.slice(0, 48)`).
const LOCAL_MAX: usize = 48;
/// The domain's first label added on a clash: short enough that `local-org-NN` fits NAME_MAX.
const ORG_MAX: usize = NAME_MAX - LOCAL_MAX - 1 - 3;

/// Names compare trimmed and without case (`sameName`).
pub fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// A name no other account has: `base`, else `base-2`, `base-3`… (`freeName`). `this` is the
/// account being named, whose own name does not count as taken.
pub fn free_name(base: &str, accounts: &[Account], this: Option<&str>) -> String {
    let taken = |n: &str| {
        accounts
            .iter()
            .any(|a| Some(a.id.as_str()) != this && same_name(&a.name, n))
    };
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base}-{i}"))
        .find(|n| !taken(n))
        .expect("some name is free")
}

/// From the login's email (`nameFromEmail`): its local part, lower case and at most 48
/// characters, with the domain's first label added when that name is taken; "account" when
/// there is no local part. Control characters never make it into a name.
pub fn name_from_email(email: &str, accounts: &[Account], this: Option<&str>) -> String {
    let lower = email.trim().to_lowercase();
    let mut parts = lower.split('@');
    let clean = |s: &str, max: usize| -> String {
        s.chars()
            .filter(|c| !c.is_control())
            .take(max)
            .collect::<String>()
            .trim()
            .to_string()
    };
    let local = clean(parts.next().unwrap_or(""), LOCAL_MAX);
    let domain = parts.next().unwrap_or("");
    let base = if local.is_empty() {
        "account".to_string()
    } else {
        local
    };
    let taken = accounts
        .iter()
        .any(|a| Some(a.id.as_str()) != this && same_name(&a.name, &base));
    let org = clean(domain.split('.').next().unwrap_or(""), ORG_MAX);
    let name = if taken && !org.is_empty() {
        format!("{base}-{org}")
    } else {
        base
    };
    free_name(&name, accounts, this)
}

/// Another account of `cli` already on the login `email` (as far as `email_of`, what each
/// account's chats said, knows): two accounts on one login share its usage limits.
pub fn login_twin<'a>(
    accounts: &'a [Account],
    email_of: impl Fn(&str) -> Option<String>,
    cli: AgentCli,
    email: &str,
    this: Option<&str>,
) -> Option<&'a Account> {
    let email = email.trim();
    if email.is_empty() {
        return None;
    }
    accounts.iter().find(|a| {
        Some(a.id.as_str()) != this
            && a.cli == cli
            && email_of(&a.id).is_some_and(|e| e.trim().to_lowercase() == email.to_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Extra;

    fn account(id: &str, name: &str, cli: AgentCli) -> Account {
        Account {
            id: id.into(),
            name: name.into(),
            cli,
            config_dir: format!("~/.wraithgrid/accounts/{id}"),
            color: "#7c5cff".into(),
            signed_in: true,
            imported: false,
            icon: String::new(),
            folder_id: None,
            extra: Extra::new(),
        }
    }

    #[test]
    fn free_name_counts_up_past_taken_ones() {
        let list = vec![
            account("a", "Claude", AgentCli::Claude),
            account("b", "claude-2", AgentCli::Claude),
        ];
        assert_eq!(free_name("Codex", &list, None), "Codex");
        assert_eq!(free_name("Claude", &list, None), "Claude-3");
        // An account's own name is free for itself.
        assert_eq!(free_name("Claude", &list, Some("a")), "Claude");
        assert!(same_name(" Work ", "work"));
        assert!(!same_name("work", "work2"));
    }

    #[test]
    fn names_come_from_the_local_part() {
        assert_eq!(
            name_from_email("Jane.Doe@Example.com", &[], None),
            "jane.doe"
        );
        assert_eq!(
            name_from_email("  bob+tag@corp.io \n", &[], None),
            "bob+tag"
        );
        // No local part, no @, nothing at all.
        assert_eq!(name_from_email("@example.com", &[], None), "account");
        assert_eq!(name_from_email("", &[], None), "account");
        assert_eq!(name_from_email("   ", &[], None), "account");
        assert_eq!(name_from_email("nodomain", &[], None), "nodomain");
        // Only the first two parts count, as `split('@')` destructured.
        assert_eq!(name_from_email("a@b@c", &[], None), "a");
        // Control characters are dropped.
        assert_eq!(name_from_email("ev\u{7}il\n@x.com", &[], None), "evil");
    }

    #[test]
    fn unicode_is_lowered_and_cut_by_characters() {
        assert_eq!(name_from_email("ÄLICE@münchen.de", &[], None), "älice");
        let long = format!("{}@example.com", "é".repeat(60));
        let name = name_from_email(&long, &[], None);
        assert_eq!(name.chars().count(), 48);
        assert!(name.chars().all(|c| c == 'é'));
        let emoji = format!("{}@x.io", "😀".repeat(50));
        assert_eq!(name_from_email(&emoji, &[], None).chars().count(), 48);
    }

    #[test]
    fn a_taken_name_gets_the_domain_then_a_number() {
        let list = vec![account("a", "jane", AgentCli::Claude)];
        assert_eq!(name_from_email("jane@acme.com", &list, None), "jane-acme");
        // Its own name is not a clash.
        assert_eq!(name_from_email("jane@acme.com", &list, Some("a")), "jane");
        let list = vec![
            account("a", "jane", AgentCli::Claude),
            account("b", "Jane-Acme", AgentCli::Codex),
        ];
        assert_eq!(name_from_email("jane@acme.com", &list, None), "jane-acme-2");
        // No domain to add: a number.
        assert_eq!(name_from_email("jane", &list, None), "jane-2");
        assert_eq!(name_from_email("jane@", &list, None), "jane-2");
    }

    #[test]
    fn names_stay_within_the_cap() {
        let local = "a".repeat(80);
        let org = "b".repeat(80);
        let email = format!("{local}@{org}.com");
        let mut list = vec![account("x", &"a".repeat(48), AgentCli::Claude)];
        let first = name_from_email(&email, &list, None);
        assert_eq!(first, format!("{}-{}", "a".repeat(48), "b".repeat(ORG_MAX)));
        list.push(account("y", &first, AgentCli::Claude));
        let second = name_from_email(&email, &list, None);
        assert_eq!(second, format!("{first}-2"));
        assert!(second.chars().count() <= NAME_MAX);
    }

    #[test]
    fn twins_share_the_provider_and_the_email() {
        let list = vec![
            account("a", "work", AgentCli::Claude),
            account("b", "codex", AgentCli::Codex),
            account("new", "Claude", AgentCli::Claude),
        ];
        let emails = |id: &str| match id {
            "a" | "b" | "new" => Some("Jane@Acme.com".to_string()),
            _ => None,
        };
        let twin = login_twin(
            &list,
            emails,
            AgentCli::Claude,
            "jane@acme.com",
            Some("new"),
        );
        assert_eq!(twin.map(|a| a.id.as_str()), Some("a"));
        // Same email on another provider is not a twin.
        let twin = login_twin(&list, emails, AgentCli::Codex, "jane@acme.com", Some("b"));
        assert!(twin.is_none());
        // Another email, an empty one, or an account whose email is unknown: none.
        assert!(login_twin(&list, emails, AgentCli::Claude, "bob@acme.com", None).is_none());
        assert!(login_twin(&list, emails, AgentCli::Claude, "  ", None).is_none());
        assert!(login_twin(&list, |_| None, AgentCli::Claude, "jane@acme.com", None).is_none());
    }
}
