//! Web access, the host (#194; `src/renderer/lib/relay/host.ts`): while signed in and on, the
//! relay socket stays open; paired browsers get this computer's projects and chats, open chats
//! follow live, and what they send (messages, images, stop, answers, model/effort/mode) goes to
//! the chats here. Pairing: a link (Settings → Web access) or one-click from the web app (a
//! code shown on both screens). Everything a browser says is end-to-end encrypted
//! (`wraithgrid-relay`); the server only routes it.

use crate::tokens::cpx;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use futures::StreamExt as _;
use gpui_kit::*;
use wraithgrid_core::paths::{contract_home, home_dir};
use wraithgrid_core::types::PaneView;
use wraithgrid_relay::crypto::{self, Channel, Role};
use wraithgrid_relay::messages::{
    self, Ack, ChatUpdate, Counter, PairingLink, PaneRef, ToDesktop, ToWeb, WireChat, WireProject,
};
use wraithgrid_relay::server::{ClientFrame, CreatePairingResponse, PairingList, ServerFrame};
use wraithgrid_relay::wire::{self, Sent, Thread, WebApprovals};

use super::Shell;
use crate::web_access::{
    backoff, connect, relay_background, relay_items, relay_slash, web_approve_check, Saved,
    SavedPairing, Socket, SocketEvent, WebAction, WebPaired, WebStatus,
};

/// How often open chats are looked at for changes, and the state re-sent when it changed.
const TICK: Duration = Duration::from_millis(250);
const STATE_EVERY: Duration = Duration::from_secs(1);
const SAVE_AFTER: Duration = Duration::from_secs(2);
/// A one-click request waits this long for Allow.
const REQUEST_FOR: Duration = Duration::from_secs(120);
const UPLOAD_AGE: Duration = Duration::from_secs(180);
const UPLOADS_MAX: usize = 8;
/// `CHAT_IMAGE_MAX`: base64 characters of one image.
const IMAGE_CHARS_MAX: usize = 7_000_000;

/// A browser asking to pair from the web app.
#[derive(Clone, Debug)]
pub(crate) struct WebRequest {
    pub pairing: String,
    pub name: String,
    pub code: String,
    at: Instant,
}

#[derive(Default)]
struct OpenChat {
    sent: Sent,
    last_busy: Option<bool>,
    commands: String,
    settings: String,
    background: String,
}

struct Upload {
    media_type: String,
    parts: Vec<Option<String>>,
    at: Instant,
}

#[derive(Default)]
pub(crate) struct Web {
    saved: Saved,
    loaded: bool,
    socket: Option<Socket>,
    gen: u64,
    connecting: bool,
    retry: u32,
    next_try: Option<Instant>,
    error: Option<String>,
    online: HashSet<String>,
    synced: HashSet<String>,
    last_state: HashMap<String, String>,
    open: HashMap<(String, String), OpenChat>,
    channels: HashMap<String, Channel>,
    incoming: HashMap<String, Counter>,
    uploads: HashMap<String, HashMap<String, Upload>>,
    seq: i64,
    /// The pairing link waiting: its id, url, and until when (ms).
    link: Option<(String, String, Option<i64>)>,
    claimed: Option<String>,
    /// Pair was pressed and the server hasn't answered yet.
    pairing: bool,
    request: Option<WebRequest>,
    state_at: Option<Instant>,
    save_at: Option<Instant>,
    events: Option<futures::channel::mpsc::UnboundedSender<(u64, SocketEvent)>>,
}

fn token_err(e: wraithgrid_cloud::ApiError) -> String {
    e.message
}

impl Shell {
    /// Starts web access: the socket's events and the tick (open chats, state, saving).
    pub(super) fn start_web(&mut self, cx: &mut Context<Self>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<(u64, SocketEvent)>();
        self.web.write().events = Some(tx);
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            while let Some((gen, e)) = rx.next().await {
                if this
                    .update_in(cx, |this, window, cx| {
                        this.web_socket_event(gen, e, window, cx)
                    })
                    .is_err()
                {
                    // No window (the tray): off until there is one again; the tick connects.
                    let _ = this.update(cx, |this, _| this.web_rest());
                }
            }
        })
        .detach();
        let this = self.lead();
        cx.spawn(async move |_, cx| loop {
            cx.background_executor().timer(TICK).await;
            let _ = this.update_in(cx, |this, window, cx| this.web_tick(window, cx));
        })
        .detach();
        // Idle browsers unpaired after Settings' days: a minute in, then daily.
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(60))
                .await;
            loop {
                if this
                    .update(cx, |this, cx| this.web_idle_unpair(cx))
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_secs(24 * 60 * 60))
                    .await;
            }
        })
        .detach();
    }

    /// Drops the connection; what still comes from it is ignored.
    fn web_rest(&mut self) {
        self.web_drop_socket();
        self.web.write().gen += 1;
    }

    fn web_save_soon(&mut self) {
        if self.web.read().save_at.is_none() {
            self.web.write().save_at = Some(Instant::now() + SAVE_AFTER);
        }
    }

    /// Settings → Web access and the request dialog read this.
    fn web_status(&mut self, cx: &mut Context<Self>) {
        let w = self.web.read();
        let asking = w.request.as_ref().map(|r| r.pairing.as_str());
        let status = WebStatus {
            signed_in: self.cloud.signed_in(),
            enabled: w.saved.enabled,
            approvals: w.saved.approvals(),
            connected: w.socket.is_some() && !w.connecting,
            error: w.error.clone(),
            pairing: w.pairing,
            link: w.link.as_ref().map(|(_, url, until)| (url.clone(), *until)),
            claimed: w.claimed.clone(),
            paired: w
                .saved
                .pairings
                .iter()
                .filter(|(id, p)| {
                    // A one-click request is the dialog until allowed.
                    p.phone_key.is_some()
                        && (p.confirmed || p.code.is_some())
                        && Some(id.as_str()) != asking
                })
                .map(|(id, p)| WebPaired {
                    id: id.clone(),
                    name: p.phone_name.clone().unwrap_or_else(|| t!("Browser").into()),
                    confirmed: p.confirmed,
                    online: w.online.contains(id),
                })
                .collect(),
        };
        drop(w);
        cx.set_global(status);
        if let Some(s) = &self.settings_view {
            s.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    /// Every tick: connect when wanted, push state and chat changes, save.
    fn web_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let signed_in = self.cloud.signed_in();
        if !self.web.read().loaded && signed_in {
            self.web.write().saved = Saved::load();
            self.web.write().loaded = true;
            self.web_status(cx);
        }
        if self.web.read().loaded && !signed_in {
            // Signed out: the pairings belonged to that session.
            self.web_drop_socket();
            Saved::forget_file();
            let events = self.web.write().events.take();
            self.web.set(Web {
                events,
                ..Web::default()
            });
            self.web_status(cx);
            return;
        }
        let wanted = signed_in
            && self.web.read().loaded
            && self.web.read().saved.enabled
            && self.blocked.is_none();
        if wanted
            && self.web.read().socket.is_none()
            && !self.web.read().connecting
            && self.web.read().next_try.is_none_or(|t| Instant::now() >= t)
        {
            self.web_connect(cx);
        }
        if !wanted && self.web.read().socket.is_some() {
            self.web_drop_socket();
            self.web_status(cx);
        }
        let late =
            (self.web.read().request.as_ref()).is_some_and(|r| r.at.elapsed() >= REQUEST_FOR);
        if late {
            self.web_answer_request(false, cx);
        }
        if self.web.read().socket.is_some() && !self.web.read().synced.is_empty() {
            if self
                .web
                .read()
                .state_at
                .is_none_or(|t| t.elapsed() >= STATE_EVERY)
            {
                self.web.write().state_at = Some(Instant::now());
                self.web_push_state(cx);
            }
            self.web_push_chats(window, cx);
        }
        // The link's countdown in Settings.
        if self.web.read().link.is_some() {
            if let Some(s) = &self.settings_view {
                s.update(cx, |_, cx| cx.notify());
            }
        }
        if self.web.read().save_at.is_some_and(|t| Instant::now() >= t) {
            self.web.write().save_at = None;
            self.web.write().saved.save();
        }
    }

    fn web_drop_socket(&mut self) {
        self.web.write().socket = None;
        self.web.write().connecting = false;
        self.web.write().online.clear();
        self.web.write().synced.clear();
        self.web.write().open.clear();
        self.web.write().last_state.clear();
    }

    /// A ticket for the relay socket, then the socket.
    fn web_connect(&mut self, cx: &mut Context<Self>) {
        let Some(tx) = self.web.read().events.clone() else {
            return;
        };
        self.web.write().connecting = true;
        self.web.write().gen += 1;
        let gen = self.web.read().gen;
        let cloud = self.cloud.clone();
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let url = cx
                .background_spawn(async move {
                    let token = cloud.token().ok_or(t!("Not signed in."))?;
                    let v = cloud.client.relay_ticket(&token).map_err(|e| e.message)?;
                    let ticket = v
                        .get("ticket")
                        .and_then(|t| t.as_str())
                        .ok_or(t!("The server sent no relay ticket."))?;
                    Ok::<_, String>(cloud.client.relay_socket_url(ticket))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.web.read().gen != gen {
                    return;
                }
                match url {
                    Ok(url) => this.web.write().socket = Some(connect(url, gen, tx)),
                    Err(e) => {
                        this.web.write().connecting = false;
                        this.web.write().error = Some(e);
                        let retry = this.web.read().retry;
                        this.web.write().next_try = Some(Instant::now() + backoff(retry));
                        this.web.write().retry += 1;
                        this.web_status(cx);
                    }
                }
            });
        })
        .detach();
    }

    fn web_socket_event(
        &mut self,
        gen: u64,
        e: SocketEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if gen != self.web.read().gen {
            return;
        }
        match e {
            SocketEvent::Open => {
                self.web.write().connecting = false;
                self.web_send_raw(ClientFrame::hello().to_json());
            }
            SocketEvent::Closed(error) => {
                self.web_drop_socket();
                if error.is_some() {
                    self.web.write().error = error;
                }
                let retry = self.web.read().retry;
                self.web.write().next_try = Some(Instant::now() + backoff(retry));
                self.web.write().retry += 1;
            }
            SocketEvent::Frame(text) => {
                if let Some(f) = ServerFrame::parse(&text) {
                    self.web_frame(f, window, cx);
                }
            }
        }
        self.web_status(cx);
    }

    fn web_send_raw(&mut self, text: String) {
        if let Some(s) = &self.web.read().socket {
            let _ = s.tx.send(text);
        }
    }

    fn web_frame(&mut self, f: ServerFrame, window: &mut Window, cx: &mut Context<Self>) {
        match f {
            ServerFrame::Welcome(_) => {
                self.web.write().retry = 0;
                self.web.write().error = None;
                self.web_sync_pairings(cx);
            }
            ServerFrame::Presence(p) => {
                let unclaimed = (self.web.read().saved.pairings.get(&p.pairing))
                    .is_some_and(|k| k.phone_key.is_none());
                if p.online && unclaimed {
                    self.web_sync_pairings(cx);
                }
                if p.online || self.web.read().online.contains(&p.pairing) {
                    let known = (self.web.write().saved.pairings.get_mut(&p.pairing))
                        .map(|k| k.seen_at = Some(messages::now_ms()));
                    if known.is_some() {
                        self.web_save_soon();
                    }
                }
                if p.online {
                    self.web.write().online.insert(p.pairing);
                } else {
                    self.web.write().online.remove(&p.pairing);
                    self.web.write().synced.remove(&p.pairing);
                    self.web.write().open.retain(|(pr, _), _| pr != &p.pairing);
                    self.web.write().uploads.remove(&p.pairing);
                }
            }
            ServerFrame::PairingRequest(r) => self.web_pairing_request(r, cx),
            ServerFrame::PairingClaimed(c) => {
                let web = &mut *self.web.write();
                if let Some(p) = web.saved.pairings.get_mut(&c.pairing) {
                    p.phone_key = Some(c.phone_key);
                    p.phone_name = Some(c.phone_name);
                    web.online.insert(c.pairing.clone());
                    web.channels.remove(&c.pairing);
                    if (web.link.as_ref()).is_some_and(|(id, ..)| *id == c.pairing) {
                        web.link = None;
                        web.claimed = p.phone_name.clone();
                    }
                    web.saved.save();
                }
            }
            ServerFrame::PairingRevoked(r) => self.web_forget(&r.pairing),
            ServerFrame::Data(d) => self.web_data(&d.pairing, &d.payload, window, cx),
            // The browser went away between its presence and our frame.
            ServerFrame::Error(e)
                if e.code == wraithgrid_relay::server::RelayErrorCode::PeerOffline =>
            {
                if let Some(wraithgrid_relay::server::ErrorRef::Ref(r)) = e.reference {
                    self.web.write().online.remove(&r);
                }
            }
            _ => {}
        }
    }

    fn web_forget(&mut self, pairing: &str) {
        let gone = self.web.write().saved.pairings.remove(pairing);
        if let Some(p) = gone {
            if p.phone_name.is_some() && p.phone_name == self.web.read().claimed {
                self.web.write().claimed = None;
            }
        }
        self.web.write().channels.remove(pairing);
        self.web.write().incoming.remove(pairing);
        self.web.write().online.remove(pairing);
        self.web.write().synced.remove(pairing);
        self.web.write().open.retain(|(p, _), _| p != pairing);
        if self
            .web
            .read()
            .link
            .as_ref()
            .is_some_and(|(id, ..)| id == pairing)
        {
            self.web.write().link = None;
        }
        self.web.write().saved.save();
    }

    /// `GET /v1/relay/pairings`: pairings the server no longer has go; one claimed while this
    /// computer was away gets its browser's key.
    fn web_sync_pairings(&mut self, cx: &mut Context<Self>) {
        let cloud = self.cloud.clone();
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let list = cx
                .background_spawn(async move {
                    let token = cloud
                        .token()
                        .ok_or_else(|| t!("Not signed in.").to_string())?;
                    cloud.client.relay_pairings(&token).map_err(token_err)
                })
                .await;
            let Ok(v) = list else { return };
            let Some(list) = messages::parse::<PairingList>(v) else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let there: HashMap<String, _> = list
                    .pairings
                    .into_iter()
                    .map(|p| (p.id.clone(), p))
                    .collect();
                let gone: Vec<String> = this
                    .web
                    .read()
                    .saved
                    .pairings
                    .keys()
                    .filter(|id| !there.contains_key(*id))
                    .cloned()
                    .collect();
                for id in gone {
                    this.web_forget(&id);
                }
                for (id, p) in &there {
                    if let Some(s) = this.web.write().saved.pairings.get_mut(id) {
                        if s.phone_key.is_none() && p.phone_key.is_some() {
                            s.phone_key = p.phone_key.clone();
                            s.phone_name = p.phone_name.clone();
                        }
                    }
                }
                this.web.write().saved.save();
                this.web_status(cx);
            });
        })
        .detach();
    }

    /// One-click pairing asked from the web app: a key pair, this computer's key to the server,
    /// and the code shown here to compare.
    fn web_pairing_request(
        &mut self,
        r: wraithgrid_relay::server::PairingRequest,
        cx: &mut Context<Self>,
    ) {
        if !self.web.read().saved.enabled
            || self.web.read().saved.pairings.contains_key(&r.pairing)
            || r.phone_key.len() != 43
        {
            return;
        }
        if self.web.read().request.is_some() {
            self.web_answer_request(false, cx);
        }
        let Ok(keys) = crypto::new_key_pair() else {
            return;
        };
        let code = crypto::pairing_code(&r.pairing, &keys.public_key, &r.phone_key);
        self.web.write().saved.pairings.insert(
            r.pairing.clone(),
            SavedPairing {
                secret_key: keys.secret_key,
                public_key: keys.public_key.clone(),
                device_name: r.device_name.clone(),
                code: None,
                phone_key: Some(r.phone_key.clone()),
                phone_name: Some(r.phone_name.chars().take(64).collect()),
                confirmed: false,
                created_at: messages::now_ms(),
                out: 0,
                seen_at: None,
            },
        );
        self.web.write().saved.device_name = Some(r.device_name.clone());
        self.web.write().saved.save();
        // Shown once the server has this computer's key (then both screens show the code).
        let request = WebRequest {
            pairing: r.pairing.clone(),
            name: r.phone_name.chars().take(64).collect(),
            code,
            at: Instant::now(),
        };
        let (cloud, id, key) = (self.cloud.clone(), r.pairing, keys.public_key);
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let sent = cx
                .background_spawn(async move {
                    let token = cloud
                        .token()
                        .ok_or_else(|| t!("Not signed in.").to_string())?;
                    cloud
                        .client
                        .relay_request_key(&token, &id, &key)
                        .map_err(token_err)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match sent {
                    Ok(()) => this.web.write().request = Some(request),
                    Err(e) => {
                        this.web_forget(&request.pairing);
                        this.web.write().error = Some(e);
                    }
                }
                this.web_status(cx);
            });
        })
        .detach();
    }

    /// The user's answer to the browser that asked: trusted only once the server took Allow.
    fn web_answer_request(&mut self, allow: bool, cx: &mut Context<Self>) {
        let Some(r) = self.web.write().request.take() else {
            return;
        };
        let (cloud, id) = (self.cloud.clone(), r.pairing);
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let answered = {
                let id = id.clone();
                cx.background_spawn(async move {
                    let token = cloud
                        .token()
                        .ok_or_else(|| t!("Not signed in.").to_string())?;
                    cloud
                        .client
                        .relay_request_answer(&token, &id, allow)
                        .map_err(token_err)
                })
                .await
            };
            let _ = this.update(cx, |this, cx| {
                match (allow, answered) {
                    (true, Ok(())) => {
                        if let Some(p) = this.web.write().saved.pairings.get_mut(&id) {
                            p.confirmed = true;
                        }
                        this.web.write().online.insert(id);
                        this.web.write().saved.save();
                    }
                    (_, r) => {
                        if let Err(e) = r {
                            this.web.write().error = Some(e);
                        }
                        this.web_forget(&id);
                    }
                }
                this.web_status(cx);
            });
        })
        .detach();
        self.web_status(cx);
    }

    /// Settings → Web access.
    pub(super) fn web_action(&mut self, a: WebAction, cx: &mut Context<Self>) {
        match a {
            WebAction::Pair => self.web_pair(cx),
            WebAction::CancelLink => {
                self.web.write().claimed = None;
                let link = self.web.write().link.take();
                if let Some((id, ..)) = link {
                    self.web_unpair(id, cx);
                }
            }
            WebAction::Unpair(id) => self.web_unpair(id, cx),
            WebAction::Enable(on) => {
                self.web.write().saved.enabled = on;
                self.web.write().saved.save();
                if !on {
                    self.web_drop_socket();
                }
            }
            // Browsers learn it with the next state and each open chat's items (`setApprovals`).
            WebAction::Approvals(a) => {
                self.web.write().saved.set_approvals(a);
                self.web.write().saved.save();
                self.web.write().state_at = None;
            }
            WebAction::Answer(allow) => self.web_answer_request(allow, cx),
        }
        self.web_status(cx);
    }

    /// `pair()`: a pending pairing on the server, a key pair, and the link to open in a browser.
    fn web_pair(&mut self, cx: &mut Context<Self>) {
        if self.web.read().pairing {
            return;
        }
        self.web.write().pairing = true;
        self.web.write().error = None;
        let cloud = self.cloud.clone();
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let made = cx
                .background_spawn(async move {
                    let token = cloud
                        .token()
                        .ok_or_else(|| t!("Not signed in.").to_string())?;
                    let v = cloud.client.relay_pair(&token).map_err(token_err)?;
                    let r = messages::parse::<CreatePairingResponse>(v)
                        .ok_or_else(|| t!("The server's answer wasn't a pairing.").to_string())?;
                    Ok::<_, String>((r, cloud.client.server.clone()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.web.write().pairing = false;
                match made {
                    Err(e) => this.web.write().error = Some(e),
                    Ok((r, server)) => {
                        let Ok(keys) = crypto::new_key_pair() else {
                            return;
                        };
                        // Unclaimed links before this one go.
                        let stale: Vec<String> = this
                            .web
                            .read()
                            .saved
                            .pairings
                            .iter()
                            .filter(|(_, p)| p.phone_key.is_none())
                            .map(|(id, _)| id.clone())
                            .collect();
                        for id in stale {
                            this.web.write().saved.pairings.remove(&id);
                        }
                        let id = r.pairing.id.clone();
                        let link = PairingLink {
                            v: 1,
                            server,
                            pairing_id: id.clone(),
                            code: r.code.clone(),
                            desktop_key: keys.public_key.clone(),
                            device_name: r.pairing.device_name.clone(),
                        };
                        this.web.write().saved.pairings.insert(
                            id.clone(),
                            SavedPairing {
                                secret_key: keys.secret_key,
                                public_key: keys.public_key,
                                device_name: r.pairing.device_name.clone(),
                                code: Some(r.code.clone()),
                                phone_key: None,
                                phone_name: None,
                                // Trusted once its browser repeats the code (`pair.confirm`).
                                confirmed: false,
                                created_at: messages::now_ms(),
                                out: 0,
                                seen_at: None,
                            },
                        );
                        this.web.write().saved.device_name = Some(r.pairing.device_name.clone());
                        this.web.write().saved.save();
                        let url = messages::pairing_link_url(&app_url(), &link);
                        let until = chrono::DateTime::parse_from_rfc3339(&r.pairing.expires_at)
                            .ok()
                            .map(|t| t.timestamp_millis());
                        this.web.write().link = Some((id, url, until));
                        this.web.write().claimed = None;
                    }
                }
                this.web_status(cx);
            });
        })
        .detach();
    }

    fn web_unpair(&mut self, id: String, cx: &mut Context<Self>) {
        self.web_forget(&id);
        let cloud = self.cloud.clone();
        cx.background_spawn(async move {
            if let Some(token) = cloud.token() {
                let _ = cloud.client.relay_unpair(&token, &id);
            }
        })
        .detach();
        self.web_status(cx);
    }

    /// Browsers not seen for Settings' days (`unpairIdleDays`, 0: never) are unpaired.
    fn web_idle_unpair(&mut self, cx: &mut Context<Self>) {
        if self.web.read().socket.is_none() {
            return;
        }
        let days = wraithgrid_core::prefs::number(&self.config().settings.prefs, "unpairIdleDays");
        let now = messages::now_ms();
        let online = self.web.read().online.clone();
        for id in online {
            if let Some(p) = self.web.write().saved.pairings.get_mut(&id) {
                p.seen_at = Some(now);
            }
        }
        for p in self.web.write().saved.pairings.values_mut() {
            if p.confirmed && p.seen_at.is_none() {
                p.seen_at = Some(now);
            }
        }
        if days > 0 {
            let old: Vec<String> = self
                .web
                .read()
                .saved
                .pairings
                .iter()
                .filter(|(id, p)| {
                    p.confirmed
                        && !self.web.read().online.contains(*id)
                        && now - p.seen_at.unwrap_or(now) > days * 86_400_000
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in old {
                self.web_unpair(id, cx);
            }
        }
        self.web.write().saved.save();
    }

    fn web_channel(&mut self, pairing: &str) -> Option<Channel> {
        if let Some(c) = self.web.read().channels.get(pairing) {
            return Some(c.clone());
        }
        let p = self.web.read().saved.pairings.get(pairing)?.clone();
        let c = crypto::channel(
            Role::Desktop,
            &p.secret_key,
            p.phone_key.as_deref()?,
            pairing,
        )
        .ok()?;
        self.web
            .write()
            .channels
            .insert(pairing.to_string(), c.clone());
        Some(c)
    }

    /// Sends one message to a confirmed pairing.
    fn web_send(&mut self, pairing: &str, m: &ToWeb) {
        if !self
            .web
            .read()
            .saved
            .pairings
            .get(pairing)
            .is_some_and(|p| p.confirmed)
        {
            return;
        }
        let Some(ch) = self.web_channel(pairing) else {
            return;
        };
        let frame = {
            let web = &mut *self.web.write();
            let Some(p) = web.saved.pairings.get_mut(pairing) else {
                return;
            };
            let mut out = Counter::new(p.out);
            let Ok(payload) = messages::encode(&ch, &mut out, m, messages::now_ms()) else {
                return;
            };
            p.out = out.last;
            web.seq += 1;
            ClientFrame::data(pairing, web.seq, payload).to_json()
        };
        self.web_send_raw(frame);
        self.web_save_soon();
    }

    fn ack(&mut self, pairing: &str, req: String, error: Option<String>, pane: Option<String>) {
        self.web_send(
            pairing,
            &ToWeb::Ack(Ack {
                req,
                ok: error.is_none(),
                error,
                pane_id: pane,
            }),
        );
    }

    /// One sealed message from a browser.
    fn web_data(
        &mut self,
        pairing: &str,
        payload: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ch) = self.web_channel(pairing) else {
            return;
        };
        let now = messages::now_ms();
        let msg = {
            let mut web = self.web.write();
            let counter = (web.incoming)
                .entry(pairing.to_string())
                .or_insert_with(|| Counter::new(0));
            messages::decode::<ToDesktop>(&ch, counter, payload, now)
        };
        let Some(msg) = msg else {
            return;
        };
        self.web.write().online.insert(pairing.to_string());
        if let Some(p) = self.web.write().saved.pairings.get_mut(pairing) {
            p.seen_at = Some(now);
        }
        self.web_save_soon();
        let confirmed = self
            .web
            .read()
            .saved
            .pairings
            .get(pairing)
            .is_some_and(|p| p.confirmed && p.phone_key.is_some());
        // A link's browser confirms with the code it was shown, before anything else.
        if let ToDesktop::PairConfirm(c) = &msg {
            let fits = {
                let saved = &mut self.web.write().saved;
                let asked = (saved.pairings.get_mut(pairing)).filter(|p| {
                    p.code.as_deref() == Some(c.code.as_str())
                        && p.phone_key.as_deref() == Some(c.phone_key.as_str())
                });
                let fits = asked.is_some();
                if let Some(p) = asked {
                    p.confirmed = true;
                    p.code = None;
                    p.phone_name = Some(c.phone_name.clone());
                    saved.save();
                }
                fits
            };
            if fits {
                self.web_status(cx);
            }
            return;
        }
        if !confirmed {
            return;
        }
        match msg {
            ToDesktop::PairConfirm(_) => {}
            ToDesktop::Sync(_) => {
                self.web.write().synced.insert(pairing.to_string());
                self.web.write().last_state.remove(pairing);
                self.web_push_state(cx);
            }
            ToDesktop::ChatOpen(r) => self.web_open_chat(pairing, &r.pane_id, window, cx),
            ToDesktop::ChatClose(r) => {
                self.web
                    .write()
                    .open
                    .remove(&(pairing.to_string(), r.pane_id));
            }
            ToDesktop::ChatSend(m) => {
                let images = match self.web_take_uploads(pairing, m.images.as_deref()) {
                    Ok(i) => i,
                    Err(e) => return self.ack(pairing, m.req, Some(e), None),
                };
                let error = match self.web_chat_view(&m.pane_id, window, cx) {
                    Some(chat) => {
                        chat.update(cx, |c, cx| c.web_send(&m.text, images, window, cx));
                        None
                    }
                    None => Some(t!("That chat is gone.").into()),
                };
                self.ack(pairing, m.req, error, None);
            }
            ToDesktop::ChatNew(m) => {
                let images = match self.web_take_uploads(pairing, m.images.as_deref()) {
                    Ok(i) => i,
                    Err(e) => return self.ack(pairing, m.req, Some(e), None),
                };
                match self.web_new_chat(&m.ws_id, cx) {
                    Err(e) => self.ack(pairing, m.req, Some(e), None),
                    Ok(pane) => {
                        if !m.text.is_empty() || !images.is_empty() {
                            if let Some(chat) = self.web_chat_view(&pane, window, cx) {
                                chat.update(cx, |c, cx| c.web_send(&m.text, images, window, cx));
                            }
                        }
                        self.ack(pairing, m.req, None, Some(pane));
                        self.web.write().last_state.remove(pairing);
                        self.web_push_state(cx);
                    }
                }
            }
            ToDesktop::ChatStop(m) => {
                let error = match self.chats.get(&m.pane_id) {
                    Some(c) => {
                        c.update(cx, |c, cx| c.web_stop(cx));
                        None
                    }
                    None => Some(t!("That chat is gone.").into()),
                };
                self.ack(pairing, m.req, error, None);
            }
            ToDesktop::ChatImage(m) => self.web_upload(pairing, m),
            ToDesktop::ChatAnswer(m) => {
                let result = match self.chats.get(&m.pane_id) {
                    None => Err(t!("That chat is gone.").to_string()),
                    Some(c) => {
                        let answers = if m.skip == Some(true) {
                            None
                        } else {
                            m.answers.map(|a| a.0)
                        };
                        c.update(cx, |c, cx| c.web_answer(&m.ask, answers, cx))
                    }
                };
                self.ack(pairing, m.req, result.err(), None);
            }
            ToDesktop::ChatSet(m) => {
                let result = match self.chats.get(&m.pane_id) {
                    None => Err(t!("That chat is gone.").to_string()),
                    Some(c) => c.update(cx, |c, cx| c.web_set(m.model, m.effort, m.mode, cx)),
                };
                self.ack(pairing, m.req, result.err(), None);
            }
            ToDesktop::ChatThumbs(m) => {
                let thumbs = self.chats.get(&m.pane_id).and_then(|c| {
                    c.read(cx).items().iter().find_map(|it| match it {
                        wraithgrid_chat::ChatItem::User { id, thumbs, .. } if *id == m.item => {
                            thumbs.clone()
                        }
                        _ => None,
                    })
                });
                if let Some(t) = thumbs {
                    for f in wire::thumb_frames(&m.pane_id, &m.item, &t) {
                        self.web_send(pairing, &ToWeb::ChatThumb(f));
                    }
                }
            }
            ToDesktop::ChatApprove(m) => {
                let result = self.web_approve(&m, window, cx);
                self.ack(pairing, m.req, result.err(), None);
            }
        }
    }

    /// `approve()`: a paired browser's answer to a tool approval, only when this computer lets
    /// the web answer that kind of tool (`web_approve_check`), as this window's Allow / Always
    /// allow / Deny.
    fn web_approve(
        &mut self,
        m: &messages::ChatApprove,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let approvals = self.web.read().saved.approvals();
        if approvals == WebApprovals::Off {
            return Err(t!("Tool approvals from the web are off on this computer.").into());
        }
        let chat = self
            .web_chat_view(&m.pane_id, window, cx)
            .ok_or_else(|| t!("That chat is gone.").to_string())?;
        let v = chat.read(cx);
        let items = relay_items(v.items());
        let busy = v.thread().busy;
        web_approve_check(
            &items,
            busy,
            &m.approval,
            m.at,
            m.decision,
            approvals,
            messages::now_ms(),
        )?;
        let decision = match m.decision {
            messages::ApprovalDecision::Allow => wraithgrid_chat::ApprovalDecision::Allow,
            messages::ApprovalDecision::Always => wraithgrid_chat::ApprovalDecision::Always,
            messages::ApprovalDecision::Deny => wraithgrid_chat::ApprovalDecision::Deny,
        };
        chat.update(cx, |c, cx| c.web_approve(&m.approval, decision, cx))
            .then_some(())
            .ok_or_else(|| t!("That request was answered already.").to_string())
    }

    /// Debug builds: `WRAITHGRID_OPEN=web|web-pair` opens Settings → Web access; `web-pair`
    /// with a made-up pairing link (never sent anywhere) in its dialog, for screenshots.
    pub(super) fn open_web_from_env(
        &mut self,
        pair: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(window, cx);
        let Some(view) = self.settings_view.clone() else {
            return;
        };
        view.update(cx, |v, cx| v.show_tab("web", cx));
        if pair {
            let until = messages::now_ms() + 10 * 60 * 1000;
            let url = format!("{}/pair#demo-link-for-screenshots", app_url());
            self.web.write().link = Some(("demo".into(), url, Some(until)));
            view.update(cx, |v, _| v.show_web_pairing());
        }
        self.web_status(cx);
    }

    /// The chat view of a pane (made if it isn't drawn yet), None when it isn't a local chat.
    pub(super) fn web_chat_view(
        &mut self,
        pane_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<crate::chat_view::ChatView>> {
        let c = self.config();
        let (ws, pane) = c
            .workspaces
            .iter()
            .find_map(|w| w.panes.iter().find(|p| p.id == pane_id).map(|p| (w, p)))?;
        if ws.machine_id.is_some()
            || pane.view != PaneView::Chat
            || self.as_terminal.contains(&pane.id)
        {
            return None;
        }
        let pane = pane.clone();
        Some(self.chat(&pane, window, cx))
    }

    /// `chat.new`: a chat in the project (the window's own project stays as it is).
    fn web_new_chat(&mut self, ws_id: &str, cx: &mut Context<Self>) -> Result<String, String> {
        let c = self.config();
        let ws = c
            .workspaces
            .iter()
            .find(|w| w.id == ws_id)
            .ok_or(t!("That project is gone."))?;
        if ws.machine_id.is_some() {
            return Err("That project runs on another machine.".into());
        }
        let folder = ws.project_folder().ok_or("That project has no folder.")?;
        let account = ws
            .account_id
            .clone()
            .or_else(|| c.settings.default_account_id.clone())
            .filter(|a| {
                c.account(a)
                    .is_some_and(|a| a.signed_in && c.opens_chat(a.cli))
            })
            .or_else(|| {
                c.accounts
                    .iter()
                    .find(|a| a.signed_in && c.opens_chat(a.cli))
                    .map(|a| a.id.clone())
            })
            .ok_or(t!("Add an account to chat with first."))?;
        Ok(self.add_pane(
            Some(ws_id.into()),
            Some(account),
            folder,
            vec![],
            false,
            true,
            cx,
        ))
    }

    /// `chat.image`: one part of an upload, kept until a message names it.
    fn web_upload(&mut self, pairing: &str, m: messages::ChatImage) {
        let mut web = self.web.write();
        let ups = web.uploads.entry(pairing.to_string()).or_default();
        ups.retain(|_, u| u.at.elapsed() < UPLOAD_AGE);
        if !ups.contains_key(&m.upload) && ups.len() >= UPLOADS_MAX {
            return;
        }
        let up = ups.entry(m.upload.clone()).or_insert_with(|| Upload {
            media_type: m.media_type.clone(),
            parts: vec![None; m.parts as usize],
            at: Instant::now(),
        });
        if up.parts.len() != m.parts as usize || up.media_type != m.media_type {
            return;
        }
        let slot = &mut up.parts[m.part as usize];
        if slot.is_some() {
            return;
        }
        *slot = Some(m.data);
        let size: usize = up.parts.iter().flatten().map(String::len).sum();
        if size > IMAGE_CHARS_MAX {
            ups.remove(&m.upload);
        }
    }

    /// The images a message names, decoded; an error when one is missing or broken.
    fn web_take_uploads(
        &mut self,
        pairing: &str,
        names: Option<&[String]>,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        use base64::Engine as _;
        let mut out = vec![];
        for name in names.unwrap_or_default() {
            let up = (self.web.write().uploads)
                .get_mut(pairing)
                .and_then(|u| u.remove(name))
                .filter(|u| u.at.elapsed() < UPLOAD_AGE && u.parts.iter().all(Option::is_some))
                .ok_or(t!("An image didn't arrive whole: send it again."))?;
            let joined: String = up.parts.into_iter().flatten().collect();
            if !joined.len().is_multiple_of(4) {
                return Err(t!("An image didn't arrive whole: send it again.").into());
            }
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(joined)
                .map_err(|_| t!("An image didn't arrive whole: send it again.").to_string())?;
            out.push((up.media_type, bytes));
        }
        Ok(out)
    }

    /// `chat.open`: the chat's snapshot, then its changes as they come.
    fn web_open_chat(
        &mut self,
        pairing: &str,
        pane_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.web_chat_view(pane_id, window, cx) else {
            return self.web_send(
                pairing,
                &ToWeb::ChatGone(PaneRef {
                    pane_id: pane_id.into(),
                }),
            );
        };
        let v = chat.read(cx);
        let items = relay_items(v.items());
        let background = relay_background(&v.thread().background);
        let settings = v.web_settings();
        let busy = v.thread().busy;
        let slash = relay_slash(v.thread());
        let thread = Thread {
            items: &items,
            busy,
            slash: &slash,
            background: &background,
        };
        let snap = wire::snapshot(
            pane_id,
            &thread,
            Some(settings.clone()),
            messages::now_ms(),
            self.web.read().saved.approvals(),
        );
        let mut open = OpenChat {
            last_busy: Some(busy),
            commands: serde_json::to_string(&snap.commands.clone().unwrap_or_default())
                .unwrap_or_default(),
            settings: serde_json::to_string(&settings).unwrap_or_default(),
            background: wire::background_key(&background),
            ..OpenChat::default()
        };
        wire::mark_sent(&mut open.sent, &snap.items);
        (self.web.write().open).insert((pairing.to_string(), pane_id.to_string()), open);
        self.web_send(pairing, &ToWeb::ChatSnapshot(snap));
    }

    /// Each open chat's new and changed items, and its settings or background when they moved.
    fn web_push_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let keys: Vec<(String, String)> = self.web.read().open.keys().cloned().collect();
        for (pairing, pane) in keys {
            let Some(chat) = self.web_chat_view(&pane, window, cx) else {
                self.web
                    .write()
                    .open
                    .remove(&(pairing.clone(), pane.clone()));
                self.web_send(&pairing, &ToWeb::ChatGone(PaneRef { pane_id: pane }));
                continue;
            };
            let v = chat.read(cx);
            let items = relay_items(v.items());
            let background = relay_background(&v.thread().background);
            let settings = v.web_settings();
            let busy = v.thread().busy;
            let commands = wire::wire_commands(&relay_slash(v.thread()));
            let approvals = self.web.read().saved.approvals();
            let mut web = self.web.write();
            let Some(open) = web.open.get_mut(&(pairing.clone(), pane.clone())) else {
                continue;
            };
            let thread = Thread {
                items: &items,
                busy,
                slash: &[],
                background: &background,
            };
            let mut frames =
                wire::updates(&pane, &thread, &mut open.sent, open.last_busy, approvals);
            open.last_busy = Some(busy);
            let s = serde_json::to_string(&settings).unwrap_or_default();
            let b = wire::background_key(&background);
            let c = serde_json::to_string(&commands).unwrap_or_default();
            if s != open.settings || b != open.background || c != open.commands {
                let mut u = ChatUpdate::new(pane.clone(), vec![], busy);
                if c != open.commands {
                    u.commands = Some(commands);
                    open.commands = c;
                }
                if s != open.settings {
                    u.settings = Some(settings);
                    open.settings = s;
                }
                if b != open.background {
                    u.background = Some(wire::wire_background(&background, messages::now_ms()));
                    open.background = b;
                }
                frames.push(u);
            }
            drop(web);
            for f in frames {
                self.web_send(&pairing, &ToWeb::ChatUpdate(f));
            }
        }
    }

    /// The projects and their chats, to every synced browser whose copy differs.
    fn web_push_state(&mut self, cx: &mut Context<Self>) {
        let c = self.config();
        let home = home_dir().to_string_lossy().into_owned();
        let projects: Vec<WireProject> = c
            .workspaces
            .iter()
            .filter(|w| w.machine_id.is_none())
            .map(|w| {
                let folder = w.project_folder().map(|f| contract_home(&f, &home));
                let can_chat = folder.is_some()
                    && c.accounts
                        .iter()
                        .any(|a| a.signed_in && c.opens_chat(a.cli));
                let chats = w
                    .panes
                    .iter()
                    .filter(|p| p.view == PaneView::Chat && !self.as_terminal.contains(&p.id))
                    .map(|p| {
                        let status = self.pane_status(&p.id);
                        let account = p.account_id.as_deref().and_then(|id| c.account(id));
                        WireChat {
                            pane_id: p.id.clone(),
                            title: p.title.clone(),
                            cli: account.map_or_else(|| "claude".into(), |a| a.cli.as_str().into()),
                            account: account.map_or_else(String::new, |a| a.name.clone()),
                            busy: matches!(status, Some("running")),
                            waiting: matches!(status, Some("approval")),
                            active_at: self.chat_active_at(p).map(|t| t as f64),
                            background: matches!(status, Some("background")).then_some(true),
                        }
                    })
                    .collect();
                WireProject {
                    id: w.id.clone(),
                    name: w.name.clone(),
                    folder,
                    can_chat,
                    icon: (!w.icon.is_empty() && w.icon != "folder").then(|| w.icon.clone()),
                    chats,
                }
            })
            .collect();
        let device = self
            .web
            .read()
            .saved
            .device_name
            .clone()
            .or_else(|| {
                self.web
                    .read()
                    .saved
                    .pairings
                    .values()
                    .next()
                    .map(|p| p.device_name.clone())
            })
            .unwrap_or_else(|| "Wraithgrid".into());
        let state = wire::state(&device, projects, self.web.read().saved.approvals());
        let json = serde_json::to_string(&state).unwrap_or_default();
        let synced: Vec<String> = self.web.read().synced.iter().cloned().collect();
        for p in synced {
            if self.web.read().last_state.get(&p) == Some(&json) {
                continue;
            }
            self.web.write().last_state.insert(p.clone(), json.clone());
            self.web_send(&p, &ToWeb::State(state.clone()));
        }
        let _ = cx;
    }
}

impl Shell {
    /// One-click pairing, over everything (`RelayRequestDialog`): a browser signed in to this
    /// account asks to use this computer; Allow only when it shows the same code.
    pub(super) fn web_request_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::a11y::A11y as _;
        use gpui_kit::component::ActiveTheme as _;
        let r = self.web.read().request.clone()?;
        let theme = cx.theme().clone();
        let fg = theme.foreground;
        let button = |id: &'static str, label: &'static str, primary: bool| {
            let (bg, text, hover) = if primary {
                (theme.primary, theme.primary_foreground, theme.primary_hover)
            } else {
                (fg.opacity(0.06), fg, fg.opacity(0.1))
            };
            div()
                .id(id)
                .a11y_button(label)
                .h(cpx(30.))
                .px(cpx(14.))
                .flex()
                .items_center()
                .rounded(crate::tokens::r2())
                .text_size(cpx(13.))
                .bg(bg)
                .text_color(text)
                .cursor_pointer()
                .child(crate::motion::glow(None, hover, crate::tokens::r2()))
                .hover(|d| d.text_color(text))
                .child(label)
        };
        let card = div()
            .id("web-request")
            .role(gpui_kit::Role::AlertDialog)
            .aria_label(t!("Allow a browser to use this computer?"))
            .occlude()
            .w(cpx(440.))
            .max_w(relative(0.94))
            .p(cpx(20.))
            .flex()
            .flex_col()
            .gap(cpx(12.))
            .rounded(crate::tokens::r3())
            .border_1()
            .border_color(fg.opacity(0.1))
            .bg(theme.popover)
            .shadow_lg()
            .child(
                div()
                    .text_size(cpx(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("Allow a browser to use this computer?")),
            )
            .child(div().text_size(cpx(13.)).line_height(relative(1.5)).child(t!("{name}, signed in to your Wraithgrid account, asks to work on this computer's projects: read and send chats, start chats and clone repositories.", name = r.name)))
            .child(
                div()
                    .text_size(cpx(13.))
                    .text_color(theme.muted_foreground)
                    .child(t!("Allow only if the browser shows this same code:")),
            )
            .child(
                div()
                    .id("web-request-code")
                    .aria_label(t!("Code {code}", code = r.code))
                    .font_family(crate::fonts::mono())
                    .text_size(cpx(26.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(r.code.clone()),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                if self.web.read().saved.approvals() == WebApprovals::Off {
                    t!("Tool approvals stay on this computer. You can remove it later in Settings → Web access.")
                } else {
                    t!("Tool approvals from the web are on: it could answer them too. You can remove it later in Settings → Web access.")
                },
            ))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(cpx(8.))
                    .child(button("web-deny", t!("Deny"), false).on_click(cx.listener(
                        |this, _, _, cx| this.web_action(WebAction::Answer(false), cx),
                    )))
                    .child(button("web-allow", t!("Allow"), true).on_click(cx.listener(
                        |this, _, _, cx| this.web_action(WebAction::Answer(true), cx),
                    ))),
            );
        Some(
            crate::motion::animate(
                div()
                    .id("web-request-scrim")
                    .absolute()
                    .inset_0()
                    .flex()
                    .justify_center()
                    .items_start()
                    .pt(cpx(96.))
                    .occlude()
                    .child(card),
                "web-request-in",
                180,
                crate::motion::ui_ease(),
                |d, t| d.bg(hsla(0., 0., 0., 0.45 * t)),
            )
            .into_any_element(),
        )
    }
}

/// The web app pairing links open (`WRAITHGRID_APP_URL` overrides it, e.g. a local dev server).
fn app_url() -> String {
    std::env::var("WRAITHGRID_APP_URL")
        .ok()
        .filter(|u| u.starts_with("https://") || u.starts_with("http://localhost"))
        .unwrap_or_else(|| "https://app.wraithgrid.cachewraith.com".into())
}
