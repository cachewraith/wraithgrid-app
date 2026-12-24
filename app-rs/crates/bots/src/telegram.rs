//! Telegram's Bot API (<https://core.telegram.org/bots/api>). Messages are asked for with
//! `getUpdates`, a request the server holds until something comes, so this computer needs no
//! address of its own. Asking for update N+1 is what confirms N: it is only done once N is in
//! the `Book`.
//!
//! The token is part of every address, so no address may ever be shown or logged.

use std::time::Duration;

use serde_json::{json, Value};
use wraithgrid_secrets::Secret;

use crate::book::{Arrived, Attached, Book, Heard};
use crate::net::{time_for, Body, Fail, Http, NoAnswer, Request};
use crate::text::{line, scrub};
use crate::{Button, Messenger, Place, Platform, Press, Stop, Who, FILE_MAX};

pub const API: &str = "https://api.telegram.org";
/// How long the server holds a `getUpdates` that has nothing.
const HOLD_S: u64 = 30;
const QUICK: Duration = Duration::from_secs(20);
const ANSWER_MAX: u64 = 8 * 1024 * 1024;
/// After a week without updates their numbers start again at random; asking from the old number
/// would then throw new ones away. Before that, everything up to it is confirmed and the number
/// can be left out.
const NUMBERS_LAST_MS: i64 = 6 * 24 * 60 * 60 * 1000;
/// Telegram shows a photo up to this size; a larger one goes as a file.
const PHOTO_MAX: usize = 10 * 1024 * 1024;

pub struct Telegram {
    token: Secret,
    base: String,
    http: Http,
}

/// A number or string id as text.
fn id(v: &Value) -> String {
    match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn who(v: &Value) -> Who {
    let name = [s(v, "first_name"), s(v, "last_name")].join(" ");
    Who {
        id: id(&v["id"]),
        name: line(&name, 80),
        at: s(v, "username").into(),
    }
}

fn place(v: &Value) -> Place {
    Place {
        id: id(&v["id"]),
        private: s(v, "type") == "private",
        title: line(s(v, "title"), 80),
    }
}

/// The files of a message: a photo in its largest size, a document, a voice note…
fn files(m: &Value) -> Vec<Attached> {
    let one = |v: &Value, name: &str| {
        let id = s(v, "file_id");
        let size = v["file_size"].as_u64();
        (!id.is_empty()).then(|| Attached {
            id: id.into(),
            name: line(
                Some(s(v, "file_name"))
                    .filter(|n| !n.is_empty())
                    .unwrap_or(name),
                120,
            ),
            size,
            path: None,
            problem: None,
        })
    };
    let photo = m["photo"]
        .as_array()
        .and_then(|sizes| sizes.last())
        .and_then(|p| one(p, "photo.jpg"));
    let rest = [
        ("document", "file"),
        ("voice", "voice.ogg"),
        ("audio", "audio.mp3"),
        ("video", "video.mp4"),
        ("video_note", "video.mp4"),
    ];
    photo
        .into_iter()
        .chain(rest.iter().filter_map(|(k, name)| one(&m[*k], name)))
        .collect()
}

/// One update as a message or a pressed button; None for what a bot has no use for.
fn read(u: &Value) -> Option<Arrived> {
    let key = format!("u{}", u["update_id"].as_i64()?);
    if let Some(q) = u.get("callback_query") {
        let m = &q["message"];
        return Some(Arrived {
            key,
            place: place(&m["chat"]),
            from: who(&q["from"]),
            at: crate::now_ms(),
            press: Some(Press {
                data: s(q, "data").into(),
                callback: id(&q["id"]),
                message: id(&m["message_id"]),
            }),
            ..Arrived::default()
        });
    }
    let m = u.get("message")?;
    let from = m.get("from")?;
    // Other bots, and "group moved" and the like, which nobody wrote.
    if from["is_bot"] == true {
        return None;
    }
    let files = files(m);
    let text = [s(m, "text"), s(m, "caption")].concat();
    if text.is_empty() && files.is_empty() {
        return None;
    }
    Some(Arrived {
        key,
        place: place(&m["chat"]),
        from: who(from),
        at: m["date"].as_i64().unwrap_or(0) * 1000,
        text,
        forwarded: m.get("forward_origin").is_some(),
        files,
        ..Arrived::default()
    })
}

impl Telegram {
    /// `base`: `API`, or a test's own server.
    pub fn new(token: Secret, base: &str, http: Http) -> Telegram {
        Telegram {
            token,
            base: base.trim_end_matches('/').into(),
            http,
        }
    }

    fn call(&self, method: &str, body: Body, timeout: Duration) -> Result<Value, Fail> {
        let url = format!("{}/bot{}/{method}", self.base, self.token.expose());
        let r = (self.http)(&Request {
            url: &url,
            bearer: None,
            body,
            timeout,
            max: ANSWER_MAX,
        })
        .map_err(Fail::Network)?;
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        if v["ok"] == true {
            return Ok(v["result"].clone());
        }
        let said = line(&scrub(s(&v, "description"), &[&self.token]), 200);
        let code = v["error_code"].as_u64().unwrap_or(r.status.into());
        Err(match code {
            // 404: an address with a token that never was one.
            401 | 404 => Fail::Token,
            409 => Fail::Taken,
            429 => Fail::Busy(
                v["parameters"]["retry_after"]
                    .as_u64()
                    .or(r.retry_after)
                    .unwrap_or(5),
            ),
            403 | 413 => Fail::Undeliverable(said),
            400 if [
                "chat not found",
                "group chat was upgraded",
                "PEER_ID_INVALID",
                "user is deactivated",
            ]
            .iter()
            .any(|w| said.contains(w)) =>
            {
                Fail::Undeliverable(said)
            }
            500..=599 => Fail::Server(code as u16),
            _ if said.is_empty() => Fail::Server(code as u16),
            _ => Fail::Said(said),
        })
    }

    fn ask(&self, method: &str, v: Value) -> Result<Value, Fail> {
        self.call(method, Body::Json(v.to_string()), QUICK)
    }

    fn keyboard(buttons: &[Button]) -> Value {
        // One under the other: an option's text can be long.
        let rows: Vec<Value> = buttons
            .iter()
            .map(|b| json!([{ "text": b.label, "callback_data": b.data }]))
            .collect();
        json!({ "inline_keyboard": rows })
    }
}

impl Messenger for Telegram {
    fn platform(&self) -> Platform {
        Platform::Telegram
    }

    fn check(&self) -> Result<Who, Fail> {
        let me = who(&self.ask("getMe", json!({}))?);
        // Its messages go to a server somewhere: asking for them here would be refused.
        let hook = self.ask("getWebhookInfo", json!({}))?;
        if !s(&hook, "url").is_empty() {
            return Err(Fail::Taken);
        }
        Ok(me)
    }

    fn listen(&self, book: &Book, stop: &Stop, heard: &dyn Heard) -> Result<(), Fail> {
        let menu: Vec<Value> = crate::commands::COMMANDS
            .iter()
            .map(|(c, d)| json!({ "command": c, "description": d }))
            .collect();
        // Only a help for typing; without it the commands work as well.
        let _ = self.ask("setMyCommands", json!({ "commands": menu }));
        // The first one answers at once: then it is known that it works.
        let mut hold = 0;
        while !stop.stopped() {
            let (next, last_at, confirmed) = book.read(|s| (s.next, s.last_at, s.confirmed));
            let mut ask = json!({
                "timeout": hold,
                "limit": 50,
                "allowed_updates": ["message", "callback_query"],
            });
            let old = confirmed && crate::now_ms() - last_at > NUMBERS_LAST_MS;
            if next > 0 && !old {
                ask["offset"] = next.into();
            }
            let got = self.call(
                "getUpdates",
                Body::Json(ask.to_string()),
                Duration::from_secs(hold + 15),
            )?;
            if !confirmed {
                book.change(|s| s.confirmed = true).map_err(Fail::Said)?;
            }
            heard.up();
            hold = HOLD_S;
            let list = got.as_array().cloned().unwrap_or_default();
            let Some(last) = list.iter().filter_map(|u| u["update_id"].as_i64()).max() else {
                continue;
            };
            let batch = list.iter().filter_map(read).collect();
            // Not written down: not confirmed either, so it comes again.
            heard.arrived(batch, Some(last + 1)).map_err(Fail::Said)?;
        }
        Ok(())
    }

    fn send_text(&self, place: &str, text: &str, buttons: &[Button]) -> Result<(), Fail> {
        let mut m = json!({
            "chat_id": place,
            "text": text,
            // Telegram would open links an agent wrote.
            "link_preview_options": { "is_disabled": true },
        });
        if !buttons.is_empty() {
            m["reply_markup"] = Telegram::keyboard(buttons);
        }
        self.ask("sendMessage", m).map(|_| ())
    }

    fn send_file(&self, place: &str, name: &str, bytes: &[u8]) -> Result<(), Fail> {
        let send = |method: &str, field: &str| {
            let body = Body::File {
                fields: vec![("chat_id", place.to_string())],
                field,
                name,
                bytes,
            };
            self.call(method, body, time_for(bytes.len() as u64))
                .map(|_| ())
        };
        let photo = crate::files::is_image(name)
            && !name.to_lowercase().ends_with(".gif")
            && bytes.len() <= PHOTO_MAX;
        if photo {
            match send("sendPhoto", "photo") {
                // Too wide or too tall for a photo.
                Err(Fail::Said(_)) => {}
                r => return r,
            }
        }
        send("sendDocument", "document")
    }

    fn pressed(&self, place: &str, press: &Press, text: &str) -> Result<(), Fail> {
        let _ = self.ask(
            "answerCallbackQuery",
            json!({ "callback_query_id": press.callback }),
        );
        self.ask(
            "editMessageText",
            json!({
                "chat_id": place,
                "message_id": press.message.parse::<i64>().unwrap_or(0),
                "text": crate::text::chunks(text, 4000, 1).first(),
                "link_preview_options": { "is_disabled": true },
                "reply_markup": Telegram::keyboard(&[]),
            }),
        )
        .map(|_| ())
    }

    fn fetch(&self, file: &str) -> Result<Vec<u8>, Fail> {
        let f = self.ask("getFile", json!({ "file_id": file }))?;
        let path = s(&f, "file_path");
        if path.is_empty() || path.contains("..") || path.contains(['?', '#', '\\']) {
            return Err(Fail::Said("it gave no file".into()));
        }
        let url = format!("{}/file/bot{}/{path}", self.base, self.token.expose());
        let r = (self.http)(&Request {
            url: &url,
            bearer: None,
            body: Body::None,
            timeout: time_for(FILE_MAX),
            max: FILE_MAX,
        })
        .map_err(Fail::Network)?;
        match r.status {
            200 => Ok(r.body),
            401 => Err(Fail::Token),
            429 => Err(Fail::Busy(r.retry_after.unwrap_or(5))),
            n @ 500..=599 => Err(Fail::Server(n)),
            _ => Err(Fail::Said("the file is gone".into())),
        }
    }

    fn typing(&self, place: &str) {
        let _ = self.ask(
            "sendChatAction",
            json!({ "chat_id": place, "action": "typing" }),
        );
    }
}

/// Too large to come at all.
pub(crate) fn too_large(e: &Fail) -> bool {
    *e == Fail::Network(NoAnswer::TooLarge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates_are_read_by_numeric_ids() {
        let m = read(&json!({ "update_id": 9, "message": {
            "message_id": 4, "date": 100, "text": "hi",
            "from": { "id": 4503599627370495i64, "is_bot": false, "first_name": "Ann", "username": "ann" },
            "chat": { "id": 4503599627370495i64, "type": "private" },
        }}))
        .unwrap();
        assert_eq!(
            (m.key.as_str(), m.at, m.place.private),
            ("u9", 100_000, true)
        );
        assert_eq!(
            (m.from.id.as_str(), m.from.at.as_str()),
            ("4503599627370495", "ann")
        );
        // A group's id is negative, and a channel's post has no sender.
        let g = json!({ "update_id": 1, "message": { "date": 1, "text": "x", "from": { "id": 1 },
            "chat": { "id": -100123, "type": "supergroup", "title": "Team" } } });
        let g = read(&g).unwrap();
        assert_eq!((g.place.id.as_str(), g.place.private), ("-100123", false));
        for no in [
            json!({ "update_id": 1, "message": { "text": "x", "chat": { "id": 1 } } }),
            json!({ "update_id": 1, "message": { "text": "x", "from": { "id": 1, "is_bot": true }, "chat": {} } }),
            json!({ "update_id": 1, "message": { "new_chat_title": "x", "from": { "id": 1 }, "chat": {} } }),
            json!({ "update_id": 1, "edited_message": { "text": "x" } }),
        ] {
            assert!(read(&no).is_none(), "{no}");
        }
    }

    #[test]
    fn files_and_captions_come_along() {
        let m = read(&json!({ "update_id": 1, "message": {
            "from": { "id": 7 }, "chat": { "id": 7, "type": "private" }, "caption": "see",
            "forward_origin": { "type": "user" },
            "photo": [{ "file_id": "small" }, { "file_id": "big", "file_size": 5 }],
            "document": { "file_id": "d", "file_name": "../a.pdf" },
        }}))
        .unwrap();
        assert!(m.forwarded && m.text == "see");
        let ids: Vec<&str> = m.files.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["big", "d"]);
        assert_eq!(m.files[0].size, Some(5));
    }

    #[test]
    fn what_telegram_says_goes_wrong_never_has_the_token() {
        let answer = |status: u16, body: Value| {
            let http: Http = std::sync::Arc::new(move |_: &Request| {
                Ok(crate::Response {
                    status,
                    body: body.to_string().into_bytes(),
                    retry_after: None,
                })
            });
            Telegram::new(Secret::parse("123:SECRET").unwrap(), API, http)
                .send_text("7", "hi", &[])
                .unwrap_err()
        };
        let e = |code: u16, d: &str| {
            answer(
                code,
                json!({ "ok": false, "error_code": code, "description": d }),
            )
        };
        assert_eq!(e(401, "Unauthorized"), Fail::Token);
        assert_eq!(e(409, "Conflict"), Fail::Taken);
        assert!(matches!(
            e(403, "Forbidden: bot was blocked by the user"),
            Fail::Undeliverable(_)
        ));
        assert!(matches!(
            e(400, "Bad Request: chat not found"),
            Fail::Undeliverable(_)
        ));
        let odd = e(400, "Bad Request: /bot123:SECRET/sendMessage");
        assert!(!format!("{odd:?}{}", odd.say("Telegram")).contains("SECRET"));
        let busy = answer(
            429,
            json!({ "ok": false, "error_code": 429, "description": "x", "parameters": { "retry_after": 7 } }),
        );
        assert_eq!(busy, Fail::Busy(7));
        assert_eq!(answer(502, Value::Null), Fail::Server(502));
    }
}
