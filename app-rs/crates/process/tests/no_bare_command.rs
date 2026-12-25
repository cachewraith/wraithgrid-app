//! Guard for #269: a program started with a bare `Command::new` flashes a console window on
//! Windows. Use `wraithgrid_process::background`, or list the site below and say why.

use std::path::Path;

/// (file under `crates/`, text of the line).
const ALLOWED: &[(&str, &str)] = &[
    // The helper itself.
    ("process/src/lib.rs", "Command::new(program)"),
    // These set CREATE_NO_WINDOW themselves.
    ("app/src/sounds.rs", "Command::new(program)"),
    ("app/src/speech.rs", "Command::new(cmd.program)"),
    ("chat/src/session.rs", "Command::new(&launch.program)"),
    ("core/src/preview.rs", "Command::new(file)"),
    ("git/src/runner.rs", "Command::new(&self.program)"),
    ("mods/src/mods.rs", "Command::new(&program)"),
    ("remote/src/ssh.rs", "Command::new(program)"),
    // The pty host: detached, with its own flags.
    ("core/src/host/start.rs", "Command::new(bin)"),
    // macOS or Linux only.
    ("app/src/shell/drawer.rs", "Command::new(\"ps\")"),
    ("chat/src/tree.rs", "Command::new(\"/bin/ps\")"),
    ("core/src/update_mac.rs", "Command::new(program)"),
    ("app/src/shell.rs", "Command::new(sh)"),
    // The installer and the relaunched app: they outlive this process.
    ("app/src/shell.rs", "Command::new(cmd)"),
    ("app/src/shell.rs", "Command::new(app)"),
];

fn scan(dir: &Path, root: &Path, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).expect("source folder") {
        let path = entry.expect("source entry").path();
        if path.is_dir() {
            scan(&path, root, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let name = path
                .strip_prefix(root)
                .expect("under crates/")
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let text = std::fs::read_to_string(&path).expect("source file");
            for (n, line) in bare_commands(&text) {
                if !ALLOWED
                    .iter()
                    .any(|(file, part)| *file == name && line.contains(part))
                {
                    found.push(format!("{name}:{n}: {}", line.trim()));
                }
            }
        }
    }
}

/// The lines (from 1) that call `Command::new`, up to the file's test module.
fn bare_commands(text: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = text.lines().collect();
    let end = lines
        .windows(2)
        .position(|w| w[0].trim() == "#[cfg(test)]" && w[1].starts_with("mod "))
        .unwrap_or(lines.len());
    lines[..end]
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.trim_start().starts_with("//"))
        .filter(|(_, l)| {
            // Not `WireCommand::new` and the like.
            l.match_indices("Command::new(")
                .any(|(i, _)| !l[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_'))
        })
        .map(|(i, l)| (i + 1, *l))
        .collect()
}

#[test]
fn every_background_program_is_started_without_a_console() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root).expect("crates/") {
        let src = entry.expect("crate").path().join("src");
        if src.is_dir() {
            scan(&src, root, &mut found);
        }
    }
    assert!(
        found.is_empty(),
        "use wraithgrid_process::background (or allow the site, with why): {found:#?}"
    );
}

#[test]
fn the_scan_finds_a_bare_command_outside_tests_and_comments() {
    let text = "// Command::new(a)\nlet c = std::process::Command::new(\"git\");\n\
                WireCommand::new(x);\n#[cfg(test)]\nmod tests {\n    Command::new(b);\n}\n";
    assert_eq!(
        bare_commands(text),
        [(2, "let c = std::process::Command::new(\"git\");")]
    );
}
