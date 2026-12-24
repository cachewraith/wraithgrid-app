//! What ties a tool call to the pane it comes from (#281). Pane ids are printed by `wraithgrid
//! list` and guessable, so each pane's processes also get a key in their environment:
//! HMAC-SHA256 of the pane's id under a secret kept in the user-data folder. Derived, not
//! stored: a terminal pane outlives the window, and its key still fits the next one. A chat
//! continued under another account in a new pane gets that pane's own.

use std::io;
use std::path::Path;

use sha2::{Digest, Sha256};

const FILE: &str = "agent-tools.key";

/// This user-data folder's secret, made on first use (readable by the user only).
pub fn secret(user_data: &Path) -> io::Result<[u8; 32]> {
    let file = user_data.join(FILE);
    if let Some(s) = read(&file) {
        return Ok(s);
    }
    let mut s = [0u8; 32];
    getrandom::fill(&mut s).map_err(|e| io::Error::other(e.to_string()))?;
    std::fs::create_dir_all(user_data)?;
    crate::store::write_file_atomic(&file, &hex(&s))?;
    Ok(s)
}

fn read(file: &Path) -> Option<[u8; 32]> {
    let text = std::fs::read_to_string(file).ok()?;
    let text = text.trim();
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut s = [0u8; 32];
    for (i, b) in s.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(s)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// HMAC-SHA256 for a key of at most one block (RFC 2104).
fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
    let pad = |x: u8| -> [u8; 64] {
        let mut p = [x; 64];
        for (p, k) in p.iter_mut().zip(key) {
            *p ^= k;
        }
        p
    };
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

/// The key the pane's processes carry in `WRAITHGRID_TOOL_KEY`.
pub fn pane_key(secret: &[u8; 32], pane_id: &str) -> String {
    hex(&hmac(secret, format!("pane\0{pane_id}").as_bytes()))
}

/// Whether `given` is that pane's key (compared in constant time).
pub fn fits(secret: &[u8; 32], pane_id: &str, given: &str) -> bool {
    let want = pane_key(secret, pane_id);
    want.len() == given.len()
        && want
            .bytes()
            .zip(given.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hmac_is_the_standard_one() {
        // RFC 4231, test case 2.
        assert_eq!(
            hex(&hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn a_key_fits_only_its_own_pane() {
        let s = [7u8; 32];
        let k = pane_key(&s, "p-1");
        assert!(fits(&s, "p-1", &k));
        assert!(!fits(&s, "p-2", &k));
        assert!(!fits(&s, "p-1-side", &k));
        assert!(!fits(&s, "p-1", "p-1"));
        assert!(!fits(&s, "p-1", ""));
        assert!(!fits(&[8u8; 32], "p-1", &k));
    }

    #[test]
    fn the_secret_is_made_once_and_only_the_user_reads_it() {
        let dir = std::env::temp_dir().join(format!("wg-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = secret(&dir).unwrap();
        assert_eq!(secret(&dir).unwrap(), a);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(FILE)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
        // A damaged file is replaced: old keys stop working, nothing else.
        std::fs::write(dir.join(FILE), "short").unwrap();
        assert_ne!(secret(&dir).unwrap(), a);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
