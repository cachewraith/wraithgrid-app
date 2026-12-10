//! `backup:*` (src/main/ipc.ts): a copy of the settings as a file the user picks. The renderer
//! decides what goes in, and checks what comes out.

use serde_json::{json, Value};
use tauri::AppHandle;
use wraithgrid_core::paths::home_dir;

use super::{fail, ok};
use crate::panels::dialog::{self, Pick};

const BACKUP_MAX: usize = 256 * 1024;
const KIND: (&str, &[&str]) = ("Wraithgrid settings", &["json"]);
const MARKDOWN: (&str, &[&str]) = ("Markdown", &["md"]);

/// Same rule as `MARKDOWN_NAME` in ipc-contract.ts: `[a-z0-9][a-z0-9-]{0,78}.md`.
fn markdown_name_ok(n: &str) -> bool {
    let Some(stem) = n.strip_suffix(".md") else {
        return false;
    };
    let b = stem.as_bytes();
    !b.is_empty()
        && b.len() <= 79
        && b[0] != b'-'
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

pub async fn handle(
    app: &AppHandle,
    channel: &str,
    payload: Value,
) -> Option<Result<Value, String>> {
    let home = home_dir();
    Some(Ok(match channel {
        "backup:save" => {
            let text = match payload.get("text").and_then(Value::as_str) {
                Some(t) if t.len() <= BACKUP_MAX => t.to_string(),
                _ => return Some(Ok(fail("Could not save the settings"))),
            };
            // A plan's Markdown names its own file; anything but a plain slug.md is refused.
            let md = match payload.get("markdownName").and_then(Value::as_str) {
                Some(n) if markdown_name_ok(n) => Some(n.to_string()),
                Some(_) => return Some(Ok(fail("Could not save the file"))),
                None => None,
            };
            let (title, kind, name) = match &md {
                Some(n) => ("Save plan", MARKDOWN, n.as_str()),
                None => ("Export settings", KIND, "wraithgrid-settings.json"),
            };
            let pick = Pick::Save { file_name: name };
            let Some(file) = dialog::file(app, title, kind, &home, pick).await else {
                return Some(Ok(Value::Null));
            };
            let wrote = tauri::async_runtime::spawn_blocking(move || {
                wraithgrid_usage::write_file_atomic(&file, &text)
            })
            .await;
            match wrote {
                Ok(Ok(())) => ok(),
                _ if md.is_some() => fail("Could not save the file"),
                _ => fail("Could not save the settings"),
            }
        }
        "backup:open" => {
            let Some(file) = dialog::file(app, "Import settings", KIND, &home, Pick::Open).await
            else {
                return Some(Ok(Value::Null));
            };
            let read = tauri::async_runtime::spawn_blocking(move || {
                if std::fs::metadata(&file)?.len() > BACKUP_MAX as u64 {
                    return Ok(None);
                }
                std::fs::read_to_string(&file).map(Some)
            })
            .await;
            match read {
                Ok(Ok(Some(text))) => json!({ "ok": true, "text": text }),
                Ok(Ok(None)) => fail("That file is too large."),
                _ => fail("Could not read that file"),
            }
        }
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::markdown_name_ok;

    #[test]
    fn markdown_names() {
        assert!(markdown_name_ok("plan.md"));
        assert!(markdown_name_ok("plan-fix-login-2.md"));
        for bad in [
            "", ".md", "-x.md", "../x.md", "a/b.md", "Plan.md", "x.txt", "x.md.exe", "x .md",
        ] {
            assert!(!markdown_name_ok(bad), "{bad}");
        }
        assert!(!markdown_name_ok(&format!("{}.md", "a".repeat(80))));
    }
}
