//! Prints a version's section of docs/WHATS-NEW.md as a GitHub release body, so the release
//! page says what the app's About says (its New/Fix tables become About's cards). Exits 1 when
//! the file has no section for it (then use GitHub's generated notes). From the repo root:
//!   cargo run -q --manifest-path app-rs/Cargo.toml -p wraithgrid-core --bin release-notes -- v2.17.0 > notes.md
//! An optional second argument reads another WHATS-NEW.md.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let tag = args.next().unwrap_or_default();
    let file = args.next().map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/WHATS-NEW.md")
    });
    let md = match std::fs::read_to_string(&file) {
        Ok(md) => md,
        Err(e) => {
            eprintln!("can't read {}: {e}", file.display());
            return ExitCode::FAILURE;
        }
    };
    let version = tag.strip_prefix('v').unwrap_or(&tag);
    let Some(body) = wraithgrid_core::release_notes::release_body(&md, &tag) else {
        eprintln!("docs/WHATS-NEW.md has no section for {version}");
        return ExitCode::FAILURE;
    };
    let mut out = std::io::stdout().lock();
    if out
        .write_all(body.as_bytes())
        .and_then(|()| out.flush())
        .is_err()
    {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
