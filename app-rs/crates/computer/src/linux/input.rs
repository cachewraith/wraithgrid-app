//! What pointer and keyboard input need from the X server: which key gives which character, and
//! which devices are XTEST's, a program's rather than the user's.

use x11rb::connection::Connection as _;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

fn lost<E: std::fmt::Display>(e: E) -> String {
    format!("The X display went away ({e}).")
}

/// The keyboard's layout: per key, its characters plain and with Shift, for two layouts.
pub struct Keyboard {
    min: u8,
    per: usize,
    syms: Vec<u32>,
}

impl Keyboard {
    pub fn read(conn: &RustConnection) -> Result<Keyboard, String> {
        let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let r = conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(lost)?
            .reply()
            .map_err(lost)?;
        Ok(Keyboard {
            min,
            per: r.keysyms_per_keycode as usize,
            syms: r.keysyms,
        })
    }

    /// The key for a character in the layout in use, and whether with Shift.
    pub fn find(&self, sym: u32, group: usize) -> Option<(u8, bool)> {
        if self.per == 0 || group > 1 {
            return None;
        }
        // A key the second layout leaves out keeps the first one's (Enter, arrows).
        let at = |key: &[u32], level: usize| {
            let own = key.get(group * 2 + level).copied().unwrap_or(0);
            let bare = (0..2).all(|l| key.get(group * 2 + l).copied().unwrap_or(0) == 0);
            if bare {
                key.get(level).copied().unwrap_or(0)
            } else {
                own
            }
        };
        [0, 1].into_iter().find_map(|level| {
            self.syms
                .chunks(self.per)
                .position(|key| at(key, level) == sym)
                .map(|i| (self.min + i as u8, level == 1))
        })
    }
}

/// XTEST's devices.
pub fn devices(conn: &RustConnection) -> Result<Vec<u16>, String> {
    let r = conn
        .xinput_xi_query_device(xinput::Device::ALL)
        .map_err(lost)?
        .reply()
        .map_err(lost)?;
    Ok(r.infos
        .iter()
        .filter(|d| String::from_utf8_lossy(&d.name).contains("XTEST"))
        .map(|d| d.deviceid)
        .collect())
}

/// Hears (or stops hearing) every key, button and move, whoever they go to.
pub fn raw_mask(conn: &RustConnection, root: xproto::Window, on: bool) -> Result<(), String> {
    use xinput::XIEventMask as M;
    let raw = M::RAW_KEY_PRESS | M::RAW_BUTTON_PRESS | M::RAW_MOTION;
    // Hierarchy changes are told for all devices only, the raw events for the masters.
    let (raw, all) = if on {
        (raw, M::HIERARCHY)
    } else {
        (M::from(0u32), M::from(0u32))
    };
    let mask = |deviceid: xinput::Device, m| xinput::EventMask {
        deviceid: deviceid.into(),
        mask: vec![m],
    };
    conn.xinput_xi_select_events(
        root,
        &[
            mask(xinput::Device::ALL_MASTER, raw),
            mask(xinput::Device::ALL, all),
        ],
    )
    .map_err(lost)?
    .check()
    .map_err(|_| "This X server doesn't tell when you use the mouse.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_find_their_key_in_the_layout_in_use() {
        let k = Keyboard {
            min: 8,
            per: 4,
            // a A | Khmer; Enter in both; 1 !
            syms: vec![
                0x61,
                0x41,
                0x0100_17B6,
                0x0100_17B7,
                0xff0d,
                0,
                0,
                0,
                0x31,
                0x21,
                0x31,
                0x21,
            ],
        };
        assert_eq!(k.find(0x61, 0), Some((8, false)));
        assert_eq!(k.find(0x41, 0), Some((8, true)));
        assert_eq!(k.find(0x61, 1), None);
        assert_eq!(k.find(0x0100_17B7, 1), Some((8, true)));
        assert_eq!(k.find(0xff0d, 1), Some((9, false)));
        assert_eq!(k.find(0x7a, 0), None);
        assert_eq!(k.find(0x61, 2), None);
    }
}
