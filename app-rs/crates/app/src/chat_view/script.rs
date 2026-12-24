//! Debug builds only: `WRAITHGRID_CHAT_SCRIPT` drives a chat for headless screenshots, as
//! `seconds:command` steps split by `;` (e.g. `6:find=orders;7:next;9:files`), in the chat
//! named by `WRAITHGRID_CHAT_SCRIPT_PANE` (every chat when unset). Commands: `find=<text>`,
//! `next`, `prev`, `continue=<account id>` (Continue as…), `type=<text>` (`+` for a space), `send=<text>`, `stash`, `save=pdf:<path>` (the chat
//! saved as a document, `docx`/`md` too), `quote=<text>`, `files` (the last
//! turn's files open), `viewdiff` (its View diff), `openfile=<path:line>`, `close-window`, `approve`, `deny`, `focus` (the box), `learn` ("Save what
//! this chat learned"), `fresh` (Start fresh with memory), `remember` (the last answer),
//! `thread` (the transcript takes the keys), `side=<text>` (the side chat asks it),
//! `side-approve` (Allow in the side chat), `stop` / `side-stop`, `mode=<mode>`, `continue=<account id>` (Continue as…), `new`, `close-cli`, `allow-denied` /
//! `side-allow-denied` / `full-denied` (the card for what agy skipped), and `key=<keystroke>` (`ctrl-f`, `enter`,
//! `escape`, `pageup`: pressed in the window), `drag=<x>,<y>,<path>` / `drop=<x>,<y>` (a file
//! dragged over the window, then dropped), `press=<x>,<y>` / `move=` / `release=` (the mouse), `saved` (the
//! box's Saved menu), `pick` (Enter in the `/` menu), and `voice=<rec|transcribing|offer|downloading|error:…>`
//! (the voice typing look, with a made-up waveform).

use std::time::Duration;

use gpui_kit::*;
use wraithgrid_chat::compose::Quote;
use wraithgrid_chat::{ApprovalDecision, ChatItem};

use super::ChatView;

impl ChatView {
    pub(super) fn debug_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cfg!(debug_assertions) {
            return;
        }
        let Ok(script) = std::env::var("WRAITHGRID_CHAT_SCRIPT") else {
            return;
        };
        if std::env::var("WRAITHGRID_CHAT_SCRIPT_PANE").is_ok_and(|p| p != self.pane_id) {
            return;
        }
        let steps: Vec<(f64, String)> = script
            .split(';')
            .filter_map(|s| {
                let (at, cmd) = s.split_once(':')?;
                Some((at.trim().parse().ok()?, cmd.trim().to_string()))
            })
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            let mut now = 0.;
            for (at, cmd) in steps {
                if at > now {
                    cx.background_executor()
                        .timer(Duration::from_secs_f64(at - now))
                        .await;
                    now = at;
                }
                if let Some(e) = pointer(&cmd) {
                    let _ = cx.update(move |window, cx| window.dispatch_event(e, cx));
                    continue;
                }
                if let Some(key) = cmd.strip_prefix("key=").map(str::to_string) {
                    // A key pressed in the window, as the keyboard would (the shell's
                    // shortcuts see it first).
                    // Debug builds only, a few keys each run: leaked for the parser.
                    let k = Keystroke::parse(Box::leak(key.into_boxed_str())).ok();
                    if let Some(k) = k {
                        let _ = cx.update(move |window, cx| window.dispatch_keystroke(k, cx));
                    }
                    continue;
                }
                let _ = this.update_in(cx, |this, window, cx| this.debug_step(&cmd, window, cx));
            }
        })
        .detach();
    }

    fn debug_step(&mut self, cmd: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, arg) = cmd.split_once('=').unwrap_or((cmd, ""));
        // `+` is a space: the variable is passed through a shell's word splitting.
        let arg = &arg.replace('+', " ");
        match name {
            "find" => {
                self.open_find(window, cx);
                self.debug_find(arg, window, cx);
            }
            "next" => self.find_step(true, cx),
            "prev" => self.find_step(false, cx),
            "type" => self.type_text(arg, window, cx),
            "send" => self.send_text(arg, window, cx),
            "stash" => self.stash_key(window, cx),
            // `save=pdf:/tmp/x.pdf`: the whole chat saved there, as if picked in the dialog.
            "save" => self.debug_export(&cmd["save=".len()..], cx),
            // The box takes the keys, as a click in it would.
            "focus" => self.composer.update(cx, |c, cx| c.focus(window, cx)),
            // The transcript takes the keys, as a click in it would (the scroll keys).
            "thread" => window.focus(&self.list_focus, cx),
            // The side chat opens (and asks `arg` in it); `side-approve` allows what it asks.
            "side" => self.open_side(arg, None, window, cx),
            "side-approve" => {
                if let Some((side, _)) = &self.side {
                    side.update(cx, |s, cx| s.debug_approve(cx));
                }
            }
            // Stop; Allow and retry, or Full access, on what agy skipped (`side-…` in the side
            // chat).
            "stop" => self.stop(cx),
            // `mode=default`: picked in the menu; `new`: a new conversation; `close-cli`: as the
            // Running page's Stop.
            "mode" => {
                if let Ok(m) = serde_json::from_value(serde_json::Value::from(arg.as_str())) {
                    self.choose_mode(m, cx);
                }
            }
            "new" => self.new_conversation(window, cx),
            "continue" => cx.emit(super::ChatViewEvent::ContinueAs(arg.clone())),
            "close-cli" => self.stop_from_page(cx),
            "allow-denied" => super::denied::allow_and_retry(self, cx),
            "full-denied" => super::denied::full_access(self, cx),
            "side-stop" | "side-allow-denied" => {
                if let Some((side, _)) = &self.side {
                    side.update(cx, |s, cx| match name {
                        "side-stop" => s.debug_stop(cx),
                        _ => super::denied::allow_and_retry(s, cx),
                    });
                }
            }
            "quote" => {
                self.x.quotes.push(Quote {
                    text: arg.replace("\\n", "\n"),
                    trimmed: false,
                });
                self.draft_changed(cx);
            }
            "files" => {
                let last = self
                    .thread
                    .items
                    .iter()
                    .rposition(|i| matches!(i, ChatItem::Turn { .. }));
                if let Some(ix) = last {
                    let id = self.thread.items[ix].id().to_string();
                    self.x.cards.opened.insert(format!("files:{id}"));
                    self.list.remeasure_items(ix..ix + 1);
                }
            }
            // The last turn's View diff: the Changes panel on Last turn.
            // The window's close button.
            "close-window" => window.remove_window(),
            // A file named in the chat, clicked: `openfile=src/a.rs:12`.
            "openfile" => {
                if let Some(target) = wraithgrid_files::link::target(arg) {
                    cx.emit(super::ChatViewEvent::OpenFile { target, near: None });
                }
            }
            "viewdiff" => cx.emit(super::ChatViewEvent::ShowTurnChanges),
            "voice" => self.debug_voice(arg, cx),
            "learn" => self.save_learned(false, window, cx),
            "fresh" => self.save_learned(true, window, cx),
            "remember" => {
                let last = self.thread.items.iter().rev().find_map(|i| match i {
                    ChatItem::Assistant { text, .. } => Some(text.clone()),
                    _ => None,
                });
                if let Some(text) = last {
                    self.remember(&text, cx);
                }
            }
            "approve" | "deny" => {
                let req = self
                    .thread
                    .pending_approval()
                    .and_then(|t| t.approval.as_ref())
                    .map(|a| a.req_id.clone());
                if let Some(req) = req {
                    let d = if name == "approve" {
                        ApprovalDecision::Allow
                    } else {
                        ApprovalDecision::Deny
                    };
                    self.approve(req, d, cx);
                }
            }
            // The box's Saved menu; Enter in the `/` menu.
            "saved" => self.debug_saved_menu(),
            "pick" => self.accept_menu(window, cx),
            _ => eprintln!("[wraithgrid] chat script: unknown step {cmd}"),
        }
        cx.notify();
    }
}

/// `drag=<x>,<y>,<path>` (the file enters the window and moves there) or `drop=<x>,<y>`; the
/// mouse as `press=<x>,<y>` (`rpress`: the right button), `move=` with it held, `release=`.
fn pointer(cmd: &str) -> Option<PlatformInput> {
    let (name, arg) = cmd.split_once('=')?;
    let mut parts = arg.splitn(3, ',');
    let x: f32 = parts.next()?.trim().parse().ok()?;
    let y: f32 = parts.next()?.trim().parse().ok()?;
    let position = point(px(x), px(y));
    match name {
        "drag" => {
            let path = std::path::PathBuf::from(parts.next()?);
            Some(PlatformInput::FileDrop(FileDropEvent::Entered {
                position,
                paths: ExternalPaths(vec![path].into()),
            }))
        }
        "drop" => Some(PlatformInput::FileDrop(FileDropEvent::Submit { position })),
        "press" | "rpress" => Some(PlatformInput::MouseDown(MouseDownEvent {
            button: if name == "press" {
                MouseButton::Left
            } else {
                MouseButton::Right
            },
            position,
            click_count: 1,
            ..Default::default()
        })),
        "move" => Some(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        })),
        "release" => Some(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        })),
        _ => None,
    }
}
