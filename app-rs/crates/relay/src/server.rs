//! What the desktop says to wraithgrid-server about the relay (port of wraithgrid-protocol
//! src/relay.ts): the WebSocket frames (JSON text, `t` names each), the pairing REST bodies and the
//! connect ticket. The server only routes `payload`s, sealed by [`crate::messages::encode`].
//!
//! Endpoints (bearer: the desktop's session): `POST /v1/relay/pairings` → [`CreatePairingResponse`];
//! `GET /v1/relay/pairings` → [`PairingList`]; `DELETE /v1/relay/pairings/:id` (unpair);
//! `POST /v1/relay/requests/:id/key` [`PairingRequestKeyBody`]; `POST /v1/relay/requests/:id/approve`
//! or `…/deny`; `POST /v1/relay/ticket` → [`RelayTicket`] for `GET /v1/relay/connect?ticket=…`.
//! The browser side: `POST /v1/relay/pairings/:id/claim` [`ClaimPairingRequest`],
//! `GET /v1/relay/desktops` → [`RelayDesktopList`], `POST /v1/relay/requests`
//! [`PairingRequestBody`] → [`PairingRequestStatus`].

use serde::{Deserialize, Serialize};

use crate::js;
use crate::messages::{all, between, is_key, opt, trim, Schema, StrMap};

/// Wire versions this speaks; `hello` offers them, `welcome` picks one.
pub const RELAY_VERSIONS: [i64; 1] = [1];
/// Sealed bytes per frame, base64url: 64 KiB of ciphertext.
pub const CIPHERTEXT_MAX: usize = 87_400;

/// `Id(prefix)`: `/^<prefix>_[A-Za-z0-9]{8,32}$/`.
fn prefixed(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix)
        .and_then(|r| r.strip_prefix('_'))
        .is_some_and(|r| {
            (8..=32).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}
/// `pair_…` (the server's ids; a pairing link takes a looser `pair_[A-Za-z0-9_-]{1,64}`).
pub fn is_pairing_id(s: &str) -> bool {
    prefixed(s, "pair")
}
/// `apr_…`
pub fn is_approval_id(s: &str) -> bool {
    prefixed(s, "apr")
}
/// `dev_…`
pub fn is_device_id(s: &str) -> bool {
    prefixed(s, "dev")
}
/// `Ciphertext`: base64url, 1–87 400 characters.
pub fn is_ciphertext(s: &str) -> bool {
    (1..=CIPHERTEXT_MAX).contains(&s.len()) && js::is_b64u(s)
}
fn seq(n: i64) -> bool {
    (0..=js::MAX_SAFE).contains(&n)
}
/// `PhoneName` / `DeviceName`: trimmed, 1–64.
fn name(s: &mut String) -> bool {
    trim(s);
    between(s, 1, 64)
}

/// `z.iso.datetime()`: `YYYY-MM-DDTHH:MM[:SS[.fff…]]Z` (UTC only). Months and days are checked
/// for range, not per month.
pub fn is_timestamp(s: &str) -> bool {
    let b = s.as_bytes();
    let digits =
        |r: std::ops::Range<usize>| b.get(r).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    let num = |r: std::ops::Range<usize>| s[r].parse::<u32>().unwrap_or(99);
    if b.len() < 17 || !digits(0..4) || b[4] != b'-' || !digits(5..7) || b[7] != b'-' {
        return false;
    }
    if !digits(8..10) || b[10] != b'T' || !digits(11..13) || b[13] != b':' || !digits(14..16) {
        return false;
    }
    let ok = (1..=12).contains(&num(5..7))
        && (1..=31).contains(&num(8..10))
        && num(11..13) <= 23
        && num(14..16) <= 59;
    let rest = &s[16..];
    let rest = match rest.strip_prefix(':') {
        Some(r) => {
            if !r
                .get(..2)
                .is_some_and(|d| d.bytes().all(|c| c.is_ascii_digit()))
                || num(17..19) > 59
            {
                return false;
            }
            match r[2..].strip_prefix('.') {
                Some(f) => {
                    let frac = f.trim_end_matches('Z');
                    if frac.is_empty() || !frac.bytes().all(|c| c.is_ascii_digit()) {
                        return false;
                    }
                    &f[frac.len()..]
                }
                None => &r[2..],
            }
        }
        None => rest,
    };
    ok && rest == "Z"
}

// ---- pairings (REST) ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PairingStatus {
    Pending,
    Active,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pairing {
    pub id: String,
    pub device_id: String,
    pub device_name: String,
    pub status: PairingStatus,
    /// Set once claimed.
    #[serde(deserialize_with = "js::nullable")]
    pub phone_name: Option<String>,
    #[serde(deserialize_with = "js::nullable")]
    pub phone_key: Option<String>,
    pub created_at: String,
    /// A pending pairing can be claimed until then.
    pub expires_at: String,
    #[serde(deserialize_with = "js::nullable")]
    pub claimed_at: Option<String>,
    #[serde(deserialize_with = "js::nullable")]
    pub last_used_at: Option<String>,
}

impl Schema for Pairing {
    fn check(&mut self) -> bool {
        is_pairing_id(&self.id)
            && is_device_id(&self.device_id)
            && name(&mut self.device_name)
            && self.phone_name.as_mut().is_none_or(name)
            && opt(&self.phone_key, |k| is_key(k))
            && is_timestamp(&self.created_at)
            && is_timestamp(&self.expires_at)
            && opt(&self.claimed_at, |t| is_timestamp(t))
            && opt(&self.last_used_at, |t| is_timestamp(t))
    }
}

/// `POST /v1/relay/pairings` (desktop session): a pending pairing and its one-time code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePairingResponse {
    pub pairing: Pairing,
    /// 32 random bytes, base64url; shown once, in the link.
    pub code: String,
}

impl Schema for CreatePairingResponse {
    fn check(&mut self) -> bool {
        self.pairing.check() && is_key(&self.code)
    }
}

/// `GET /v1/relay/pairings`: a desktop session sees only its own device's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingList {
    pub pairings: Vec<Pairing>,
}

impl Schema for PairingList {
    fn check(&mut self) -> bool {
        self.pairings.iter_mut().all(Schema::check)
    }
}

/// `POST /v1/relay/pairings/:id/claim` (browser, signed in as the desktop's owner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimPairingRequest {
    pub code: String,
    pub phone_name: String,
    pub phone_key: String,
}

impl Schema for ClaimPairingRequest {
    fn check(&mut self) -> bool {
        is_key(&self.code) && name(&mut self.phone_name) && is_key(&self.phone_key)
    }
}

/// `GET /v1/relay/desktops` (browser session): one of the user's signed-in desktops.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayDesktop {
    pub id: String,
    pub name: String,
    /// Connected to the relay now: only these can be asked to pair.
    pub online: bool,
    pub last_seen_at: String,
    /// The app version it last reported: one-click pairing needs 2.5.0 or newer.
    pub app_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayDesktopList {
    pub desktops: Vec<RelayDesktop>,
}

/// `POST /v1/relay/requests` (browser session): ask a desktop to pair with this browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairingRequestBody {
    pub device_id: String,
    pub phone_name: String,
    pub phone_key: String,
}

impl Schema for PairingRequestBody {
    fn check(&mut self) -> bool {
        is_device_id(&self.device_id) && name(&mut self.phone_name) && is_key(&self.phone_key)
    }
}

/// `POST /v1/relay/requests/:id/key` (the asked desktop): its public key for this pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairingRequestKeyBody {
    pub desktop_key: String,
}

impl Schema for PairingRequestKeyBody {
    fn check(&mut self) -> bool {
        is_key(&self.desktop_key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PairingRequestState {
    Waiting,
    Active,
    Denied,
    Expired,
}

/// `POST /v1/relay/requests` answer, and `GET /v1/relay/requests/:id` (browser) while it waits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingRequestStatus {
    pub pairing: String,
    pub state: PairingRequestState,
    pub device_name: String,
    /// None until the desktop sent it.
    #[serde(deserialize_with = "js::nullable")]
    pub desktop_key: Option<String>,
    pub expires_at: String,
}

/// `POST /v1/relay/ticket`: a one-time, 30-second ticket for `GET /v1/relay/connect?ticket=…`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayTicket {
    pub ticket: String,
    pub expires_at: String,
}

impl Schema for RelayTicket {
    fn check(&mut self) -> bool {
        self.ticket.chars().count() >= 32 && is_timestamp(&self.expires_at)
    }
}

// ---- WebSocket frames ----------------------------------------------------------------------------

/// The relay's own approvals: one tool call, once (no "always" over this path).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    AllowOnce,
    Deny,
}

/// Frames a client sends (all strict: unknown keys are refused).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum ClientFrame {
    /// First frame on a connection: the versions it speaks (`[1]`).
    #[serde(rename = "hello")]
    Hello(Hello),
    /// Phone: start receiving for these pairings.
    #[serde(rename = "join")]
    Join(Join),
    /// To the other end of a pairing. `seq` is the sender's own counter, echoed in errors.
    #[serde(rename = "data")]
    Data(Data),
    /// Desktop: ask the phones on these pairings to approve one tool call (one sealed copy per
    /// pairing). `ref` comes back in `approval.created`.
    #[serde(rename = "approval.request")]
    ApprovalRequest(ApprovalRequest),
    /// Phone: answer an approval.
    #[serde(rename = "approval.answer")]
    ApprovalAnswer(ApprovalAnswer),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hello {
    pub v: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Join {
    pub pairings: Vec<String>,
}

/// `data`, both ways (the server's copy is not strict, the client's is).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Data {
    pub pairing: String,
    #[serde(deserialize_with = "js::int")]
    pub seq: i64,
    pub payload: String,
}

impl Data {
    fn ok(&self) -> bool {
        is_pairing_id(&self.pairing) && seq(self.seq) && is_ciphertext(&self.payload)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRequest {
    #[serde(rename = "ref")]
    pub reference: String,
    /// Seconds until it lapses, 10–120 (60 when left out).
    #[serde(default = "ttl_default", deserialize_with = "js::int")]
    pub ttl: i64,
    /// Pairing id → its sealed copy.
    pub payloads: StrMap,
}

fn ttl_default() -> i64 {
    60
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalAnswer {
    pub id: String,
    pub pairing: String,
    pub decision: ApprovalDecision,
    pub payload: String,
}

impl ApprovalAnswer {
    fn ok(&self) -> bool {
        is_approval_id(&self.id) && is_pairing_id(&self.pairing) && is_ciphertext(&self.payload)
    }
}

impl Schema for ClientFrame {
    fn check(&mut self) -> bool {
        match self {
            ClientFrame::Hello(h) => (1..=8).contains(&h.v.len()) && h.v.iter().all(|&v| v >= 1),
            ClientFrame::Join(j) => {
                (1..=50).contains(&j.pairings.len()) && j.pairings.iter().all(|p| is_pairing_id(p))
            }
            ClientFrame::Data(d) => d.ok(),
            ClientFrame::ApprovalRequest(r) => {
                between(&r.reference, 1, 64)
                    && (10..=120).contains(&r.ttl)
                    && r.payloads
                        .0
                        .iter()
                        .all(|(p, c)| is_pairing_id(p) && is_ciphertext(c))
            }
            ClientFrame::ApprovalAnswer(a) => a.ok(),
        }
    }
}

impl ClientFrame {
    /// `{"t":"hello","v":[1]}`
    pub fn hello() -> Self {
        ClientFrame::Hello(Hello {
            v: RELAY_VERSIONS.to_vec(),
        })
    }

    /// `{"t":"data","pairing":…,"seq":…,"payload":…}`
    pub fn data(pairing: impl Into<String>, seq: i64, payload: impl Into<String>) -> Self {
        ClientFrame::Data(Data {
            pairing: pairing.into(),
            seq,
            payload: payload.into(),
        })
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RelayRole {
    Desktop,
    Phone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayErrorCode {
    BadFrame,
    VersionUnsupported,
    /// A frame before `hello`.
    NotReady,
    /// Not your pairing, wrong role.
    Forbidden,
    PeerOffline,
    /// The receiver isn't keeping up; resend later.
    PeerBusy,
    RateLimited,
    ApprovalsOff,
    /// Answered already or lapsed.
    ApprovalClosed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalStatus {
    Allowed,
    Denied,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Welcome {
    #[serde(deserialize_with = "js::int")]
    pub v: i64,
    pub connection_id: String,
    pub role: RelayRole,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinedPairing {
    pub id: String,
    pub online: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Joined {
    pub pairings: Vec<JoinedPairing>,
}

/// `data` from the server (not strict).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataIn {
    pub pairing: String,
    #[serde(deserialize_with = "js::int")]
    pub seq: i64,
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Presence {
    pub pairing: String,
    pub online: bool,
}

/// A browser claimed a pending pairing; wait for its `pair.confirm` before trusting it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingClaimed {
    pub pairing: String,
    pub phone_name: String,
    pub phone_key: String,
}

/// A signed-in browser of the same user asks to pair (one-click pairing).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingRequest {
    pub pairing: String,
    pub phone_name: String,
    pub phone_key: String,
    /// This desktop's own name, as the account lists it.
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRef {
    pub pairing: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalCreated {
    #[serde(rename = "ref")]
    pub reference: String,
    pub id: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequestIn {
    pub id: String,
    pub pairing: String,
    pub expires_at: String,
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalAnswerIn {
    pub id: String,
    pub pairing: String,
    pub decision: ApprovalDecision,
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalClosed {
    pub id: String,
    pub status: ApprovalStatus,
}

/// What an `error` is about: the frame's `seq` or `ref`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ErrorRef {
    Seq(i64),
    Ref(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayError {
    pub code: RelayErrorCode,
    pub message: String,
    #[serde(
        default,
        rename = "ref",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "js::some"
    )]
    pub reference: Option<ErrorRef>,
}

/// Frames the server sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum ServerFrame {
    #[serde(rename = "welcome")]
    Welcome(Welcome),
    #[serde(rename = "joined")]
    Joined(Joined),
    #[serde(rename = "data")]
    Data(DataIn),
    /// The other end of a pairing came online or went away.
    #[serde(rename = "presence")]
    Presence(Presence),
    #[serde(rename = "pairing.claimed")]
    PairingClaimed(PairingClaimed),
    #[serde(rename = "pairing.request")]
    PairingRequest(PairingRequest),
    #[serde(rename = "pairing.revoked")]
    PairingRevoked(PairingRef),
    #[serde(rename = "approval.created")]
    ApprovalCreated(ApprovalCreated),
    #[serde(rename = "approval.request")]
    ApprovalRequest(ApprovalRequestIn),
    #[serde(rename = "approval.answer")]
    ApprovalAnswer(ApprovalAnswerIn),
    #[serde(rename = "approval.closed")]
    ApprovalClosed(ApprovalClosed),
    #[serde(rename = "error")]
    Error(RelayError),
}

impl Schema for ServerFrame {
    fn check(&mut self) -> bool {
        match self {
            ServerFrame::Welcome(_) => true,
            ServerFrame::Joined(j) => all(&j.pairings, usize::MAX, |p| is_pairing_id(&p.id)),
            ServerFrame::Data(d) => {
                is_pairing_id(&d.pairing) && seq(d.seq) && is_ciphertext(&d.payload)
            }
            ServerFrame::Presence(p) => is_pairing_id(&p.pairing),
            ServerFrame::PairingClaimed(c) => {
                is_pairing_id(&c.pairing) && name(&mut c.phone_name) && is_key(&c.phone_key)
            }
            ServerFrame::PairingRequest(r) => {
                is_pairing_id(&r.pairing)
                    && name(&mut r.phone_name)
                    && is_key(&r.phone_key)
                    && name(&mut r.device_name)
            }
            ServerFrame::PairingRevoked(r) => is_pairing_id(&r.pairing),
            ServerFrame::ApprovalCreated(c) => is_approval_id(&c.id) && is_timestamp(&c.expires_at),
            ServerFrame::ApprovalRequest(r) => {
                is_approval_id(&r.id)
                    && is_pairing_id(&r.pairing)
                    && is_timestamp(&r.expires_at)
                    && is_ciphertext(&r.payload)
            }
            ServerFrame::ApprovalAnswer(a) => {
                is_approval_id(&a.id) && is_pairing_id(&a.pairing) && is_ciphertext(&a.payload)
            }
            ServerFrame::ApprovalClosed(c) => is_approval_id(&c.id),
            ServerFrame::Error(e) => opt(&e.reference, |r| match r {
                ErrorRef::Seq(n) => seq(*n),
                ErrorRef::Ref(_) => true,
            }),
        }
    }
}

impl ServerFrame {
    /// A frame's JSON text, checked as the protocol's zod schema does; None for anything else.
    pub fn parse(text: &str) -> Option<Self> {
        crate::messages::parse(serde_json::from_str(text).ok()?)
    }
}

/// The `PairingConfirm` / `PairingQr` names of the protocol are the app messages'
/// `pair.confirm` and pairing link.
pub use crate::messages::{PairConfirm as PairingConfirm, PairingLink as PairingQr};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::tests::{D_P, P_P};
    use crate::messages::parse;
    use serde_json::json;

    #[test]
    fn client_frames_are_strict_and_written_as_the_server_reads_them() {
        assert_eq!(ClientFrame::hello().to_json(), r#"{"t":"hello","v":[1]}"#);
        assert_eq!(
            ClientFrame::data("pair_abcdefgh", 3, "AAAA").to_json(),
            r#"{"t":"data","pairing":"pair_abcdefgh","seq":3,"payload":"AAAA"}"#
        );
        let c = |v| parse::<ClientFrame>(v).is_some();
        assert!(c(json!({"t": "hello", "v": [1]})));
        assert!(!c(json!({"t": "hello", "v": [1], "x": 1})));
        assert!(!c(json!({"t": "hello", "v": []})));
        assert!(!c(
            json!({"t": "data", "pairing": "pair_short", "seq": 1, "payload": "AA"})
        ));
        assert!(!c(
            json!({"t": "data", "pairing": "pair_abcdefgh", "seq": -1, "payload": "AA"})
        ));
        assert!(!c(
            json!({"t": "data", "pairing": "pair_abcdefgh", "seq": 1, "payload": "A+"})
        ));
        let req = parse::<ClientFrame>(json!({
            "t": "approval.request", "ref": "r", "payloads": {"pair_abcdefgh": "AAAA"}
        }));
        match req {
            Some(ClientFrame::ApprovalRequest(r)) => assert_eq!(r.ttl, 60),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn server_frames() {
        let f = ServerFrame::parse(
            r#"{"t":"pairing.request","pairing":"pair_abcdefgh","phoneName":" Phone ","phoneKey":"P","deviceName":"pc"}"#
                .replace("\"P\"", &format!("\"{P_P}\""))
                .as_str(),
        );
        match f {
            Some(ServerFrame::PairingRequest(r)) => assert_eq!(r.phone_name, "Phone"),
            other => panic!("{other:?}"),
        }
        assert!(ServerFrame::parse(
            r#"{"t":"presence","pairing":"pair_abcdefgh","online":true,"extra":1}"#
        )
        .is_some());
        assert!(ServerFrame::parse(r#"{"t":"presence","pairing":"nope","online":true}"#).is_none());
        let e = ServerFrame::parse(r#"{"t":"error","code":"peer_offline","message":"x","ref":7}"#);
        assert_eq!(
            e,
            Some(ServerFrame::Error(RelayError {
                code: RelayErrorCode::PeerOffline,
                message: "x".into(),
                reference: Some(ErrorRef::Seq(7)),
            }))
        );
        assert!(ServerFrame::parse(r#"{"t":"error","code":"what","message":"x"}"#).is_none());
        assert!(
            ServerFrame::parse(r#"{"t":"welcome","v":1,"connectionId":"c","role":"desktop"}"#)
                .is_some()
        );
    }

    #[test]
    fn pairings_and_tickets() {
        let p = json!({
            "id": "pair_abcdefgh", "deviceId": "dev_abcdefgh", "deviceName": "pc",
            "status": "active", "phoneName": "Phone", "phoneKey": D_P,
            "createdAt": "2026-12-12T10:00:00.000Z", "expiresAt": "2026-12-12T10:10:00Z",
            "claimedAt": null, "lastUsedAt": null
        });
        assert!(parse::<Pairing>(p.clone()).is_some());
        let mut no_claim = p.clone();
        no_claim.as_object_mut().unwrap().remove("claimedAt");
        assert!(parse::<Pairing>(no_claim).is_none());
        assert!(parse::<CreatePairingResponse>(json!({"pairing": p, "code": P_P})).is_some());
        assert!(parse::<RelayTicket>(
            json!({"ticket": "x".repeat(32), "expiresAt": "2026-12-12T10:00:30Z"})
        )
        .is_some());
        assert!(parse::<RelayTicket>(
            json!({"ticket": "short", "expiresAt": "2026-12-12T10:00:30Z"})
        )
        .is_none());
        assert!(is_timestamp("2026-12-12T10:00Z"));
        assert!(!is_timestamp("2026-12-12T10:00:00+01:00"));
        assert!(!is_timestamp("2026-13-12T10:00:00Z"));
        assert!(!is_timestamp("2026-12-12T10:00:00.Z"));
        assert_eq!(
            serde_json::to_string(&PairingRequestKeyBody {
                desktop_key: D_P.into()
            })
            .unwrap(),
            format!(r#"{{"desktopKey":"{D_P}"}}"#)
        );
    }
}
