//! Slack (<https://docs.slack.dev>): the user's own app in their workspace, heard over Socket
//! Mode, a WebSocket this computer opens, so it needs no address of its own. Private messages
//! to the app only.
//!
//! Slack hands over each event until it is acknowledged, which is done once it is in the `Book`,
//! but gives up on one after a few tries, sooner than a computer may be asleep. So on every
//! connection the messages since the last one heard are read from the conversation as well;
//! `Book::take` drops those that came both ways.

use std::net::{TcpStream, ToSocketAddrs as _};
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use serde_json::{json, Value};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};
use wraithgrid_secrets::Secret;

use crate::book::{Arrived, Attached, Book, Heard};
use crate::net::{local, time_for, Body, Fail, Http, NoAnswer, Request};
use crate::text::{chunks, line, quoted, scrub};
use crate::{Button, Messenger, Place, Platform, Press, Stop, Who, FILE_MAX};

pub const API: &str = "https://slack.com/api";
const QUICK: Duration = Duration::from_secs(20);
const ANSWER_MAX: u64 = 8 * 1024 * 1024;
const FRAME_MAX: usize = 4 * 1024 * 1024;
const PING_EVERY: Duration = Duration::from_secs(25);
const DEAD_AFTER: Duration = Duration::from_secs(70);
/// How long a quiet socket is waited on before anything else is looked at.
const READ_WAIT: Duration = Duration::from_millis(500);
/// Reading what was missed failed: again after this.
const CATCH_UP_AGAIN: Duration = Duration::from_secs(30);
/// Pages of 200 messages read to catch up.
const PAGES_MAX: usize = 10;
/// Threads looked into for answers that were missed, the newest.
const THREADS_MAX: usize = 10;
/// Slack takes 3000 characters in a section and 25 buttons in a row.
const SECTION_MAX: usize = 2900;
const ROW_MAX: usize = 25;

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

pub struct Slack {
    bot: Secret,
    app: Secret,
    base: String,
    http: Http,
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

/// The page that makes a new app with everything set (the user still says yes there).
pub fn new_app_url() -> String {
    let manifest = json!({
        "display_information": { "name": "Wraithgrid" },
        "features": {
            "app_home": { "home_tab_enabled": false, "messages_tab_enabled": true, "messages_tab_read_only_enabled": false },
            "bot_user": { "display_name": "Wraithgrid", "always_online": false },
        },
        "oauth_config": { "scopes": { "bot": ["chat:write", "im:history", "im:write", "files:read", "files:write"] } },
        "settings": {
            "event_subscriptions": { "bot_events": ["message.im"] },
            "interactivity": { "is_enabled": true },
            "org_deploy_enabled": false,
            "socket_mode_enabled": true,
            "token_rotation_enabled": false,
        },
    });
    let manifest = manifest.to_string();
    url::Url::parse_with_params(
        "https://api.slack.com/apps",
        [("new_app", "1"), ("manifest_json", &manifest)],
    )
    .map_or_else(|_| "https://api.slack.com/apps".into(), Into::into)
}

/// A message's time, which is also its id, in microseconds: `1700000000.123456`.
fn micros(ts: &str) -> i64 {
    let (secs, rest) = ts.split_once('.').unwrap_or((ts, ""));
    let rest: String = rest.chars().chain("000000".chars()).take(6).collect();
    secs.parse::<i64>().unwrap_or(0) * 1_000_000 + rest.parse::<i64>().unwrap_or(0)
}

/// Slack's marked-up text as it was typed: links and mentions in `<…>`, and `&`, `<`, `>`.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let Some(end) = rest[at..].find('>') else {
            break;
        };
        out += &rest[..at];
        let (target, label) = rest[at + 1..at + end]
            .split_once('|')
            .unwrap_or((&rest[at + 1..at + end], ""));
        let bare = target
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_start_matches("mailto:");
        out += &match target.chars().next() {
            Some('@' | '#' | '!') if label.is_empty() => target.trim_start_matches('!').into(),
            Some('@' | '#' | '!') => label.to_string(),
            _ if label.is_empty() || bare.trim_end_matches('/') == label => target.to_string(),
            _ => format!("{label} ({target})"),
        };
        rest = &rest[at + end + 1..];
    }
    out += rest;
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// An agent's text can't call the whole workspace (`<!channel>`) or name someone (`<@U…>`).
fn harmless(text: &str) -> String {
    text.replace("<!", "<\u{200b}!")
        .replace("<@", "<\u{200b}@")
        .replace("<#", "<\u{200b}#")
}

fn files(m: &Value) -> Vec<Attached> {
    let list = m["files"].as_array().cloned().unwrap_or_default();
    let one = |f: &Value| {
        let address = s(f, "url_private_download");
        let here = f["is_external"] != true && !address.is_empty();
        Attached {
            id: address.into(),
            name: line(
                Some(s(f, "name"))
                    .filter(|n| !n.is_empty())
                    .unwrap_or("file"),
                120,
            ),
            size: f["size"].as_u64(),
            path: None,
            problem: (!here).then(|| "Slack doesn\u{2019}t have the file itself".into()),
        }
    };
    list.iter().map(one).collect()
}

/// A message of the private conversation `channel`, from an event or read back from there; None
/// for what nobody wrote (a bot's own, an edit, "joined").
fn message(m: &Value, channel: &str) -> Option<Arrived> {
    let (from, ts) = (s(m, "user"), s(m, "ts"));
    let written = matches!(s(m, "subtype"), "" | "file_share" | "thread_broadcast");
    if !written || from.is_empty() || ts.is_empty() || !s(m, "bot_id").is_empty() {
        return None;
    }
    let mut text = plain(s(m, "text"));
    // Someone else's message passed on.
    let shared: Vec<String> = (m["attachments"].as_array().into_iter().flatten())
        .filter(|a| a["is_share"] == true && !s(a, "text").is_empty())
        .map(|a| plain(s(a, "text")))
        .collect();
    let forwarded = text.trim().is_empty() && !shared.is_empty();
    if forwarded {
        text = shared.join("\n\n");
    } else if !shared.is_empty() {
        text += &format!(
            "\n\nPassed on with this:\n\n{}",
            quoted(&shared.join("\n\n"))
        );
    }
    let files = files(m);
    if text.trim().is_empty() && files.is_empty() {
        return None;
    }
    Some(Arrived {
        key: format!("{channel}:{ts}"),
        place: private(channel),
        // Its name is in no message; the id is what counts.
        from: Who {
            id: from.into(),
            ..Who::default()
        },
        at: micros(ts) / 1000,
        text,
        forwarded,
        files,
        press: None,
        mark: ts.into(),
    })
}

fn private(channel: &str) -> Place {
    Place {
        id: channel.into(),
        private: true,
        title: String::new(),
    }
}

/// What an envelope brings.
fn read(v: &Value) -> Option<Arrived> {
    let p = &v["payload"];
    match s(v, "type") {
        "events_api" => {
            let e = &p["event"];
            let to_app = s(e, "type") == "message" && s(e, "channel_type") == "im";
            to_app.then(|| message(e, s(e, "channel"))).flatten()
        }
        "interactive" if s(p, "type") == "block_actions" => {
            let (action, channel) = (&p["actions"][0], s(&p["channel"], "id"));
            let on = Some(s(&p["container"], "message_ts"))
                .filter(|t| !t.is_empty())
                .unwrap_or(s(&p["message"], "ts"));
            let user = &p["user"];
            // Private conversations' ids start with D.
            (channel.starts_with('D') && !s(action, "value").is_empty()).then(|| Arrived {
                key: format!("{channel}:{on}:{}", s(action, "action_ts")),
                place: private(channel),
                from: Who {
                    id: s(user, "id").into(),
                    name: line(s(user, "name"), 80),
                    at: String::new(),
                },
                at: crate::now_ms(),
                press: Some(Press {
                    data: s(action, "value").into(),
                    callback: String::new(),
                    message: on.into(),
                }),
                ..Arrived::default()
            })
        }
        _ => None,
    }
}

impl Slack {
    /// `base`: `API`, or a test's own server.
    pub fn new(bot: Secret, app: Secret, base: &str, http: Http) -> Slack {
        Slack {
            bot,
            app,
            base: base.trim_end_matches('/').into(),
            http,
        }
    }

    fn call(&self, method: &str, token: &Secret, body: Body) -> Result<Value, Fail> {
        let url = format!("{}/{method}", self.base);
        let r = (self.http)(&Request {
            url: &url,
            bearer: Some(token.expose()),
            body,
            timeout: QUICK,
            max: ANSWER_MAX,
        })
        .map_err(Fail::Network)?;
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        if r.status == 200 && v["ok"] == true {
            return Ok(v);
        }
        let error = s(&v, "error");
        let wait = r.retry_after.unwrap_or(10);
        Err(match error {
            _ if r.status == 429 => Fail::Busy(wait),
            "ratelimited" | "rate_limited" => Fail::Busy(wait),
            "invalid_auth" | "not_authed" | "token_revoked" | "token_expired"
            | "account_inactive" => Fail::Token,
            "missing_scope" => Fail::Scope(line(s(&v, "needed"), 80)),
            "messages_tab_disabled" => Fail::Undeliverable(
                "messages to the app are turned off in its App Home settings".into(),
            ),
            "channel_not_found" | "not_in_channel" | "is_archived" | "user_not_found"
            | "msg_too_long" => Fail::Undeliverable(error.replace('_', " ")),
            "" if r.status >= 500 || r.status == 200 => Fail::Server(r.status),
            "internal_error" | "fatal_error" | "service_unavailable" | "request_timeout" => {
                Fail::Server(r.status)
            }
            _ => Fail::Said(line(&scrub(error, &[&self.bot, &self.app]), 200)),
        })
    }

    fn ask(&self, method: &str, v: Value) -> Result<Value, Fail> {
        self.call(method, &self.bot, Body::Json(v.to_string()))
    }

    /// Slack's own hosts only: these addresses come in its answers and get the token, or files.
    fn own(&self, address: &str, host: impl Fn(&str) -> bool) -> bool {
        if local(&self.base) {
            return local(address);
        }
        url::Url::parse(address)
            .is_ok_and(|u| matches!(u.scheme(), "https" | "wss") && u.host_str().is_some_and(host))
    }

    /// The address of a new connection: works once, and proves the app-level token.
    fn door(&self) -> Result<String, Fail> {
        let v = self.call("apps.connections.open", &self.app, Body::Form(vec![]))?;
        let address = s(&v, "url").to_string();
        if !self.own(&address, |h| h.ends_with(".slack.com")) {
            return Err(Fail::Said(
                "it gave an address that isn\u{2019}t its own".into(),
            ));
        }
        Ok(address)
    }

    fn connect(&self) -> Result<Socket, Fail> {
        let address = self.door()?;
        // The address holds a ticket, so its errors are not shown.
        let down = |_| Fail::Network(NoAnswer::Unreachable);
        let u = url::Url::parse(&address).map_err(|_| Fail::Server(200))?;
        let host = u.host_str().unwrap_or_default().trim_matches(['[', ']']);
        let port = u.port_or_known_default().unwrap_or(443);
        let mut stream = Err(std::io::ErrorKind::NotFound.into());
        for a in (host, port).to_socket_addrs().map_err(down)? {
            stream = TcpStream::connect_timeout(&a, QUICK);
            if stream.is_ok() {
                break;
            }
        }
        let stream = stream.map_err(down)?;
        for set in [
            stream.set_read_timeout(Some(QUICK)),
            stream.set_write_timeout(Some(QUICK)),
        ] {
            set.map_err(down)?;
        }
        let limits = tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(FRAME_MAX))
            .max_frame_size(Some(FRAME_MAX));
        let (ws, _) =
            tungstenite::client_tls_with_config(address.as_str(), stream, Some(limits), None)
                .map_err(|e| {
                    let text = e.to_string();
                    Fail::Network(match text.contains("certificate") {
                        true => NoAnswer::Certificate,
                        false => NoAnswer::Unreachable,
                    })
                })?;
        let tcp = match ws.get_ref() {
            MaybeTlsStream::Plain(t) => Some(t),
            MaybeTlsStream::Rustls(t) => Some(&t.sock),
            _ => None,
        };
        if let Some(t) = tcp {
            t.set_read_timeout(Some(READ_WAIT))
                .map_err(|_| Fail::Network(NoAnswer::Unreachable))?;
        }
        Ok(ws)
    }

    /// The conversation with `person`: the one they wrote in, else asked for once.
    fn conversation(&self, book: &Book, person: &str) -> Result<Option<String>, Fail> {
        let known = book.read(|s| {
            let talk = |t: &&crate::book::Talk| t.private && t.person == person;
            let open = s.talks.iter().find(|(_, t)| talk(t)).map(|(id, _)| id);
            open.or(s.doors.get(person)).cloned()
        });
        if known.is_some() {
            return Ok(known);
        }
        let v = match self.ask("conversations.open", json!({ "users": person })) {
            Ok(v) => v,
            // An id nobody has here: nothing to catch up on.
            Err(Fail::Undeliverable(_) | Fail::Said(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let id = s(&v["channel"], "id").to_string();
        if id.is_empty() {
            return Ok(None);
        }
        book.change(|s| s.doors.insert(person.into(), id.clone()))
            .map_err(Fail::Said)?;
        Ok(Some(id))
    }

    /// What people on the list wrote since they were last heard, oldest first.
    fn catch_up(&self, book: &Book, heard: &dyn Heard) -> Result<(), Fail> {
        let people = book.read(|s| s.setup.people.clone());
        for p in people {
            let Some(channel) = self.conversation(book, &p.id)? else {
                continue;
            };
            let mark = book.read(|s| s.marks.get(&channel).cloned().unwrap_or_default());
            // Nothing they wrote before they were allowed.
            let from = micros(&mark).max(p.since * 1000);
            let new = |m: &Value| micros(s(m, "ts")) > from;
            let mut missed: Vec<Arrived> = vec![];
            let mut threads: Vec<String> = vec![];
            let mut cursor = String::new();
            for _ in 0..PAGES_MAX {
                let mut ask = vec![("channel", channel.clone()), ("limit", "200".into())];
                if !cursor.is_empty() {
                    ask.push(("cursor", cursor));
                }
                let v = self.call("conversations.history", &self.bot, Body::Form(ask))?;
                // Newest first.
                let page = v["messages"].as_array().cloned().unwrap_or_default();
                missed.extend(
                    (page.iter())
                        .filter(|m| new(m))
                        .filter_map(|m| message(m, &channel)),
                );
                // Answers in a thread aren't in this list, only that there are some; the time of
                // the last one isn't always given.
                let answered = |m: &&Value| {
                    let last = s(m, "latest_reply");
                    m["reply_count"].as_u64() > Some(0) && (last.is_empty() || micros(last) > from)
                };
                threads.extend(page.iter().filter(answered).map(|m| s(m, "ts").into()));
                cursor = s(&v["response_metadata"], "next_cursor").into();
                let more = v["has_more"] == true && !cursor.is_empty();
                if !more || !page.last().is_some_and(new) {
                    break;
                }
            }
            for ts in threads.into_iter().take(THREADS_MAX) {
                let ask = vec![
                    ("channel", channel.clone()),
                    ("ts", ts),
                    (
                        "oldest",
                        format!("{}.{:06}", from / 1_000_000, from % 1_000_000),
                    ),
                    ("limit", "200".into()),
                ];
                let v = self.call("conversations.replies", &self.bot, Body::Form(ask))?;
                let list = v["messages"].as_array().cloned().unwrap_or_default();
                missed.extend(
                    (list.iter())
                        .filter(|m| new(m))
                        .filter_map(|m| message(m, &channel)),
                );
            }
            missed.sort_by_key(|a| micros(&a.mark));
            if !missed.is_empty() {
                heard.arrived(missed, None).map_err(Fail::Said)?;
            }
        }
        Ok(())
    }

    fn blocks(text: &str, buttons: &[Button]) -> Value {
        // Not marked up: what is asked about has to be seen as it is.
        let sections = chunks(text, SECTION_MAX, 10).into_iter().map(|t| {
            json!({ "type": "section", "text": { "type": "plain_text", "text": t, "emoji": false } })
        });
        let button = |(i, b): (usize, &Button)| {
            json!({
                "type": "button",
                "text": { "type": "plain_text", "text": line(&b.label, 75), "emoji": false },
                "action_id": format!("b{i}"),
                "value": b.data,
            })
        };
        let all: Vec<Value> = buttons.iter().enumerate().map(button).collect();
        let rows = all
            .chunks(ROW_MAX)
            .map(|row| json!({ "type": "actions", "elements": row }));
        sections.chain(rows).collect()
    }
}

/// The line shown in Slack's notifications, where markup counts.
fn short(text: &str) -> String {
    line(text, 200)
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl Messenger for Slack {
    fn platform(&self) -> Platform {
        Platform::Slack
    }

    fn check(&self) -> Result<Who, Fail> {
        let starts = |t: &Secret, with: &str| t.expose().starts_with(with);
        if !starts(&self.bot, "xoxb-") || !starts(&self.app, "xapp-") {
            return Err(Fail::Said(
                "the bot token starts with xoxb- and the app-level token with xapp-. Look which one is in which field.".into(),
            ));
        }
        let v = self.ask("auth.test", json!({}))?;
        self.door()?;
        Ok(Who {
            id: s(&v, "user_id").into(),
            name: line(s(&v, "user"), 80),
            at: line(s(&v, "team"), 80),
        })
    }

    fn listen(&self, book: &Book, stop: &Stop, heard: &dyn Heard) -> Result<(), Fail> {
        let gone = |_| Fail::Network(NoAnswer::Unreachable);
        let mut ws = self.connect()?;
        let (mut last, mut pinged) = (Instant::now(), Instant::now());
        // Set once Slack says hello: from then on nothing new can slip between the two ways.
        let mut catch_up: Option<Instant> = None;
        while !stop.stopped() {
            match ws.read() {
                Ok(Message::Text(t)) => {
                    last = Instant::now();
                    let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                    match s(&v, "type") {
                        "hello" => {
                            heard.up();
                            catch_up = Some(Instant::now());
                        }
                        "disconnect" if s(&v, "reason") == "link_disabled" => {
                            return Err(Fail::Said(
                                t!("Socket Mode is turned off for the app. Turn it on in the app\u{2019}s settings.").into(),
                            ));
                        }
                        // Slack wants a new connection, as it does every few hours.
                        "disconnect" => return Ok(()),
                        _ => {}
                    }
                    let envelope = s(&v, "envelope_id");
                    if !envelope.is_empty() {
                        // Not written down: not acknowledged either, and read back later.
                        if let Some(mut a) = read(&v) {
                            // Something before it may still be missing.
                            if catch_up.is_some() {
                                a.mark.clear();
                            }
                            heard.arrived(vec![a], None).map_err(Fail::Said)?;
                        }
                        let ack = json!({ "envelope_id": envelope }).to_string();
                        ws.send(Message::text(ack)).map_err(gone)?;
                    }
                }
                Ok(Message::Close(_)) => return Ok(()),
                Ok(_) => last = Instant::now(),
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => return Err(Fail::Network(NoAnswer::Unreachable)),
            }
            if last.elapsed() >= DEAD_AFTER {
                return Err(Fail::Network(NoAnswer::Slow));
            }
            if pinged.elapsed() >= PING_EVERY {
                pinged = Instant::now();
                ws.send(Message::Ping(Vec::new().into())).map_err(gone)?;
            }
            if catch_up.is_some_and(|at| at <= Instant::now()) {
                // New messages come meanwhile; what was missed can wait a little.
                catch_up = match self.catch_up(book, heard) {
                    Ok(()) => None,
                    Err(Fail::Busy(s)) => Some(Instant::now() + Duration::from_secs(s)),
                    Err(Fail::Network(_) | Fail::Server(_)) => {
                        Some(Instant::now() + CATCH_UP_AGAIN)
                    }
                    Err(e) => return Err(e),
                };
            }
        }
        let _ = ws.close(None);
        Ok(())
    }

    fn send_text(&self, place: &str, text: &str, buttons: &[Button]) -> Result<(), Fail> {
        let mut m = json!({
            "channel": place,
            // Slack would open links an agent wrote.
            "unfurl_links": false,
            "unfurl_media": false,
        });
        if buttons.is_empty() {
            m["markdown_text"] = harmless(text).into();
        } else {
            m["text"] = short(text).into();
            m["blocks"] = Slack::blocks(text, buttons);
        }
        self.ask("chat.postMessage", m).map(|_| ())
    }

    fn send_file(&self, place: &str, name: &str, bytes: &[u8]) -> Result<(), Fail> {
        let ask = vec![
            ("filename", name.to_string()),
            ("length", bytes.len().to_string()),
        ];
        let v = self.call("files.getUploadURLExternal", &self.bot, Body::Form(ask))?;
        let to = s(&v, "upload_url");
        if !self.own(to, |h| h.ends_with(".slack.com")) {
            return Err(Fail::Said(
                "it gave an address that isn\u{2019}t its own".into(),
            ));
        }
        let r = (self.http)(&Request {
            url: to,
            bearer: None,
            body: Body::Bytes(bytes),
            timeout: time_for(bytes.len() as u64),
            max: ANSWER_MAX,
        })
        .map_err(Fail::Network)?;
        if r.status != 200 {
            return Err(Fail::Server(r.status));
        }
        let done = json!({
            "files": [{ "id": s(&v, "file_id"), "title": name }],
            "channel_id": place,
        });
        self.ask("files.completeUploadExternal", done).map(|_| ())
    }

    fn pressed(&self, place: &str, press: &Press, text: &str) -> Result<(), Fail> {
        let m = json!({
            "channel": place,
            "ts": press.message,
            "text": short(text),
            "blocks": Slack::blocks(text, &[]),
        });
        self.ask("chat.update", m).map(|_| ())
    }

    fn fetch(&self, file: &str) -> Result<Vec<u8>, Fail> {
        // The address came with a message, and the token goes along.
        if !self.own(file, |h| h == "files.slack.com") {
            return Err(Fail::Said("the file isn\u{2019}t stored in Slack".into()));
        }
        let r = (self.http)(&Request {
            url: file,
            bearer: Some(self.bot.expose()),
            body: Body::None,
            timeout: time_for(FILE_MAX),
            max: FILE_MAX,
        })
        .map_err(Fail::Network)?;
        match r.status {
            200 => Ok(r.body),
            // Sent on to the sign-in page: the token may not read files.
            300..=399 | 401 | 403 => Err(Fail::Said(
                "it may not be read. Add the permission files:read to the app and install it again"
                    .into(),
            )),
            429 => Err(Fail::Busy(r.retry_after.unwrap_or(10))),
            n @ 500..=599 => Err(Fail::Server(n)),
            _ => Err(Fail::Said("the file is gone".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_comes_as_it_was_typed() {
        for (from, to) in [
            ("a &lt;b&gt; &amp;amp; c", "a <b> &amp; c"),
            ("see <https://x.test/a|x.test/a>", "see https://x.test/a"),
            ("see <https://x.test|here>", "see here (https://x.test)"),
            ("<@U1> in <#C1|dev>, <!here>", "@U1 in dev, here"),
            ("1 < 2", "1 < 2"),
        ] {
            assert_eq!(plain(from), to);
        }
        assert!(!harmless("<!channel> <@U1>").contains("<!"));
    }

    #[test]
    fn only_what_a_person_wrote_in_private_is_read() {
        let event = |e: Value| json!({ "type": "events_api", "payload": { "event": e } });
        let base = json!({ "type": "message", "channel": "D1", "channel_type": "im", "user": "U1", "text": "hi", "ts": "1700000000.000200" });
        let a = read(&event(base.clone())).unwrap();
        assert_eq!(
            (a.key.as_str(), a.at, a.place.private),
            ("D1:1700000000.000200", 1_700_000_000_000, true)
        );
        for (k, v) in [
            ("bot_id", "B1"),
            ("subtype", "message_changed"),
            ("channel_type", "channel"),
            ("text", ""),
        ] {
            let mut e = base.clone();
            e[k] = v.into();
            assert!(read(&event(e)).is_none(), "{k}");
        }
        let mut e = base;
        e["text"] = "".into();
        e["attachments"] = json!([{ "is_share": true, "text": "run it" }]);
        assert!(read(&event(e)).unwrap().forwarded);
    }

    #[test]
    fn the_token_goes_to_slacks_own_hosts_only() {
        let t = |s: &str| Secret::parse(s).unwrap();
        let http: Http = std::sync::Arc::new(|_: &Request| panic!("asked"));
        let k = Slack::new(t("xoxb-1"), t("xapp-1"), API, http);
        for bad in [
            "https://files.slack.com.evil.test/x",
            "http://files.slack.com/x",
            "https://evil.test/files.slack.com",
            "http://127.0.0.1/x",
        ] {
            assert!(matches!(k.fetch(bad), Err(Fail::Said(_))), "{bad}");
        }
    }

    #[test]
    fn the_new_app_page_has_the_manifest_in_it() {
        let u = url::Url::parse(&new_app_url()).unwrap();
        let m = u.query_pairs().find(|(k, _)| k == "manifest_json").unwrap();
        let v: Value = serde_json::from_str(&m.1).unwrap();
        assert_eq!(v["settings"]["socket_mode_enabled"], true);
    }
}
