//! Short random ids that satisfy the config schema's id pattern (`src/renderer/lib/ids.ts`):
//! `<prefix>-<10 hex chars>`, like `p-3f9a0c12bd`.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

pub fn new_id(prefix: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut h = RandomState::new().build_hasher();
    h.write_u64(COUNTER.fetch_add(1, Ordering::Relaxed));
    h.write_u128(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
    );
    format!("{prefix}-{:010x}", h.finish() & 0xff_ffff_ffff)
}

/// A random UUID (version 4), as `claude --session-id` wants one. None without random numbers.
pub fn uuid() -> Option<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).ok()?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn uuids_are_version_4() {
        let a = super::uuid().unwrap();
        let parts: Vec<usize> = a.split('-').map(str::len).collect();
        assert_eq!(parts, [8, 4, 4, 4, 12]);
        assert_eq!(&a[14..15], "4");
        assert!("89ab".contains(&a[19..20]));
        assert_ne!(Some(a), super::uuid());
    }

    #[test]
    fn ids_are_valid_and_distinct() {
        let a = super::new_id("p");
        assert!(crate::config::is_id(&a) && a.len() == 12 && a.starts_with("p-"));
        assert_ne!(a, super::new_id("p"));
    }
}
