//! Copied from desktop-rs/src/speech.rs for the GPUI app (#196).
//! Read aloud's fallback (`voice:speak`, src/renderer/lib/speech-player.ts): when the webview
//! has no voice of its own, the computer's speech command says the text. Linux: spd-say
//! (speech-dispatcher), then espeak-ng; macOS: say; Windows: PowerShell's System.Speech. The
//! text always goes as one argv item or on stdin, never into a script or a shell line. One
//! speaks at a time: a new read or Stop kills the one before. Settings → Read aloud voice lists
//! the same commands' voices (`voice_list_commands`, #251); the chosen one goes as an argument
//! (on Windows a variable the fixed script reads), with a try without it after.

use std::io::{Read as _, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wraithgrid_i18n::t;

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
    /// Variables set for it (Windows: the speed, read by the fixed script).
    pub env: Vec<(&'static str, String)>,
}

/// The fixed pieces of the Windows script: it reads the text from stdin as UTF-8 and speaks
/// it; the speed and the voice come from `WG_SPEECH_RATE` (SAPI's -10…10) and
/// `WG_SPEECH_VOICE`, each line there only when set. Nothing is ever put into it.
const WINDOWS_HEAD: &str = "[Console]::InputEncoding = [System.Text.Encoding]::UTF8; \
Add-Type -AssemblyName System.Speech; \
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; ";
const WINDOWS_RATE: &str = "$s.Rate = [int]$env:WG_SPEECH_RATE; ";
/// A voice that is gone (chosen on another computer) leaves the default one speaking.
const WINDOWS_VOICE: &str = "try { $s.SelectVoice($env:WG_SPEECH_VOICE) } catch {}; ";
const WINDOWS_SPEAK: &str = "$s.Speak([Console]::In.ReadToEnd())";

/// The Windows script, with the speed and voice lines it needs.
fn windows_script(rate: bool, voice: bool) -> String {
    let mut s = String::from(WINDOWS_HEAD);
    if rate {
        s.push_str(WINDOWS_RATE);
    }
    if voice {
        s.push_str(WINDOWS_VOICE);
    }
    s.push_str(WINDOWS_SPEAK);
    s
}

/// Lists the installed voices as `name<TAB>culture` lines in UTF-8. Fixed, takes no input.
const WINDOWS_VOICES_SCRIPT: &str = "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
Add-Type -AssemblyName System.Speech; \
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
foreach ($v in $s.GetInstalledVoices()) { if ($v.Enabled) { $i = $v.VoiceInfo; \
[Console]::Out.WriteLine($i.Name + [char]9 + $i.Culture.Name) } }";

/// Read aloud's speed (`readSpeed`, percent: 80, 100, 125, 150), as each command takes it.
/// spd-say: -100…100 around 0; espeak-ng and say: words a minute around 175; SAPI: -10…10,
/// where 10 is about three times as fast.
pub fn rate_arg(os: Os, program: &str, pct: u32) -> Option<String> {
    let pct = pct.clamp(50, 200) as i64;
    if pct == 100 {
        return None;
    }
    Some(match (os, program) {
        (Os::Linux, "spd-say") => (pct - 100).clamp(-100, 100).to_string(),
        (Os::Windows, _) => {
            let r = 10.0 * (pct as f64 / 100.0).ln() / 3f64.ln();
            (r.round() as i64).clamp(-10, 10).to_string()
        }
        _ => ((175 * pct + 50) / 100).to_string(),
    })
}

/// The text as it may be spoken: control characters (NUL included) dropped, at most TEXT_MAX
/// chars.
pub fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .take(TEXT_MAX)
        .collect()
}

/// The commands to try, in order, for `text` (already `clean`), at the usual speed.
#[cfg(test)]
pub fn commands(os: Os, text: &str) -> Vec<SpeakCmd> {
    commands_at(os, text, 100, None)
}

/// The longest voice name kept (`readVoice` holds 100 characters).
const VOICE_MAX: usize = 100;

/// A saved voice as it may go to a command: one line of at most 100 chars that can't be taken
/// for an option. None: the command's own voice.
pub fn voice_arg(voice: Option<&str>) -> Option<&str> {
    let v = voice?.trim();
    (!v.is_empty()
        && v.chars().count() <= VOICE_MAX
        && !v.starts_with('-')
        && !v.chars().any(char::is_control))
    .then_some(v)
}

/// `commands` at `rate` percent of the usual speed (100: exactly the usual commands), in
/// `voice` when one is chosen. A command given a voice is followed by the same one without it,
/// so a voice that is gone (or the other Linux command's) never leaves the reply unread.
pub fn commands_at(os: Os, text: &str, rate: u32, voice: Option<&str>) -> Vec<SpeakCmd> {
    let r = |program: &str| rate_arg(os, program, rate);
    let voice = voice_arg(voice);
    let said = |program: &'static str, args: Vec<String>| SpeakCmd {
        program,
        args,
        stdin: Some(text.into()),
        env: vec![],
    };
    match os {
        Os::Linux => {
            let mut spd: Vec<String> = vec!["--wait".into()];
            spd.extend(r("spd-say").map(|n| format!("--rate={n}")));
            if let Some(v) = voice {
                spd.extend(["-y".into(), v.into()]);
            }
            // `--` ends the options: a reply starting with `-` is still text.
            spd.extend(["--".into(), text.into()]);
            let mut espeak: Vec<String> = vec!["--stdin".into()];
            if let Some(n) = r("espeak-ng") {
                espeak.extend(["-s".into(), n]);
            }
            let mut out = vec![SpeakCmd {
                program: "spd-say",
                args: spd,
                stdin: None,
                env: vec![],
            }];
            if let Some(v) = voice {
                let mut args = espeak.clone();
                args.extend(["-v".into(), v.into()]);
                out.push(said("espeak-ng", args));
            }
            out.push(said("espeak-ng", espeak));
            out
        }
        // With no text in its arguments, say reads stdin.
        Os::Mac => {
            let speed = r("say").map_or_else(Vec::new, |n| vec!["-r".into(), n]);
            let mut out = Vec::new();
            if let Some(v) = voice {
                let mut args = speed.clone();
                args.extend(["-v".into(), v.into()]);
                out.push(said("say", args));
            }
            out.push(said("say", speed));
            out
        }
        Os::Windows => {
            let rate = r("powershell.exe");
            let script = windows_script(rate.is_some(), voice.is_some());
            let mut env: Vec<(&'static str, String)> = Vec::new();
            if let Some(n) = rate {
                env.push(("WG_SPEECH_RATE", n));
            }
            if let Some(v) = voice {
                env.push(("WG_SPEECH_VOICE", v.into()));
            }
            vec![SpeakCmd {
                program: "powershell.exe",
                args: vec![
                    "-NoLogo".into(),
                    "-NoProfile".into(),
                    "-NonInteractive".into(),
                    "-Command".into(),
                    script,
                ],
                stdin: Some(text.into()),
                env,
            }]
        }
    }
}

// ---- Voices (Settings → Read aloud voice) ----------------------------------------------------

/// One voice a speech command offers: what is saved and passed back, and what the list shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voice {
    pub value: String,
    pub label: String,
}

/// How a voice listing reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceFormat {
    /// `spd-say -L`: a `NAME LANGUAGE VARIANT` header, then per line a name (it may hold
    /// spaces), its language and variant.
    SpdSay,
    /// `espeak-ng --voices`: `Pty Language Age/Gender VoiceName File …`, the name's spaces shown
    /// as `_`. The language is what goes back (`-v en-gb`).
    Espeak,
    /// `say -v ?`: `Name   xx_YY   # sample`.
    Say,
    /// The PowerShell listing: `name<TAB>culture`.
    Tabbed,
}

/// The commands that list voices, in the order `commands_at` speaks (the first that lists any
/// is the one that speaks), with how each one's output reads. Fixed arguments only.
pub fn voice_list_commands(os: Os) -> Vec<(SpeakCmd, VoiceFormat)> {
    let cmd = |program: &'static str, args: &[&str]| SpeakCmd {
        program,
        args: args.iter().map(|a| a.to_string()).collect(),
        stdin: None,
        env: vec![],
    };
    match os {
        Os::Linux => vec![
            (cmd("spd-say", &["-L"]), VoiceFormat::SpdSay),
            (cmd("espeak-ng", &["--voices"]), VoiceFormat::Espeak),
        ],
        Os::Mac => vec![(cmd("say", &["-v", "?"]), VoiceFormat::Say)],
        Os::Windows => vec![(
            cmd(
                "powershell.exe",
                &[
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    WINDOWS_VOICES_SCRIPT,
                ],
            ),
            VoiceFormat::Tabbed,
        )],
    }
}

/// The voices in a listing: each once, in the order given. Lines that don't read as a voice
/// (headers, warnings) and names too long or unsafe to pass back are left out.
pub fn parse_voices(format: VoiceFormat, out: &str) -> Vec<Voice> {
    let mut voices: Vec<Voice> = Vec::new();
    // spd-say's voices come after its header; a message before it is not one.
    let mut started = format != VoiceFormat::SpdSay;
    for line in out.lines() {
        if !started {
            let words: Vec<&str> = line.split_whitespace().collect();
            started = words.first() == Some(&"NAME") && words.get(1) == Some(&"LANGUAGE");
            continue;
        }
        let Some((value, name, lang)) = parse_voice_line(format, line) else {
            continue;
        };
        if voice_arg(Some(&value)) != Some(value.as_str())
            || voices.iter().any(|v| v.value == value)
        {
            continue;
        }
        let label = match lang {
            Some(l) if l != name => format!("{name} ({l})"),
            _ => name,
        };
        voices.push(Voice { value, label });
    }
    voices
}

/// (value, name, language) of one listing line.
fn parse_voice_line(format: VoiceFormat, line: &str) -> Option<(String, String, Option<String>)> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    match format {
        VoiceFormat::SpdSay => {
            let words: Vec<&str> = line.split_whitespace().collect();
            if words.len() < 3 || (words[0] == "NAME" && words[1] == "LANGUAGE") {
                return None;
            }
            let name = words[..words.len() - 2].join(" ");
            let lang = words[words.len() - 2].to_string();
            Some((name.clone(), name, Some(lang)))
        }
        VoiceFormat::Espeak => {
            let words: Vec<&str> = line.split_whitespace().collect();
            // The priority column is a number; the header (`Pty`) and anything else is not.
            if words.len() < 4 || words[0].parse::<u32>().is_err() {
                return None;
            }
            let lang = words[1].to_string();
            Some((lang.clone(), words[3].replace('_', " "), Some(lang)))
        }
        VoiceFormat::Say => {
            // Every voice line has its `# sample`; anything else (a warning) is not a voice.
            let left = line.split_once('#')?.0.trim_end();
            let (name, lang) = left.rsplit_once(char::is_whitespace)?;
            let name = name.trim();
            let locale = lang.len() >= 2
                && lang
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if name.is_empty() || !locale {
                return None;
            }
            Some((name.to_string(), name.to_string(), Some(lang.to_string())))
        }
        VoiceFormat::Tabbed => {
            let (name, lang) = line.split_once('\t').unwrap_or((line, ""));
            let (name, lang) = (name.trim(), lang.trim());
            if name.is_empty() {
                return None;
            }
            Some((
                name.to_string(),
                name.to_string(),
                (!lang.is_empty()).then(|| lang.to_string()),
            ))
        }
    }
}

/// This computer's voices: the first listing that names any (blocking; each listing gets a
/// few seconds). Empty when there is no speech command.
pub fn list_voices(os: Os) -> Vec<Voice> {
    for (cmd, format) in voice_list_commands(os) {
        let Some(out) = run_listing(&cmd, Duration::from_secs(4)) else {
            continue;
        };
        let voices = parse_voices(format, &out);
        if !voices.is_empty() {
            return voices;
        }
    }
    Vec::new()
}

/// A listing's output, or None when it isn't there, fails or takes longer than `limit`.
fn run_listing(cmd: &SpeakCmd, limit: Duration) -> Option<String> {
    let mut c = build(cmd);
    c.stdout(Stdio::piped());
    let mut child = c.spawn().ok()?;
    let stdout = child.stdout.take()?;
    // Read apart, so a full pipe never holds up the wait; at most 1 MB.
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.take(1 << 20).read_to_end(&mut out);
        out
    });
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(25)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let out = reader.join().ok()?;
    status
        .filter(ExitStatus::success)
        .map(|_| String::from_utf8_lossy(&out).into_owned())
}

/// What stops speech-dispatcher's queue: killing spd-say alone may leave it talking.
pub fn cancel_command(program: &str) -> Option<SpeakCmd> {
    (program == "spd-say").then(|| SpeakCmd {
        program: "spd-say",
        args: vec!["--cancel".into()],
        stdin: None,
        env: vec![],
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
        .envs(cmd.env.iter().map(|(k, v)| (k, v)))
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

    /// Says `text` at `rate` percent of the usual speed, in `voice` when it is there, and
    /// returns once it was said (false) or stopped (true). Blocking.
    pub fn speak(
        &self,
        os: Os,
        text: &str,
        rate: u32,
        voice: Option<&str>,
    ) -> Result<bool, SpeakError> {
        self.run(commands_at(os, &clean(text), rate, voice))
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
                _ => {
                    failed = Some(t!(
                        "{program} could not speak the text.",
                        program = cmd.program
                    ))
                }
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
                stdin: Some("hello".into()),
                env: vec![],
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
        assert_eq!(c[0].args.last().unwrap(), &windows_script(false, false));
        assert!(!c[0].args.last().unwrap().contains("WG_SPEECH"));
        assert!(c[0].args.contains(&"-NoProfile".to_string()));
    }

    #[test]
    fn a_chosen_voice_goes_as_an_argument_with_a_try_without_it_after() {
        let text = "hi";
        let v = Some("English (America)");
        let linux = commands_at(Os::Linux, text, 100, v);
        assert_eq!(linux.len(), 3);
        assert_eq!(
            linux[0].args,
            vec!["--wait", "-y", "English (America)", "--", text]
        );
        assert_eq!(linux[1].args, vec!["--stdin", "-v", "English (America)"]);
        assert_eq!(linux[2].args, vec!["--stdin"]);
        let mac = commands_at(Os::Mac, text, 125, Some("Eddy (English (US))"));
        assert_eq!(mac[0].args, vec!["-r", "219", "-v", "Eddy (English (US))"]);
        assert_eq!(mac[1].args, vec!["-r", "219"]);
        // Windows: the voice only through a variable the fixed script reads.
        let evil = "x'; Remove-Item C:\\ -Recurse; '";
        let win = &commands_at(Os::Windows, text, 100, Some(evil))[0];
        assert_eq!(win.env, vec![("WG_SPEECH_VOICE", evil.to_string())]);
        assert_eq!(win.args.last().unwrap(), &windows_script(false, true));
        assert!(win.args.iter().all(|a| !a.contains("Remove-Item")));
        // A voice that could pass for an option, or isn't one line, is not passed at all.
        for bad in ["-rf", "a\nb", "", "  ", &"v".repeat(101)] {
            assert_eq!(
                commands_at(Os::Linux, text, 100, Some(bad)),
                commands(Os::Linux, text)
            );
        }
    }

    #[test]
    fn voice_listings_read_as_voices_each_once() {
        let spd = "            NAME     LANGUAGE     VARIANT\n\
                   Afrikaans           af        none\n\
                   English (America)   en-US     none\n\
                   English (America)   en-US     none\n";
        assert_eq!(
            parse_voices(VoiceFormat::SpdSay, spd),
            vec![
                Voice {
                    value: "Afrikaans".into(),
                    label: "Afrikaans (af)".into()
                },
                Voice {
                    value: "English (America)".into(),
                    label: "English (America) (en-US)".into()
                },
            ]
        );
        let espeak = "Pty Language       Age/Gender VoiceName          File                 Other Languages\n \
                      5  af              --/M      Afrikaans          gmw/af\n \
                      2  en-gb           --/M      English_(Great_Britain) gmw/en             (en 2)\n";
        assert_eq!(
            parse_voices(VoiceFormat::Espeak, espeak),
            vec![
                Voice {
                    value: "af".into(),
                    label: "Afrikaans (af)".into()
                },
                Voice {
                    value: "en-gb".into(),
                    label: "English (Great Britain) (en-gb)".into()
                },
            ]
        );
        let say = "Albert              en_US    # Hello! My name is Albert.\n\
                   Eddy (English (US)) en_US    # Hello! My name is Eddy.\n\
                   not a voice line\n";
        assert_eq!(
            parse_voices(VoiceFormat::Say, say),
            vec![
                Voice {
                    value: "Albert".into(),
                    label: "Albert (en_US)".into()
                },
                Voice {
                    value: "Eddy (English (US))".into(),
                    label: "Eddy (English (US)) (en_US)".into()
                },
            ]
        );
        let win = "Microsoft David Desktop\ten-US\r\nMicrosoft Zira Desktop\t\r\n\r\n";
        assert_eq!(
            parse_voices(VoiceFormat::Tabbed, win),
            vec![
                Voice {
                    value: "Microsoft David Desktop".into(),
                    label: "Microsoft David Desktop (en-US)".into()
                },
                Voice {
                    value: "Microsoft Zira Desktop".into(),
                    label: "Microsoft Zira Desktop".into()
                },
            ]
        );
        // Nothing usable: empty, and never a name that reads as an option.
        assert!(parse_voices(VoiceFormat::Tabbed, "-x\tde\n").is_empty());
        assert!(parse_voices(VoiceFormat::SpdSay, "Failed to connect\n").is_empty());
    }

    #[test]
    fn voices_are_listed_by_the_commands_that_speak_with_fixed_arguments() {
        let linux = voice_list_commands(Os::Linux);
        assert_eq!(linux[0].0.program, "spd-say");
        assert_eq!(linux[0].0.args, vec!["-L"]);
        assert_eq!(linux[1].0.program, "espeak-ng");
        let mac = voice_list_commands(Os::Mac);
        assert_eq!(mac[0].0.args, vec!["-v", "?"]);
        let win = voice_list_commands(Os::Windows);
        assert_eq!(win[0].0.args.last().unwrap(), WINDOWS_VOICES_SCRIPT);
        assert!(win[0].0.stdin.is_none() && win[0].0.env.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_listing_that_fails_or_hangs_gives_nothing() {
        let cmd = |program: &'static str, args: &[&str]| SpeakCmd {
            program,
            args: args.iter().map(|a| a.to_string()).collect(),
            stdin: None,
            env: vec![],
        };
        assert_eq!(
            run_listing(&cmd("echo", &["a\tb"]), Duration::from_secs(5)).as_deref(),
            Some("a\tb\n")
        );
        assert_eq!(
            run_listing(&cmd("false", &[]), Duration::from_secs(5)),
            None
        );
        let started = std::time::Instant::now();
        assert_eq!(
            run_listing(&cmd("sleep", &["30"]), Duration::from_millis(200)),
            None
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn the_speed_goes_to_each_command_and_the_usual_speed_changes_nothing() {
        let text = "-hi";
        for os in [Os::Linux, Os::Mac, Os::Windows] {
            assert_eq!(commands_at(os, text, 100, None), commands(os, text));
        }
        assert_eq!(
            commands(Os::Linux, text)[0].args,
            vec!["--wait", "--", text]
        );
        let fast = commands_at(Os::Linux, text, 150, None);
        assert_eq!(fast[0].args, vec!["--wait", "--rate=50", "--", text]);
        assert_eq!(fast[1].args, vec!["--stdin", "-s", "263"]);
        let slow = commands_at(Os::Linux, text, 80, None);
        assert_eq!(slow[0].args, vec!["--wait", "--rate=-20", "--", text]);
        assert_eq!(slow[1].args, vec!["--stdin", "-s", "140"]);
        assert_eq!(
            commands_at(Os::Mac, text, 125, None)[0].args,
            vec!["-r", "219"]
        );
        let win = &commands_at(Os::Windows, text, 150, None)[0];
        assert_eq!(win.args.last().unwrap(), &windows_script(true, false));
        assert_eq!(win.env, vec![("WG_SPEECH_RATE", "4".to_string())]);
        assert_eq!(
            rate_arg(Os::Windows, "powershell.exe", 80).as_deref(),
            Some("-2")
        );
        assert_eq!(
            rate_arg(Os::Windows, "powershell.exe", 125).as_deref(),
            Some("2")
        );
        // Still never the text in the script.
        assert!(!win.args.iter().any(|a| a == text));
        // Out of range is held to 50–200 %.
        assert_eq!(rate_arg(Os::Linux, "spd-say", 1000).as_deref(), Some("100"));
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
            env: vec![],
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
            env: vec![],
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
