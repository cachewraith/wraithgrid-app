//! The job's own check before a run (#284): the line the user typed, run by the system's shell
//! in the project's folder. What happened reaches it as environment variables only; nothing of
//! the event is ever put into the line.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::Duration;
use wraithgrid_i18n::t;

use wraithgrid_core::preview::{shell_launch, DevServer, PreviewEvent};

pub const TIME_MAX: Duration = Duration::from_secs(2 * 60);

/// Runs `command` in `dir` with `base` and the event's values as environment. Err: why the run
/// is skipped, with the command's last line. Blocks.
pub fn run(
    command: &str,
    dir: &Path,
    base: &BTreeMap<String, String>,
    event: &[(String, String)],
    limit: Duration,
) -> Result<(), String> {
    let mut env = base.clone();
    env.extend(event.iter().cloned());
    let shell = env.get("ComSpec").cloned();
    let (file, args) = shell_launch(command, cfg!(windows), shell.as_deref());
    let last: Arc<Mutex<String>> = Arc::default();
    let (tx, rx) = mpsc::channel();
    let line = last.clone();
    let program = DevServer::start(&file, &args, dir, &env, move |e| match e {
        PreviewEvent::Log(l) if !l.trim().is_empty() => {
            *line.lock().unwrap_or_else(PoisonError::into_inner) = l;
        }
        PreviewEvent::Exit { code, error } => {
            let _ = tx.send((code, error));
        }
        _ => {}
    })
    .map_err(|e| t!("it did not start: {e}", e = e))?;
    match rx.recv_timeout(limit) {
        Ok((Some(0), _)) => Ok(()),
        Ok((_, Some(e))) => Err(e),
        Ok((code, None)) => {
            let how = code.map_or(t!("a signal").into(), |c| c.to_string());
            let last = last.lock().unwrap_or_else(PoisonError::into_inner);
            Err(match last.trim() {
                "" => t!("ended with {how}", how = how),
                last => t!("ended with {how}: {last}", how = how, last = last),
            })
        }
        Err(_) => {
            program.stop();
            Err(t!("still running after {secs} s", secs = limit.as_secs()))
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn go(command: &str, title: &str, limit: Duration) -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let base = std::env::vars().collect();
        let event = [("WRAITHGRID_EVENT_TITLE".to_string(), title.to_string())];
        run(command, dir.path(), &base, &event, limit)
    }

    #[test]
    fn succeeds_fails_and_gives_up() {
        let s = Duration::from_secs(20);
        assert_eq!(go("true", "", s), Ok(()));
        let e = go("echo not today; exit 3", "", s).unwrap_err();
        assert!(e.starts_with("ended with 3"), "{e}");
        let e = go("sleep 30", "", Duration::from_millis(300)).unwrap_err();
        assert!(e.starts_with("still running"), "{e}");
    }

    #[test]
    fn a_title_is_a_value_and_never_runs() {
        let title = "$(touch pwned); `touch pwned`; touch pwned";
        let line = format!("test \"$WRAITHGRID_EVENT_TITLE\" = '{title}' && test ! -e pwned");
        assert_eq!(go(&line, title, Duration::from_secs(20)), Ok(()));
    }
}
