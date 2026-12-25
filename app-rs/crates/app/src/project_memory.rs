//! The app's door to project memory (`wraithgrid_core::memory`): load and save a folder's
//! notes in this user-data dir, and a generation every save bumps, so chats and the project
//! page see a change made elsewhere without reading the file every frame.

use std::sync::atomic::{AtomicU64, Ordering};
use wraithgrid_i18n::t;

use wraithgrid_core::memory::{self, ProjectMemory};
use wraithgrid_core::paths::{current_user_data_dir, home_dir};

static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Bumped by every save: a view that saw an older one reads again.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

fn home() -> String {
    home_dir().to_string_lossy().into_owned()
}

/// A folder's memory (empty when it has none).
pub fn load(folder: &str) -> ProjectMemory {
    memory::load(&current_user_data_dir(), folder, &home())
}

/// Saves a folder's memory; the error is a sentence for the UI.
pub fn save(m: &ProjectMemory) -> Result<(), String> {
    let r = memory::save(&current_user_data_dir(), m, &home())
        .map_err(|e| t!("Could not save memory: {e}", e = e));
    GENERATION.fetch_add(1, Ordering::Relaxed);
    r
}

/// Loads, changes and saves a folder's memory in one go.
pub fn change<R>(
    folder: &str,
    f: impl FnOnce(&mut ProjectMemory) -> Result<R, String>,
) -> Result<R, String> {
    let mut m = load(folder);
    let r = f(&mut m)?;
    save(&m)?;
    Ok(r)
}

/// The block a new chat starts with and, for claude, the file holding it; None when the
/// folder has no notes or Settings → Chat turned memory off.
pub fn for_start(folder: &str, on: bool) -> (Option<String>, Option<String>) {
    if !on {
        return (None, None);
    }
    let m = load(folder);
    let Some(block) = m.prompt_block() else {
        return (None, None);
    };
    let file = memory::write_prompt_file(&current_user_data_dir(), &m, &home())
        .ok()
        .flatten()
        .map(|p| p.to_string_lossy().into_owned());
    (Some(block), file)
}

/// Today, `YYYY-MM-DD`, for a new note.
pub fn today() -> String {
    wraithgrid_usage::model::day_key(wraithgrid_usage::now_ms())
}
