//! `backup:*` (src/main/ipc.ts): a copy of the settings as a file the user picks. The renderer
//! decides what goes in, and checks what comes out.

use serde_json::{json, Value};
use tauri::AppHandle;
use wraithgrid_core::paths::home_dir;

use super::{fail, ok};
use crate::panels::dialog::{self, Pick};

const BACKUP_MAX: usize = 256 * 1024;
const KIND: (&str, &[&str]) = ("Wraithgrid settings", &["json"]);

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
            let pick = Pick::Save {
                file_name: "wraithgrid-settings.json",
            };
            let Some(file) = dialog::file(app, "Export settings", KIND, &home, pick).await else {
                return Some(Ok(Value::Null));
            };
            let wrote = tauri::async_runtime::spawn_blocking(move || {
                wraithgrid_usage::write_file_atomic(&file, &text)
            })
            .await;
            match wrote {
                Ok(Ok(())) => ok(),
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
