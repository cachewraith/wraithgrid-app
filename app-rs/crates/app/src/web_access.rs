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

use serde::{Deserialize, Serialize};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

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
    pub connected: bool,
    pub error: Option<String>,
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
                        "Connecting to Wraithgrid timed out.".to_string()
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
                        return send(SocketEvent::Closed(Some("The relay went silent.".into())));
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

/// The chat crate's items in the relay's terms (the same JSON both sides read).
pub fn relay_items(items: &[wraithgrid_chat::ChatItem]) -> Vec<wraithgrid_relay::wire::ChatItem> {
    items
        .iter()
        .filter_map(|it| {
            serde_json::to_value(it)
                .ok()
                .and_then(|v| serde_json::from_value(v).ok())
        })
        .collect()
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
                G::Builtin => SlashGroup::Builtin,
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
    use super::{backoff, relay_items, Saved};
    use std::time::Duration;
    use wraithgrid_chat::ChatItem;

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
