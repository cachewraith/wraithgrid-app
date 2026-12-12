//! End-to-end encryption for the relay (port of src/shared/relay/crypto.ts; spec:
//! wraithgrid-protocol docs/RELAY-APP.md). Byte-identical with the TS: the vectors in the tests
//! are the ones tests/unit/relay-crypto.test.ts pins.
//!
//! Keys: one X25519 pair per side per pairing. Each direction has its own key:
//!   k = HKDF-SHA256(ikm = X25519(mine, theirs), salt = utf8(pairingId), info = utf8(LABEL + dir), 32)
//! with dir `d2p` (desktop → paired peer, the web app) or `p2d`. A message is XChaCha20-Poly1305
//! with a random 24-byte nonce and the pairing id as associated data; on the wire:
//! base64url(nonce ‖ sealed).

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};

use crate::js;

pub const LABEL: &str = "wraithgrid-relay-v1 ";

/// 64 KiB of sealed bytes is the server's limit per frame (protocol `Ciphertext`).
pub const SEALED_MAX: usize = 65_536;
pub const NONCE: usize = 24;
pub const TAG: usize = 16;
/// The most plaintext one frame carries.
pub const PLAINTEXT_MAX: usize = SEALED_MAX - NONCE - TAG;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Desktop → paired peer (the web app).
    D2p,
    /// Paired peer → desktop.
    P2d,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Direction::D2p => "d2p",
            Direction::P2d => "p2d",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Desktop,
    Web,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptoError {
    /// A key that isn't 32 bytes of base64url.
    BadKey,
    /// The shared secret is all zeros (a low-order peer key).
    BadPeerKey,
    /// Over PLAINTEXT_MAX bytes of UTF-8.
    TooBig,
    /// The OS gave no random bytes.
    Random,
}

impl std::fmt::Display for CryptoError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            CryptoError::BadKey => "bad key",
            CryptoError::BadPeerKey => "bad peer key",
            CryptoError::TooBig => "message too big for one frame",
            CryptoError::Random => "no random bytes",
        })
    }
}

impl std::error::Error for CryptoError {}

/// base64url without padding (`toB64u`).
pub fn to_b64u(bytes: &[u8]) -> String {
    js::b64u(bytes)
}

/// `fromB64u`: strict base64url charset, then `atob`'s rules.
pub fn from_b64u(text: &str) -> Option<Vec<u8>> {
    if !js::is_b64u(text) {
        return None;
    }
    js::from_b64u(text)
}

fn key32(text: &str) -> Result<[u8; 32], CryptoError> {
    from_b64u(text)
        .and_then(|b| <[u8; 32]>::try_from(b.as_slice()).ok())
        .ok_or(CryptoError::BadKey)
}

fn random<const N: usize>() -> Result<[u8; N], CryptoError> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out).map_err(|_| CryptoError::Random)?;
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPair {
    /// base64url, 32 bytes. Never leaves this device.
    pub secret_key: String,
    /// base64url, 32 bytes.
    pub public_key: String,
}

/// A fresh pair. The secret is the 32 random bytes as drawn (clamped when used), as noble's
/// `x25519.keygen()` keeps it.
pub fn new_key_pair() -> Result<KeyPair, CryptoError> {
    let secret = random::<32>()?;
    let public = PublicKey::from(&StaticSecret::from(secret));
    Ok(KeyPair {
        secret_key: to_b64u(&secret),
        public_key: to_b64u(public.as_bytes()),
    })
}

pub fn public_key_of(secret_key: &str) -> Result<String, CryptoError> {
    let secret = StaticSecret::from(key32(secret_key)?);
    Ok(to_b64u(PublicKey::from(&secret).as_bytes()))
}

/// The key for one direction of one pairing. Fails on a bad (e.g. low-order) peer key.
pub fn direction_key(
    my_secret: &str,
    their_public: &str,
    pairing_id: &str,
    dir: Direction,
) -> Result<[u8; 32], CryptoError> {
    let secret = StaticSecret::from(key32(my_secret)?);
    let shared = secret.diffie_hellman(&PublicKey::from(key32(their_public)?));
    if shared.as_bytes().iter().all(|&b| b == 0) {
        return Err(CryptoError::BadPeerKey);
    }
    let mut okm = [0u8; 32];
    let info = format!("{LABEL}{}", dir.as_str());
    Hkdf::<Sha256>::new(Some(pairing_id.as_bytes()), shared.as_bytes())
        .expand(info.as_bytes(), &mut okm)
        .map_err(|_| CryptoError::BadKey)?;
    Ok(okm)
}

/// Seals a UTF-8 string with a fresh random nonce.
pub fn seal(key: &[u8; 32], pairing_id: &str, plaintext: &str) -> Result<String, CryptoError> {
    seal_with_nonce(key, pairing_id, plaintext, &random::<NONCE>()?)
}

/// `seal` with a given nonce: for test vectors only (a nonce must never repeat under a key).
pub fn seal_with_nonce(
    key: &[u8; 32],
    pairing_id: &str,
    plaintext: &str,
    nonce: &[u8; NONCE],
) -> Result<String, CryptoError> {
    let pt = plaintext.as_bytes();
    if pt.len() > PLAINTEXT_MAX {
        return Err(CryptoError::TooBig);
    }
    let cipher = XChaCha20Poly1305::new(key.into());
    let ct = cipher
        .encrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: pt,
                aad: pairing_id.as_bytes(),
            },
        )
        .map_err(|_| CryptoError::TooBig)?;
    let mut out = Vec::with_capacity(NONCE + ct.len());
    out.extend_from_slice(nonce);
    out.extend_from_slice(&ct);
    Ok(to_b64u(&out))
}

/// Opens a sealed frame; None when it isn't ours, was changed on the way, or isn't UTF-8.
pub fn open(key: &[u8; 32], pairing_id: &str, sealed: &str) -> Option<String> {
    let raw = from_b64u(sealed)?;
    if raw.len() < NONCE + TAG {
        return None;
    }
    let (nonce, ct) = raw.split_at(NONCE);
    let nonce = XNonce::try_from(nonce).ok()?;
    let pt = XChaCha20Poly1305::new(key.into())
        .decrypt(
            &nonce,
            Payload {
                msg: ct,
                aad: pairing_id.as_bytes(),
            },
        )
        .ok()?;
    // TextDecoder('utf-8', { fatal: true }): invalid UTF-8 fails; a leading BOM is dropped.
    let text = String::from_utf8(pt).ok()?;
    Some(match text.strip_prefix('\u{FEFF}') {
        Some(rest) => rest.to_owned(),
        None => text,
    })
}

/// The 6-digit code one-click pairing shows on both screens, from the pairing id and both public
/// keys, so the two match only if the server passed both keys on unchanged:
///   n = big-endian u32 of SHA-256(utf8("wraithgrid-pair-code-v1|" + id + "|" + desktop + "|" + web))[0..4]
///   code = n mod 1 000 000, six digits, shown as "123 456"
pub fn pairing_code(pairing_id: &str, desktop_key: &str, web_key: &str) -> String {
    let h = Sha256::digest(
        format!("wraithgrid-pair-code-v1|{pairing_id}|{desktop_key}|{web_key}").as_bytes(),
    );
    let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 1_000_000;
    let six = format!("{n:06}");
    format!("{} {}", &six[..3], &six[3..])
}

/// Both directions' keys for one side of a pairing.
#[derive(Clone, PartialEq, Eq)]
pub struct Channel {
    pub pairing_id: String,
    pub send: [u8; 32],
    pub receive: [u8; 32],
}

impl std::fmt::Debug for Channel {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Channel")
            .field("pairing_id", &self.pairing_id)
            .finish_non_exhaustive()
    }
}

/// The desktop sends `d2p` and receives `p2d`; the web app the other way round.
pub fn channel(
    role: Role,
    my_secret: &str,
    their_public: &str,
    pairing_id: &str,
) -> Result<Channel, CryptoError> {
    let (out, back) = match role {
        Role::Desktop => (Direction::D2p, Direction::P2d),
        Role::Web => (Direction::P2d, Direction::D2p),
    };
    Ok(Channel {
        pairing_id: pairing_id.to_owned(),
        send: direction_key(my_secret, their_public, pairing_id, out)?,
        receive: direction_key(my_secret, their_public, pairing_id, back)?,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The vectors of tests/unit/relay-crypto.test.ts and RELAY-APP.md.
    pub const D_S: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE";
    pub const P_S: &str = "AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI";
    pub const D_P: &str = "pOCSkrZRwni5dyxWn1-puxPZBrRqtoyd-dwrRAn4ogk";
    pub const P_P: &str = "zo060cy2M-x7cMF4FKXHbs0CloUFDTRHRboFhw5YfVk";
    const D2P: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH5ej3_eMRdAzo6SHQVwanVNc0H4AKnYpXSQ";
    const P2D: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHZS982Wnk5FTxgDLpqZ7ZXWptOzKS07evJE4Bohk";
    pub const PAIR: &str = "pair_vector";

    pub fn desktop() -> Channel {
        channel(Role::Desktop, D_S, P_P, PAIR).unwrap()
    }
    pub fn web() -> Channel {
        channel(Role::Web, P_S, D_P, PAIR).unwrap()
    }

    #[test]
    fn matches_the_fixed_vectors() {
        assert_eq!(public_key_of(D_S).unwrap(), D_P);
        assert_eq!(public_key_of(P_S).unwrap(), P_P);
        let nonce = [7u8; NONCE];
        let d = desktop();
        assert_eq!(
            seal_with_nonce(&d.send, PAIR, "hello web", &nonce).unwrap(),
            D2P
        );
        assert_eq!(
            seal_with_nonce(&d.receive, PAIR, "hello desktop", &nonce).unwrap(),
            P2D
        );
        // The web side opens what the desktop sealed, and the other way round.
        let p = web();
        assert_eq!(open(&p.receive, PAIR, D2P).as_deref(), Some("hello web"));
        assert_eq!(
            open(&d.receive, PAIR, P2D).as_deref(),
            Some("hello desktop")
        );
        assert_eq!(p.send, d.receive);
        assert_eq!(p.receive, d.send);
    }

    #[test]
    fn pairing_code_vector() {
        assert_eq!(pairing_code(PAIR, D_P, P_P), "369 759");
        assert_ne!(pairing_code(PAIR, P_P, D_P), "369 759");
        let other = pairing_code("pair_other", D_P, P_P);
        assert_eq!(other.len(), 7);
        assert!(other.chars().enumerate().all(|(i, c)| if i == 3 {
            c == ' '
        } else {
            c.is_ascii_digit()
        }));
    }

    #[test]
    fn refuses_a_changed_frame_another_pairing_the_wrong_direction() {
        let d = desktop();
        let p = web();
        let sealed = seal(&d.send, PAIR, "hi").unwrap();
        let mut raw = from_b64u(&sealed).unwrap();
        *raw.last_mut().unwrap() ^= 1;
        assert_eq!(open(&p.receive, PAIR, &to_b64u(&raw)), None);
        assert_eq!(open(&p.receive, "pair_other", &sealed), None);
        // A desktop frame reflected back to the desktop doesn't open.
        assert_eq!(open(&d.receive, PAIR, &sealed), None);
        assert_eq!(open(&p.receive, PAIR, "not base64!"), None);
        assert_eq!(open(&p.receive, PAIR, "AAAA"), None);
        assert_eq!(open(&p.receive, PAIR, "AAAAA"), None);
        assert_eq!(open(&p.receive, PAIR, &sealed).as_deref(), Some("hi"));
    }

    #[test]
    fn fresh_keys_low_order_peer_and_oversized_messages() {
        let a = new_key_pair().unwrap();
        assert_eq!(a.public_key.len(), 43);
        assert!(js::is_b64u(&a.public_key));
        assert_eq!(public_key_of(&a.secret_key).unwrap(), a.public_key);
        assert_eq!(
            direction_key(&a.secret_key, &to_b64u(&[0u8; 32]), PAIR, Direction::D2p),
            Err(CryptoError::BadPeerKey)
        );
        assert_eq!(
            direction_key(&a.secret_key, "short", PAIR, Direction::D2p),
            Err(CryptoError::BadKey)
        );
        let d = desktop();
        assert_eq!(
            seal(&d.send, PAIR, &"x".repeat(PLAINTEXT_MAX + 1)),
            Err(CryptoError::TooBig)
        );
        let max = seal(&d.send, PAIR, &"x".repeat(PLAINTEXT_MAX)).unwrap();
        assert_eq!(from_b64u(&max).unwrap().len(), SEALED_MAX);
    }

    #[test]
    fn open_rejects_bad_utf8_and_drops_a_bom() {
        let d = desktop();
        let p = web();
        // Seal raw bytes that aren't UTF-8 (0xff) by hand.
        let cipher = XChaCha20Poly1305::new((&d.send).into());
        let nonce = [9u8; NONCE];
        let ct = cipher
            .encrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: &[0xff],
                    aad: PAIR.as_bytes(),
                },
            )
            .unwrap();
        let sealed = to_b64u(&[&nonce[..], &ct].concat());
        assert_eq!(open(&p.receive, PAIR, &sealed), None);
        let bom = seal(&d.send, PAIR, "\u{FEFF}{}").unwrap();
        assert_eq!(open(&p.receive, PAIR, &bom).as_deref(), Some("{}"));
    }
}
