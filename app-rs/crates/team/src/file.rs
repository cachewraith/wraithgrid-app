//! The boards on disk: `<userData>/team/<project id>.json`, one per project, the latest run. So
//! the page still says what was done after a restart; the run itself ends with the app, since
//! its agents do.

use std::collections::BTreeMap;
use std::path::Path;

use wraithgrid_core::config::is_id;
use wraithgrid_core::store::write_file_atomic;

use crate::board::Board;

pub fn save(dir: &Path, project: &str, board: &Board) -> std::io::Result<()> {
    if !is_id(project) {
        return Err(std::io::Error::other("not a project id"));
    }
    std::fs::create_dir_all(dir)?;
    let text = serde_json::to_string(board)?;
    write_file_atomic(&dir.join(format!("{project}.json")), &text)
}

/// Every project's board, runs the last quit cut off ended. Files that don't read are skipped.
pub fn load_all(dir: &Path) -> BTreeMap<String, Board> {
    let Ok(files) = std::fs::read_dir(dir) else {
        return BTreeMap::new();
    };
    files
        .filter_map(|f| {
            let path = f.ok()?.path();
            let id = path.file_name()?.to_str()?.strip_suffix(".json")?;
            let id = Some(id).filter(|id| is_id(id))?.to_string();
            let mut board: Board =
                serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            board.cut_off();
            Some((id, board))
        })
        .collect()
}
