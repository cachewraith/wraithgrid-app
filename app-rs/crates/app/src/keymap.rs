//! The saved keymap as plain chords, for the views that show or match them.
use wraithgrid_core::config::ShortcutSetting;
use wraithgrid_core::shortcuts::{keymap, Binding, Entry};
use wraithgrid_core::types::ShortcutId;

pub const MAC: bool = cfg!(target_os = "macos");

/// Every command with its entry (chord + where it applies), overrides applied.
pub fn entries(saved: &[(ShortcutId, ShortcutSetting)]) -> Vec<(ShortcutId, Entry)> {
    keymap(saved, MAC)
}

/// Every command that has a chord, with it.
pub fn bindings(saved: &[(ShortcutId, ShortcutSetting)]) -> Vec<(ShortcutId, Binding)> {
    entries(saved)
        .into_iter()
        .filter_map(|(id, e)| e.chord.map(|c| (id, c)))
        .collect()
}
