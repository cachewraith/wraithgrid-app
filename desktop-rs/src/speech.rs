//! Read aloud's fallback (`voice:speak`, src/renderer/lib/speech-player.ts): when the webview
//! has no voice of its own, the computer's speech command says the text. Linux: spd-say
//! (speech-dispatcher), then espeak-ng; macOS: say; Windows: PowerShell's System.Speech. The
//! text always goes as one argv item or on stdin, never into a script or a shell line. One
//! speaks at a time: a new read or Stop kills the one before.

use std::io::Write;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The most text one read speaks (`SPEAK_TEXT_MAX` in ipc-contract.ts).
pub const TEXT_MAX: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    Mac,
    Windows,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

/// One way to speak: the program, its argv and what goes to its stdin.
#[derive(Debug, PartialEq, Eq)]
pub struct SpeakCmd {
    pub program: &'static str,
    pub args: Vec<String>,
    pub stdin: Option<String>,
}

/// Fixed: reads the text from stdin as UTF-8 and speaks it. Nothing is ever put into it.
const WINDOWS_SCRIPT: &str = "[Console]::InputEncoding = [System.Text.Encoding]::UTF8; \
Add-Type -AssemblyName System.Speech; \
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
$s.Speak([Console]::In.ReadToEnd())";

/// The text as it may be spoken: control characters (NUL included) dropped, at most TEXT_MAX
/// chars.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .take(TEXT_MAX)
        .collect()
}

/// The commands to try, in order, for `text` (already `clean`).
pub fn commands(os: Os, text: &str) -> Vec<SpeakCmd> {
    match os {
        Os::Linux => vec![
            // `--` ends the options: a reply starting with `-` is still text.
            SpeakCmd {
                program: "spd-say",
                args: vec!["--wait".into(), "--".into(), text.into()],
                stdin: None,
            },
            SpeakCmd {
                program: "espeak-ng",
                args: vec!["--stdin".into()],
                stdin: Some(text.into()),
            },
        ],
        // With no text in its arguments, say reads stdin.
        Os::Mac => vec![SpeakCmd {
            program: "say",
            args: vec![],
            stdin: Some(text.into()),
        }],
        Os::Windows => vec![SpeakCmd {
            program: "powershell.exe",
            args: vec![
                "-NoLogo".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                WINDOWS_SCRIPT.into(),
            ],
            stdin: Some(text.into()),
        }],
    }
}

/// What stops speech-dispatcher's queue: killing spd-say alone may leave it talking.
pub fn cancel_command(program: &str) -> Option<SpeakCmd> {
    (program == "spd-say").then(|| SpeakCmd {
        program: "spd-say",
        args: vec!["--cancel".into()],
        stdin: None,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum SpeakError {
    /// None of the commands is on this computer.
    Unavailable,
    Failed(String),
}

struct Speaking {
    child: Mutex<Child>,
    program: &'static str,
    stopped: AtomicBool,
}

impl Speaking {
    fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let _ = self.child.lock().unwrap().kill();
        if let Some(cmd) = cancel_command(self.program) {
            if let Ok(mut c) = build(&cmd).spawn() {
                std::thread::spawn(move || {
                    let _ = c.wait();
                });
            }
        }
    }
}

fn build(cmd: &SpeakCmd) -> Command {
    let mut c = Command::new(cmd.program);
    c.args(&cmd.args)
        .stdin(if cmd.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// The one read going on, if any, and a count of reads so a newer one wins a race.
#[derive(Default)]
pub struct Speaker {
    current: Mutex<(u64, Option<Arc<Speaking>>)>,
}

impl Speaker {
    /// Stops what is being said, if anything.
    pub fn stop(&self) {
        let mut cur = self.current.lock().unwrap();
        cur.0 += 1;
        if let Some(s) = cur.1.take() {
            s.stop();
        }
    }

    /// Says `text` and returns once it was said (false) or stopped (true). Blocking.
    pub fn speak(&self, os: Os, text: &str) -> Result<bool, SpeakError> {
        self.run(commands(os, &clean(text)))
    }

    /// The first of `cmds` that runs says it; one not on this computer is skipped, one that
    /// fails hands over to the next.
    fn run(&self, cmds: Vec<SpeakCmd>) -> Result<bool, SpeakError> {
        let gen = {
            let mut cur = self.current.lock().unwrap();
            cur.0 += 1;
            if let Some(s) = cur.1.take() {
                s.stop();
            }
            cur.0
        };
        let mut failed: Option<String> = None;
        for cmd in cmds {
            let mut child = match build(&cmd).spawn() {
                Ok(c) => c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    failed = Some(format!("{}: {e}", cmd.program));
                    continue;
                }
            };
            if let (Some(input), Some(mut w)) = (cmd.stdin.clone(), child.stdin.take()) {
                // Apart, so a full pipe never holds up the wait below; closed when written.
                std::thread::spawn(move || {
                    let _ = w.write_all(input.as_bytes());
                });
            }
            let speaking = Arc::new(Speaking {
                child: Mutex::new(child),
                program: cmd.program,
                stopped: AtomicBool::new(false),
            });
            {
                let mut cur = self.current.lock().unwrap();
                if cur.0 != gen {
                    // Stopped or replaced while it started.
                    drop(cur);
                    speaking.stop();
                    let _ = speaking.child.lock().unwrap().wait();
                    return Ok(true);
                }
                cur.1 = Some(speaking.clone());
            }
            let status = wait(&speaking);
            {
                let mut cur = self.current.lock().unwrap();
                if cur.1.as_ref().is_some_and(|s| Arc::ptr_eq(s, &speaking)) {
                    cur.1 = None;
                }
            }
            if speaking.stopped.load(Ordering::SeqCst) {
                return Ok(true);
            }
            match status {
                Some(s) if s.success() => return Ok(false),
                // spd-say without a running speech-dispatcher: the next one may work.
                _ => failed = Some(format!("{} could not speak the text.", cmd.program)),
            }
        }
        Err(failed.map_or(SpeakError::Unavailable, SpeakError::Failed))
    }
}

/// Waits for it to end, without holding the lock `stop` needs to kill it.
fn wait(s: &Speaking) -> Option<ExitStatus> {
    loop {
        match s.child.lock().unwrap().try_wait() {
            Ok(Some(st)) => return Some(st),
            Ok(None) => {}
            Err(_) => return None,
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_tries_spd_say_then_espeak_ng_with_the_text_as_one_argument_or_stdin() {
        let text = "-rf / ; $(reboot) `x` \"q\" 'q'";
        let c = commands(Os::Linux, text);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].program, "spd-say");
        assert_eq!(c[0].args, vec!["--wait", "--", text]);
        assert_eq!(c[0].stdin, None);
        assert_eq!(c[1].program, "espeak-ng");
        assert_eq!(c[1].args, vec!["--stdin"]);
        assert_eq!(c[1].stdin.as_deref(), Some(text));
    }

    #[test]
    fn macos_says_from_stdin() {
        let c = commands(Os::Mac, "hello");
        assert_eq!(
            c,
            vec![SpeakCmd {
                program: "say",
                args: vec![],
                stdin: Some("hello".into())
            }]
        );
    }

    #[test]
    fn windows_never_puts_the_text_into_the_script() {
        let text = "'; Remove-Item C:\\ -Recurse; '";
        let c = commands(Os::Windows, text);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].program, "powershell.exe");
        assert_eq!(c[0].stdin.as_deref(), Some(text));
        assert!(c[0].args.iter().all(|a| !a.contains("Remove-Item")));
        assert_eq!(c[0].args.last().unwrap(), WINDOWS_SCRIPT);
        assert!(c[0].args.contains(&"-NoProfile".to_string()));
    }

    #[test]
    fn cleans_control_characters_and_caps_the_length() {
        assert_eq!(clean("a\0b\x07c\nd\te"), "abc\nd\te");
        let long = "é".repeat(TEXT_MAX + 10);
        assert_eq!(clean(&long).chars().count(), TEXT_MAX);
    }

    #[test]
    fn only_spd_say_needs_a_cancel() {
        assert_eq!(
            cancel_command("spd-say").unwrap().args,
            vec!["--cancel".to_string()]
        );
        assert!(cancel_command("espeak-ng").is_none());
        assert!(cancel_command("say").is_none());
    }

    #[cfg(unix)]
    fn cmd(program: &'static str, args: &[&str]) -> SpeakCmd {
        SpeakCmd {
            program,
            args: args.iter().map(|a| a.to_string()).collect(),
            stdin: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_command_is_skipped_and_a_failing_one_hands_over() {
        let s = Speaker::default();
        let missing = || cmd("wraithgrid-no-such-speech-command", &[]);
        assert_eq!(s.run(vec![missing()]), Err(SpeakError::Unavailable));
        assert_eq!(s.run(vec![missing(), cmd("true", &[])]), Ok(false));
        assert_eq!(s.run(vec![cmd("false", &[]), cmd("true", &[])]), Ok(false));
        assert!(matches!(
            s.run(vec![cmd("false", &[]), missing()]),
            Err(SpeakError::Failed(_))
        ));
        // Text on stdin reaches the program and the pipe closes once it is written.
        let cat = SpeakCmd {
            program: "cat",
            args: vec![],
            stdin: Some("x".repeat(200_000)),
        };
        assert_eq!(s.run(vec![cat]), Ok(false));
    }

    #[cfg(unix)]
    #[test]
    fn stop_and_a_newer_read_end_the_one_speaking() {
        let s = Arc::new(Speaker::default());
        let started = std::time::Instant::now();
        let reading = {
            let s = s.clone();
            std::thread::spawn(move || s.run(vec![cmd("sleep", &["30"])]))
        };
        std::thread::sleep(Duration::from_millis(200));
        s.stop();
        assert_eq!(reading.join().unwrap(), Ok(true));
        // A newer read stops the one before it.
        let first = {
            let s = s.clone();
            std::thread::spawn(move || s.run(vec![cmd("sleep", &["30"])]))
        };
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(s.run(vec![cmd("true", &[])]), Ok(false));
        assert_eq!(first.join().unwrap(), Ok(true));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(s.current.lock().unwrap().1.is_none());
    }
}
