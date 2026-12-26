//! Web access (#194; the Tauri app's `src/renderer/lib/relay/host.ts` + desktop-rs
//! `ipc/relay.rs`): a browser paired at the web app drives this computer's chats through the
//! server's relay, end-to-end encrypted (`wraithgrid-relay`). Here: the saved keys and pairings
//! (`relay.json`, the same file and shape as the Tauri app's, so pairings carry over), the
//! WebSocket on its own thread, and the chat items in the relay's terms. The host itself is
//! `shell/web.rs`.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use serde::{Deserialize, Serialize};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};
use wraithgrid_relay::messages::{ApprovalDecision, APPROVE_MAX_AGE_MS};
use wraithgrid_relay::wire::{web_approvable, ChatItem as WireChatItem, WebApprovals};

/// The relay's keys and pairings, owner-only.
pub const RELAY_FILE: &str = "relay.json";
const FRAME_MAX: usize = 256 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const PING_EVERY: Duration = Duration::from_secs(25);
const DEAD_AFTER: Duration = Duration::from_secs(70);

/// One pairing as `relay.json` keeps it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedPairing {
    pub secret_key: String,
    pub public_key: String,
    pub device_name: String,
    /// The six-digit code while a link waits to be claimed (or a request to be confirmed).
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub phone_key: Option<String>,
    #[serde(default)]
    pub phone_name: Option<String>,
    #[serde(default)]
    pub confirmed: bool,
    pub created_at: i64,
    /// The last counter value sent.
    #[serde(default)]
    pub out: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub v: u32,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub pairings: BTreeMap<String, SavedPairing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Tool approvals from paired browsers (`off`, `all`, `files`); unset: off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approvals: Option<String>,
}

fn yes() -> bool {
    true
}

impl Default for Saved {
    fn default() -> Self {
        Saved {
            v: 1,
            enabled: true,
            pairings: BTreeMap::new(),
            device_name: None,
            approvals: None,
        }
    }
}

fn relay_file() -> PathBuf {
    wraithgrid_core::paths::current_user_data_dir().join(RELAY_FILE)
}

impl Saved {
    pub fn load() -> Saved {
        std::fs::read_to_string(relay_file())
            .ok()
            .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
            .filter(|s| s.v == 1)
            .unwrap_or_default()
    }

    /// Written owner-only, through a temp file (the keys must never be half-written).
    pub fn save(&self) {
        let Ok(text) = serde_json::to_string(self) else {
            return;
        };
        let file = relay_file();
        let tmp = file.with_extension("json.tmp");
        let written = {
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            o.open(&tmp)
                .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
        };
        if written.is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }

    /// Tool approvals from paired browsers: off unless this computer turned them on.
    pub fn approvals(&self) -> WebApprovals {
        match self.approvals.as_deref() {
            Some("all") => WebApprovals::All,
            Some("files") => WebApprovals::Files,
            _ => WebApprovals::Off,
        }
    }

    pub fn set_approvals(&mut self, a: WebApprovals) {
        self.approvals = Some(
            match a {
                WebApprovals::Off => "off",
                WebApprovals::All => "all",
                WebApprovals::Files => "files",
            }
            .into(),
        );
    }

    /// Signed out: the pairings belonged to that session.
    pub fn forget_file() {
        let _ = std::fs::remove_file(relay_file());
    }
}

/// What Settings → Web access shows (`RelayView`), set by the window's host (`shell/web.rs`).
#[derive(Clone, Debug, Default)]
pub(crate) struct WebStatus {
    pub signed_in: bool,
    pub enabled: bool,
    /// Tool approvals from paired browsers (off by default).
    pub approvals: WebApprovals,
    pub connected: bool,
    pub error: Option<String>,
    /// Pair was pressed and the server's answer hasn't come yet ("Getting a code…").
    pub pairing: bool,
    /// The pairing link waiting to be claimed, and until when (ms).
    pub link: Option<(String, Option<i64>)>,
    /// The browser that just claimed the link.
    pub claimed: Option<String>,
    pub paired: Vec<WebPaired>,
}

#[derive(Clone, Debug)]
pub(crate) struct WebPaired {
    pub id: String,
    pub name: String,
    pub confirmed: bool,
    pub online: bool,
}

impl gpui_kit::Global for WebStatus {}

/// What Settings → Web access asks for.
#[derive(Clone, Debug)]
pub(crate) enum WebAction {
    Pair,
    CancelLink,
    Unpair(String),
    Enable(bool),
    Approvals(WebApprovals),
    Answer(bool),
}

/// What the socket thread says.
#[derive(Debug)]
pub enum SocketEvent {
    Open,
    Frame(String),
    Closed(Option<String>),
}

/// The open socket's sending side (`None` when the thread is gone).
pub struct Socket {
    pub tx: mpsc::Sender<String>,
}

fn set_timeout(ws: &WebSocket<MaybeTlsStream<TcpStream>>, t: Duration) {
    let s: Option<&TcpStream> = match ws.get_ref() {
        MaybeTlsStream::Plain(s) => Some(s),
        MaybeTlsStream::Rustls(s) => Some(s.get_ref()),
        _ => None,
    };
    if let Some(s) = s {
        let _ = s.set_read_timeout(Some(t));
    }
}

/// Opens the relay WebSocket at `url` on a thread of its own: frames in go to `events`, text
/// sent on the returned socket goes out; it pings every 25 s and gives up after 70 s of
/// silence (`relay.rs`).
pub fn connect(
    url: String,
    gen: u64,
    events: futures::channel::mpsc::UnboundedSender<(u64, SocketEvent)>,
) -> Socket {
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::Builder::new()
        .name("wg-relay".into())
        .spawn(move || {
            let send = |e: SocketEvent| {
                let _ = events.unbounded_send((gen, e));
            };
            let req =
                match tungstenite::client::IntoClientRequest::into_client_request(url.as_str()) {
                    Ok(r) => r,
                    Err(e) => return send(SocketEvent::Closed(Some(e.to_string()))),
                };
            let started = Instant::now();
            let mut ws = match tungstenite::connect(req) {
                Ok((ws, _)) => ws,
                Err(e) => {
                    let msg = if started.elapsed() >= CONNECT_TIMEOUT {
                        t!("Connecting to Wraithgrid timed out.").to_string()
                    } else {
                        e.to_string()
                    };
                    return send(SocketEvent::Closed(Some(msg)));
                }
            };
            send(SocketEvent::Open);
            // Short reads, so outgoing frames and pings are not held up by a quiet socket.
            set_timeout(&ws, Duration::from_millis(100));
            let mut heard = Instant::now();
            let mut pinged = Instant::now();
            loop {
                // Out first.
                loop {
                    match rx.try_recv() {
                        Ok(text) => {
                            if ws.send(Message::text(text)).is_err() {
                                return send(SocketEvent::Closed(None));
                            }
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            let _ = ws.close(None);
                            return send(SocketEvent::Closed(None));
                        }
                    }
                }
                match ws.read() {
                    Ok(Message::Text(t)) if t.len() <= FRAME_MAX => {
                        heard = Instant::now();
                        send(SocketEvent::Frame(t.to_string()));
                    }
                    Ok(Message::Close(_)) => return send(SocketEvent::Closed(None)),
                    Ok(_) => heard = Instant::now(),
                    Err(tungstenite::Error::Io(e))
                        if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                    Err(_) => return send(SocketEvent::Closed(None)),
                }
                if pinged.elapsed() >= PING_EVERY {
                    if heard.elapsed() >= DEAD_AFTER {
                        return send(SocketEvent::Closed(Some(
                            t!("The relay went silent.").into(),
                        )));
                    }
                    pinged = Instant::now();
                    if ws.send(Message::Ping(Vec::new().into())).is_err() {
                        return send(SocketEvent::Closed(None));
                    }
                }
            }
        })
        .expect("relay thread");
    Socket { tx }
}

/// The chat crate's items in the relay's terms (the same JSON both sides read). A waiting
/// approval is known by when it was asked: its tool step's start, which stays put until it is
/// answered (a restarted chat asking again under the same id starts a new step).
pub fn relay_items(items: &[wraithgrid_chat::ChatItem]) -> Vec<WireChatItem> {
    items
        .iter()
        .filter_map(|it| {
            let mut v = serde_json::to_value(it).ok()?;
            let at = v.get("at").cloned().filter(|a| a.is_i64());
            if let (Some(at), Some(a)) = (at, v.get_mut("approval").and_then(|a| a.as_object_mut()))
            {
                if a.get("decided").is_none_or(|d| d.is_null()) && !a.contains_key("at") {
                    a.insert("at".into(), at);
                }
            }
            serde_json::from_value(v).ok()
        })
        .collect()
}

/// `approve()`'s checks (`host.ts`) on a paired browser's answer to a tool approval, over the
/// chat's items in the relay's terms: refused while approvals from the web are off, when the
/// request (its id and when it was asked) isn't waiting any more, is one of the agent's
/// questions, is over an hour old, is a kind this computer keeps to itself, or asks Always
/// where it isn't offered. Ok: answer it.
pub fn web_approve_check(
    items: &[WireChatItem],
    busy: bool,
    approval: &str,
    at: i64,
    decision: ApprovalDecision,
    approvals: WebApprovals,
    now: i64,
) -> Result<(), String> {
    if approvals == WebApprovals::Off {
        return Err(t!("Tool approvals from the web are off on this computer.").into());
    }
    let gone = || t!("That request isn't waiting any more.").to_string();
    let it = items
        .iter()
        .find_map(|i| match i {
            WireChatItem::Tool(t)
                if t.approval
                    .as_ref()
                    .is_some_and(|a| a.req_id == approval && a.at == Some(at)) =>
            {
                Some(t)
            }
            _ => None,
        })
        .ok_or_else(gone)?;
    let a = it.approval.as_ref().ok_or_else(gone)?;
    if a.questions.as_ref().is_some_and(|q| !q.is_empty()) {
        return Err(t!("Answer that question with its card.").into());
    }
    if a.decided.is_some() || !busy {
        return Err(gone());
    }
    if now - at > APPROVE_MAX_AGE_MS {
        return Err(t!("That request is over an hour old: answer it on the computer.").into());
    }
    if !web_approvable(it, approvals) {
        return Err(t!(
            "This computer takes only file reads and edits from the web: answer it there."
        )
        .into());
    }
    if decision == ApprovalDecision::Always && !a.can_always {
        return Err(t!("Always allow isn't offered for this request.").into());
    }
    Ok(())
}

pub fn relay_background(
    tasks: &[wraithgrid_chat::ChatBackgroundTask],
) -> Vec<wraithgrid_relay::wire::BackgroundTask> {
    tasks
        .iter()
        .filter_map(|t| {
            serde_json::to_value(t)
                .ok()
                .and_then(|v| serde_json::from_value(v).ok())
        })
        .collect()
}

/// The chat's `/` commands (the composer's list) in the relay's terms.
pub fn relay_slash(thread: &wraithgrid_chat::ChatThread) -> Vec<wraithgrid_relay::wire::SlashItem> {
    use wraithgrid_chat::slash::{build_slash_items, SlashGroup as G};
    use wraithgrid_relay::wire::{SlashGroup, SlashSigil};
    build_slash_items(&thread.commands, &thread.terminal_only)
        .into_iter()
        .map(|c| wraithgrid_relay::wire::SlashItem {
            name: c.name,
            description: c.description,
            argument_hint: c.argument_hint,
            group: match c.group {
                G::App => SlashGroup::App,
                G::Skill => SlashGroup::Skill,
                // Saved items are this window's own and never in this list.
                G::Builtin | G::Saved | G::Plugin => SlashGroup::Builtin,
                G::File => SlashGroup::File,
            },
            sigil: match c.sigil {
                '$' => SlashSigil::Dollar,
                '@' => SlashSigil::At,
                _ => SlashSigil::Slash,
            },
        })
        .collect()
}

/// Retry wait after a dropped socket: 1 s doubling to a minute.
pub fn backoff(retry: u32) -> Duration {
    Duration::from_millis((1000u64 << retry.min(6)).min(60_000))
}

#[cfg(test)]
mod tests {
    use super::{backoff, relay_items, web_approve_check, Saved};
    use std::time::Duration;
    use wraithgrid_chat::{ChatItem, ToolApproval, ToolItem, ToolKind};
    use wraithgrid_relay::messages::ApprovalDecision as D;
    use wraithgrid_relay::wire::WebApprovals;

    /// A tool step started at `at` and waiting on approval `req`.
    fn waiting(kind: ToolKind, req: &str, at: i64) -> ChatItem {
        ChatItem::Tool(ToolItem {
            id: format!("t-{req}"),
            name: "Bash".into(),
            tool_kind: kind,
            subtitle: String::new(),
            preview: None,
            output: None,
            is_error: false,
            approval: Some(ToolApproval {
                req_id: req.into(),
                can_always: false,
                decided: None,
                questions: None,
                answers: None,
            }),
            result: None,
            at: Some(at),
            end_at: None,
        })
    }

    #[test]
    fn approvals_from_the_web_are_off_unless_saved_on() {
        let mut s = Saved::default();
        assert_eq!(s.approvals(), WebApprovals::Off);
        s.approvals = Some("bogus".into());
        assert_eq!(s.approvals(), WebApprovals::Off);
        s.set_approvals(WebApprovals::Files);
        assert_eq!(s.approvals.as_deref(), Some("files"));
        assert_eq!(s.approvals(), WebApprovals::Files);
        s.set_approvals(WebApprovals::All);
        assert_eq!(s.approvals(), WebApprovals::All);
        s.set_approvals(WebApprovals::Off);
        assert_eq!(s.approvals.as_deref(), Some("off"));
        // The Tauri app's key carries over.
        let t: Saved = serde_json::from_str(r#"{"v":1,"enabled":true,"approvals":"all"}"#).unwrap();
        assert_eq!(t.approvals(), WebApprovals::All);
        assert!(serde_json::to_string(&t)
            .unwrap()
            .contains(r#""approvals":"all""#));
    }

    #[test]
    fn a_waiting_approval_is_known_by_when_it_was_asked() {
        let items = relay_items(&[waiting(ToolKind::Shell, "r1", 500)]);
        let wraithgrid_relay::wire::ChatItem::Tool(t) = &items[0] else {
            panic!("not a tool")
        };
        assert_eq!(t.approval.as_ref().unwrap().at, Some(500));
    }

    #[test]
    fn web_approvals_pass_only_what_this_computer_allows() {
        let now = 10_000;
        let items = relay_items(&[
            waiting(ToolKind::Shell, "sh", 9_000),
            waiting(ToolKind::Edit, "ed", 9_000),
        ]);
        let check = |req: &str, at: i64, d: D, a: WebApprovals, busy: bool, now: i64| {
            web_approve_check(&items, busy, req, at, d, a, now)
        };
        // Off by default: nothing passes.
        assert!(check("sh", 9_000, D::Allow, WebApprovals::Off, true, now)
            .unwrap_err()
            .contains("off on this computer"));
        assert_eq!(
            check("sh", 9_000, D::Allow, WebApprovals::All, true, now),
            Ok(())
        );
        assert_eq!(
            check("ed", 9_000, D::Deny, WebApprovals::Files, true, now),
            Ok(())
        );
        // Files only: a command still asks here.
        assert!(check("sh", 9_000, D::Allow, WebApprovals::Files, true, now)
            .unwrap_err()
            .contains("only file reads and edits"));
        // Another ask under the same id, an idle chat, an unknown id.
        let gone = "That request isn't waiting any more.";
        let all = WebApprovals::All;
        assert_eq!(check("sh", 1, D::Allow, all, true, now).unwrap_err(), gone);
        assert_eq!(
            check("sh", 9_000, D::Allow, all, false, now).unwrap_err(),
            gone
        );
        assert_eq!(
            check("x", 9_000, D::Allow, all, true, now).unwrap_err(),
            gone
        );
        // Over an hour old.
        let late = 9_000 + 60 * 60 * 1000 + 1;
        assert!(check("sh", 9_000, D::Allow, all, true, late)
            .unwrap_err()
            .contains("over an hour old"));
        // Always where it isn't offered.
        assert!(check("sh", 9_000, D::Always, all, true, now)
            .unwrap_err()
            .contains("Always allow"));
    }

    #[test]
    fn retries_back_off_to_a_minute() {
        assert_eq!(backoff(0), Duration::from_secs(1));
        assert_eq!(backoff(3), Duration::from_secs(8));
        assert_eq!(backoff(20), Duration::from_secs(60));
    }

    #[test]
    fn chat_items_read_as_relay_items() {
        let items = vec![
            ChatItem::User {
                id: "u1".into(),
                text: "hi".into(),
                images: 0,
                thumbs: None,
                at: None,
            },
            ChatItem::Assistant {
                id: "a1".into(),
                text: "hello".into(),
                at: None,
            },
        ];
        assert_eq!(relay_items(&items).len(), 2);
    }

    #[test]
    fn saved_reads_the_tauri_shape() {
        let s: Saved = serde_json::from_str(
            r#"{"v":1,"enabled":true,"pairings":{"p1":{"secretKey":"s","publicKey":"k","deviceName":"Laptop","code":null,"phoneKey":"pk","phoneName":"Phone","confirmed":true,"createdAt":1,"out":4}}}"#,
        )
        .unwrap();
        assert_eq!(s.pairings["p1"].phone_name.as_deref(), Some("Phone"));
        assert!(s.pairings["p1"].confirmed);
    }
}
