//! What the server tells a running app: its minimum version (`/v1/config` `minAppVersion`) and
//! the announcements for this user (`GET /v1/announcements`). Read leniently: an older server
//! without `url`/`level`, unknown fields, or a bad item never break the rest.

use serde_json::{json, Value};

/// Announcements passed on per answer, and the lengths kept of each.
pub const MAX_ANNOUNCEMENTS: usize = 20;
const MAX_ID: usize = 100;
const MAX_TITLE: usize = 120;
const MAX_BODY: usize = 600;
const MAX_URL: usize = 2048;

/// The levels the app knows; anything else is `info`.
pub const LEVELS: [&str; 3] = ["info", "update", "important"];

/// `minAppVersion` from the public config; None when missing, null or empty.
pub fn min_app_version(config: &Value) -> Option<String> {
    config["minAppVersion"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.len() <= 64)
        .map(String::from)
}

/// Plain text at most `max` characters, without control characters (newlines kept in bodies).
fn clean(s: &str, max: usize, newlines: bool) -> String {
    s.chars()
        .filter(|c| !c.is_control() || (newlines && *c == '\n'))
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// A link the app may open: https only, no spaces or control characters.
fn https_url(v: &Value) -> Option<String> {
    let url = v.as_str()?.trim();
    let ok = url.len() <= MAX_URL
        && url.len() > "https://".len()
        && url[..8].eq_ignore_ascii_case("https://")
        && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then(|| url.to_owned())
}

/// `{ announcements: [{ id, title, body, createdAt, url?, level? }] }` → the items the renderer
/// gets, newest first as the server sent them: `{ id, title, body, createdAt, url, level }`.
/// Items without an id, or with neither title nor body, are dropped.
pub fn parse_announcements(answer: &Value) -> Vec<Value> {
    let Some(items) = answer["announcements"].as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|a| {
            let id = a["id"]
                .as_str()
                .map(str::trim)
                .filter(|id| !id.is_empty() && id.len() <= MAX_ID)?;
            let title = clean(a["title"].as_str().unwrap_or_default(), MAX_TITLE, false);
            let body = clean(a["body"].as_str().unwrap_or_default(), MAX_BODY, true);
            if title.is_empty() && body.is_empty() {
                return None;
            }
            let level = a["level"]
                .as_str()
                .filter(|l| LEVELS.contains(l))
                .unwrap_or("info");
            Some(json!({
                "id": id,
                "title": title,
                "body": body,
                "createdAt": a["createdAt"].as_str(),
                "url": https_url(&a["url"]),
                "level": level,
            }))
        })
        .take(MAX_ANNOUNCEMENTS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_version_from_the_config() {
        assert_eq!(
            min_app_version(&json!({ "minAppVersion": "2.16.0" })).as_deref(),
            Some("2.16.0")
        );
        assert_eq!(min_app_version(&json!({ "minAppVersion": null })), None);
        assert_eq!(min_app_version(&json!({ "minAppVersion": " " })), None);
        assert_eq!(min_app_version(&json!({})), None);
        assert_eq!(min_app_version(&Value::Null), None);
    }

    #[test]
    fn an_old_server_without_url_or_level_still_works() {
        let old = json!({ "announcements": [
            { "id": "ann_1", "title": "Maintenance", "body": "Tonight.", "createdAt": "2026-12-10T08:00:00.000Z" }
        ] });
        assert_eq!(
            parse_announcements(&old),
            vec![json!({
                "id": "ann_1", "title": "Maintenance", "body": "Tonight.",
                "createdAt": "2026-12-10T08:00:00.000Z", "url": null, "level": "info"
            })]
        );
    }

    #[test]
    fn new_fields_are_checked_and_bad_items_dropped() {
        let answer = json!({ "announcements": [
            { "id": "ann_2", "title": "Update", "body": "Line one\nline two\u{7}", "url": "https://wraithgrid.dev/x", "level": "important", "extra": 1 },
            { "id": "ann_3", "title": "Link", "body": "", "url": "javascript:alert(1)", "level": "urgent" },
            { "id": "ann_4", "title": "Plain", "body": "b", "url": "http://insecure.dev" },
            { "id": "ann_5", "title": "Spaces", "body": "b", "url": "https://a.dev/ x" },
            { "title": "No id", "body": "x" },
            { "id": "ann_6", "title": " ", "body": "" },
            "nonsense"
        ] });
        let got = parse_announcements(&answer);
        assert_eq!(got.len(), 4);
        assert_eq!(got[0]["level"], "important");
        assert_eq!(got[0]["url"], "https://wraithgrid.dev/x");
        assert_eq!(got[0]["body"], "Line one\nline two");
        assert!(got[0].get("extra").is_none());
        assert_eq!(got[1]["level"], "info");
        assert_eq!(got[1]["url"], Value::Null);
        assert_eq!(got[2]["url"], Value::Null);
        assert_eq!(got[3]["url"], Value::Null);
        assert_eq!(
            parse_announcements(&json!({ "error": "x" })),
            Vec::<Value>::new()
        );
        assert_eq!(parse_announcements(&Value::Null), Vec::<Value>::new());
    }

    #[test]
    fn long_answers_are_capped() {
        let many: Vec<Value> = (0..40)
            .map(|i| json!({ "id": format!("ann_{i}"), "title": "t".repeat(500), "body": "b" }))
            .collect();
        let got = parse_announcements(&json!({ "announcements": many }));
        assert_eq!(got.len(), MAX_ANNOUNCEMENTS);
        assert_eq!(got[0]["title"].as_str().unwrap().len(), MAX_TITLE);
    }
}
