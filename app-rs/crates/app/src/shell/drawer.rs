//! A chat's terminal drawer (#207, `TerminalDrawer.tsx`): a shell in the chat's folder docked
//! under the chat, its pty `<paneId>-drawer` in the host (on the chat's machine). Ctrl+` and
//! Ctrl+J (⌘J) show and hide it: the keyboard goes into its terminal on open and back to the
//! message box on close; hiding keeps the shell. Stop (the drawer's button, the palette's
//! "Stop running process") sends Ctrl+C; a job still running after `FORCE_AFTER` can be
//! force-stopped (SIGTERM, then SIGKILL, to its process group) without ending the shell.

use crate::tokens::cpx;
use std::time::{Duration, Instant};
use wraithgrid_i18n::t;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::config::{
    drawer_pane_id, Pane, PaneDrawer, DRAWER_HEIGHT_MIN, DRAWER_HEIGHT_SAVED_MAX,
};
use wraithgrid_core::types::PaneView;

use super::icons::{small, z, Glyph};
use super::sidebar::pal;
use super::Shell;
use crate::a11y::A11y as _;
use crate::terminal::TerminalView;

/// `DRAWER_HEIGHT_DEFAULT`, and at most this share of the pane (`DRAWER_MAX_SHARE`).
const DRAWER_HEIGHT_DEFAULT: u32 = 280;
const DRAWER_MAX_SHARE: f32 = 0.75;
/// ArrowUp / ArrowDown on the grip change the height by this much (`KEY_STEP`).
const KEY_STEP: f32 = 20.;

/// The drawer's top edge being dragged (`.pdrawer-grip`).
#[derive(Clone)]
struct DrawerResize;

impl Render for DrawerResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
/// Stop sent and the job still runs this long after: Force stop is offered.
pub(super) const FORCE_AFTER: Duration = Duration::from_secs(3);
/// Between Force stop's SIGTERM and its SIGKILL.
#[cfg(unix)]
const KILL_AFTER: Duration = Duration::from_millis(1500);

/// The drawer's drawn height: the saved one, at least the minimum and at most 75% of the pane
/// (on a pane too short for both, the 75%); a pane not laid out yet keeps the saved one.
pub(super) fn drawer_height(saved: u32, pane_height: f32) -> f32 {
    let h = (saved as f32).max(DRAWER_HEIGHT_MIN as f32);
    if pane_height <= 0. {
        return h.round();
    }
    h.min(pane_height * DRAWER_MAX_SHARE).round()
}

/// The process group running in the foreground of a shell's terminal, when it isn't the shell
/// itself (a dev server, a build); None at the prompt or when it can't be told.
#[cfg(target_os = "linux")]
pub(super) fn foreground_job(shell_pid: i64) -> Option<i32> {
    let stat = std::fs::read_to_string(format!("/proc/{shell_pid}/stat")).ok()?;
    // pid (comm) state ppid pgrp session tty_nr tpgid …; comm may hold spaces and parens.
    let rest = &stat[stat.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    let (pgrp, tpgid): (i32, i32) = (f.get(2)?.parse().ok()?, f.get(5)?.parse().ok()?);
    (tpgid > 0 && tpgid != pgrp).then_some(tpgid)
}

#[cfg(all(unix, not(target_os = "linux")))]
pub(super) fn foreground_job(shell_pid: i64) -> Option<i32> {
    let out = std::process::Command::new("ps")
        .args(["-o", "pgid=,tpgid=", "-p", &shell_pid.to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut it = text.split_whitespace().map(|v| v.parse::<i32>().ok());
    let (pgrp, tpgid) = (it.next()??, it.next()??);
    (tpgid > 0 && tpgid != pgrp).then_some(tpgid)
}

/// Windows has no foreground group to read: unknown (the Stop button always shows).
#[cfg(not(unix))]
pub(super) fn foreground_job(_shell_pid: i64) -> Option<i32> {
    None
}

/// Whether "something runs" can be told for a pty on this computer.
pub(super) const CAN_TELL: bool = cfg!(unix);

/// SIGTERM to the job's group, SIGKILL if it is still there a moment later. The shell is in
/// its own group, so it stays.
#[cfg(unix)]
fn force_stop_group(pgid: i32) {
    std::thread::spawn(move || {
        // SAFETY: plain kill(2) calls on a process group of the user's own terminal.
        unsafe { libc::kill(-pgid, libc::SIGTERM) };
        std::thread::sleep(KILL_AFTER);
        if unsafe { libc::kill(-pgid, 0) } == 0 {
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
        }
    });
}

impl Shell {
    /// The focused pane, when it is a chat (the drawer's owner).
    pub(super) fn focused_chat(&self) -> Option<Pane> {
        let id = self.focused.as_ref()?;
        self.config()
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .find(|p| &p.id == id && p.view == PaneView::Chat && !self.as_terminal.contains(id))
            .cloned()
    }

    /// The keyboard is in a chat's drawer terminal.
    pub(super) fn drawer_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focused_chat()
            .and_then(|p| self.terminals.get(&drawer_pane_id(&p.id)))
            .is_some_and(|v| v.focus_handle(cx).contains_focused(window, cx))
    }

    /// Ctrl+` / Ctrl+J: shows or hides the focused chat's drawer; false when no chat is
    /// focused (the key then goes on to where it was pressed).
    pub(super) fn toggle_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(chat) = self.focused_chat() else {
            return false;
        };
        let open = !chat.drawer.is_some_and(|d| d.open);
        if open {
            self.show_drawer(&chat, window, cx);
        } else {
            self.set_drawer_open(&chat.id, false, cx);
            self.focus_pane_view(&chat.id, window, cx);
        }
        cx.notify();
        true
    }

    /// Shows a chat's drawer and gives its terminal the keyboard.
    pub(super) fn show_drawer(&mut self, chat: &Pane, window: &mut Window, cx: &mut Context<Self>) {
        self.set_drawer_open(&chat.id, true, cx);
        let pty = drawer_pane_id(&chat.id);
        // A shell that ended (exit, or it ended while Wraithgrid was closed) starts anew.
        if self
            .terminals
            .get(&pty)
            .is_some_and(|v| v.read(cx).ended().is_some())
        {
            self.end_drawer_view(&chat.id);
        }
        let view = self.drawer_view(chat, cx);
        window.focus(&view.focus_handle(cx), cx);
    }

    /// Saves a drawer's height (release, double-click, arrow keys).
    fn set_drawer_height(&mut self, chat_id: &str, height: f32, cx: &mut Context<Self>) {
        let id = chat_id.to_string();
        self.update(cx, |c| {
            if let Some(p) = c
                .workspaces
                .iter_mut()
                .flat_map(|w| w.panes.iter_mut())
                .find(|p| p.id == id)
            {
                let open = p.drawer.is_some_and(|d| d.open);
                p.drawer = Some(PaneDrawer {
                    open,
                    height: height.round() as u32,
                });
            }
        });
        cx.notify();
    }

    /// The drag let go: the height it reached is saved, and the shell gets its new size once.
    fn commit_drawer_drag(&mut self, cx: &mut Context<Self>) {
        if let Some((id, h)) = self.drawer_drag.take() {
            self.set_drawer_height(&id, h, cx);
        }
    }

    fn set_drawer_open(&mut self, chat_id: &str, open: bool, cx: &mut Context<Self>) {
        let id = chat_id.to_string();
        self.update(cx, |c| {
            if let Some(p) = c
                .workspaces
                .iter_mut()
                .flat_map(|w| w.panes.iter_mut())
                .find(|p| p.id == id)
            {
                let height = p.drawer.map_or(DRAWER_HEIGHT_DEFAULT, |d| d.height);
                p.drawer = Some(PaneDrawer { open, height });
            }
        });
    }

    /// The drawer's terminal: a plain shell in the chat's folder, made (attached or started)
    /// the first time.
    fn drawer_view(&mut self, chat: &Pane, cx: &mut Context<Self>) -> Entity<TerminalView> {
        let shell = Pane {
            id: drawer_pane_id(&chat.id),
            account_id: None,
            args: vec![],
            shell: true,
            resume: false,
            has_conversation: false,
            view: PaneView::Terminal,
            drawer: None,
            ..chat.clone()
        };
        self.terminal(&shell, cx)
    }

    /// Forgets the drawer's view and ends its shell in the host.
    pub(super) fn end_drawer_view(&mut self, chat_id: &str) {
        let pty = drawer_pane_id(chat_id);
        self.host_for(&pty).kill(&pty);
        self.router.unregister(&pty);
        self.terminals.remove(&pty);
        self.stop_sent.remove(&pty);
        self.drawer_jobs.remove(&pty);
        self.drawer_grips.remove(chat_id);
    }

    /// The trash icon (and closing the chat): the shell ends and the drawer hides.
    pub(super) fn kill_drawer(
        &mut self,
        chat_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_drawer_view(chat_id);
        self.set_drawer_open(chat_id, false, cx);
        self.focus_pane_view(chat_id, window, cx);
        cx.notify();
    }

    /// Sends Ctrl+C to what runs in a pty (a drawer or a terminal pane); Force stop is
    /// offered if it is still running `FORCE_AFTER` later.
    pub(super) fn stop_process(&mut self, pty: &str, cx: &mut Context<Self>) {
        self.host_for(pty).write(pty, "\x03");
        self.stop_sent.insert(pty.to_string(), Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(FORCE_AFTER + Duration::from_millis(50))
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// The job running in a local pty's terminal, read now; None at the prompt, on another
    /// machine or on Windows.
    pub(super) fn job_of(&mut self, pty: &str) -> Option<i32> {
        if self.machine_of_pane(pty).is_some() {
            return None;
        }
        foreground_job(self.pids.get(pty)?)
    }

    /// Force stop: the job's process group gets SIGTERM, then SIGKILL; the shell stays.
    pub(super) fn force_stop(&mut self, pty: &str, cx: &mut Context<Self>) {
        self.stop_sent.remove(pty);
        #[cfg(unix)]
        if let Some(pgid) = self.job_of(pty) {
            force_stop_group(pgid);
        }
        cx.notify();
    }

    /// The palette closed on Stop / Force stop: the keyboard goes back to that terminal (a
    /// drawer's, not its chat's message box).
    pub(super) fn focus_pty(&mut self, pty: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.on_next_frame(window, move |this, window, cx| {
            if let Some(view) = this.terminals.get(&pty) {
                window.focus(&view.focus_handle(cx), cx);
            }
        });
        cx.notify();
    }

    /// Stop was sent long enough ago and the job still runs: Force stop can be offered.
    pub(super) fn force_due(&self, pty: &str, job: bool) -> bool {
        job && self
            .stop_sent
            .get(pty)
            .is_some_and(|t| t.elapsed() >= FORCE_AFTER)
    }

    /// What "Stop running process" acts on: the focused chat's live drawer, else the focused
    /// terminal pane; its pty id and a name for the palette.
    pub(super) fn stop_target(&self) -> Option<(String, String)> {
        if let Some(chat) = self.focused_chat() {
            let pty = drawer_pane_id(&chat.id);
            return self
                .terminals
                .contains_key(&pty)
                .then(|| (pty, t!("{title}’s terminal", title = chat.title)));
        }
        let id = self.focused.clone()?;
        self.terminals
            .contains_key(&id)
            .then(|| (id.clone(), t!("the focused terminal").to_string()))
    }

    /// The drawer under a chat, while it is open: its bar (Terminal, Stop / Force stop, kill,
    /// hide) over the shell.
    pub(super) fn drawer(
        &mut self,
        chat: &Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let saved = chat.drawer.filter(|d| d.open)?;
        let view = self.drawer_view(chat, cx);
        let pty = drawer_pane_id(&chat.id);
        if view.focus_handle(cx).contains_focused(window, cx) {
            self.focused = Some(chat.id.clone());
        }
        let p = pal(cx);
        let pane_h = self
            .pane_bounds
            .borrow()
            .get(&chat.id)
            .map_or(0., |b| f32::from(b.size.height));
        let clamp = move |h: f32| drawer_height(h.max(0.).round() as u32, pane_h);
        let dragging = self
            .drawer_drag
            .as_ref()
            .filter(|(id, _)| id == &chat.id)
            .map(|(_, h)| *h);
        let height = dragging.unwrap_or_else(|| {
            drawer_height(saved.height.min(DRAWER_HEIGHT_SAVED_MAX as u32), pane_h)
        });
        let grip_focus = self
            .drawer_grips
            .entry(chat.id.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let grip_on = dragging.is_some() || grip_focus.is_focused(window);
        let ended = view.read(cx).ended().is_some();
        let remote = self.machine_of_pane(&pty).is_some();
        let job = self.drawer_jobs.contains_key(&pty);
        // Where it can be told, Stop shows only while a job runs in it.
        let can_stop = !ended && (job || remote || !CAN_TELL);
        let force = !ended && !remote && CAN_TELL && self.force_due(&pty, job);
        let hide_hint = self.hint(wraithgrid_core::types::ShortcutId::DrawerAlt);
        let bar_btn = |bid: String, g: Glyph, tip: String| {
            div()
                .id(SharedString::from(bid))
                .a11y_button(tip.clone())
                .flex_none()
                .size(z(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .child(crate::motion::glow(None, p.raise, crate::tokens::r2()))
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(small(g, p.mu, p.bg))
        };
        let text_btn = |bid: String, label: &'static str, tip: String, color: Hsla| {
            div()
                .id(SharedString::from(bid))
                .a11y_button(tip.clone())
                .flex_none()
                .h(z(24.))
                .px(z(8.))
                .flex()
                .items_center()
                .gap(z(5.))
                .rounded(crate::tokens::r2())
                .text_size(z(12.))
                .text_color(color)
                .cursor_pointer()
                .child(crate::motion::glow(None, p.raise, crate::tokens::r2()))
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(small(Glyph::Stop, color, p.bg))
                .child(label)
        };
        // `.pdrawer-bar`: 28px, padding 0 6 0 14, 11.5px `--fa`, 24px buttons 2px apart.
        let bar = div()
            .flex_none()
            .h(z(28.))
            .pl(z(14.))
            .pr(z(6.))
            .flex()
            .items_center()
            .gap(z(2.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(z(12.))
                    .text_color(p.fa)
                    .child(if ended {
                        t!("Terminal · the shell ended").to_string()
                    } else {
                        t!("Terminal").to_string()
                    }),
            )
            .when(can_stop && !force, |d| {
                let pty = pty.clone();
                d.child(
                    text_btn(
                        format!("drawer-stop-{}", chat.id),
                        t!("Stop"),
                        t!("Stop what runs in it (Ctrl+C)").into(),
                        p.mu,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.stop_process(&pty, cx))),
                )
            })
            .when(force, |d| {
                let pty = pty.clone();
                d.child(
                    text_btn(
                        format!("drawer-force-{}", chat.id),
                        t!("Force stop"),
                        t!("Still running: end it (SIGTERM, then SIGKILL); the shell stays").into(),
                        p.err,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.force_stop(&pty, cx))),
                )
            })
            .child({
                let id = chat.id.clone();
                bar_btn(
                    format!("drawer-kill-{}", chat.id),
                    Glyph::Trash,
                    t!("Kill the terminal (ends its shell)").into(),
                )
                .on_click(cx.listener(move |this, _, window, cx| this.kill_drawer(&id, window, cx)))
            })
            .child({
                let id = chat.id.clone();
                bar_btn(
                    format!("drawer-hide-{}", chat.id),
                    Glyph::Close,
                    t!(
                        "Hide the terminal ({hide_hint}); its shell keeps running",
                        hide_hint = hide_hint
                    ),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_drawer_open(&id, false, cx);
                    this.focus_pane_view(&id, window, cx);
                    cx.notify();
                }))
            });
        // `.pdrawer-grip`: a 6px strip over the top hairline; the line turns `--line2` while
        // hovered, focused or held. Drag (180px … 75% of the pane, saved on release),
        // double-click back to 280, ArrowUp / ArrowDown by 20px.
        let grip = {
            let (up_id, dbl_id) = (chat.id.clone(), chat.id.clone());
            let group: SharedString = format!("drawer-grip-{}", chat.id).into();
            div()
                .id(SharedString::from(format!("drawer-grip-{}", chat.id)))
                .group(group.clone())
                .role(Role::Splitter)
                .aria_label(t!("Resize the terminal"))
                .track_focus(&grip_focus)
                .absolute()
                .top(px(-1.))
                .left_0()
                .right_0()
                .h(cpx(6.))
                .cursor_row_resize()
                .tooltip(|window, cx| {
                    crate::tooltip::tip(t!("Drag to resize, double-click to reset"))
                        .build(window, cx)
                })
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(1.))
                        .when(grip_on, |d| d.bg(p.line2))
                        .group_hover(group, |s| s.bg(p.line2)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        if e.click_count == 2 {
                            this.drawer_drag = None;
                            this.set_drawer_height(&dbl_id, DRAWER_HEIGHT_DEFAULT as f32, cx);
                        }
                    }),
                )
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                    let step = match e.keystroke.key.as_str() {
                        "up" => KEY_STEP,
                        "down" => -KEY_STEP,
                        _ => return,
                    };
                    cx.stop_propagation();
                    this.set_drawer_height(&up_id, clamp(height + step), cx);
                }))
                .on_drag(DrawerResize, |r, _, _, cx| cx.new(|_| r.clone()))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.commit_drawer_drag(cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.commit_drawer_drag(cx)),
                )
        };
        let drag_id = chat.id.clone();
        Some(
            div()
                .id(SharedString::from(format!("drawer-{}", chat.id)))
                .relative()
                .flex_none()
                .h(px(height))
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(p.line)
                .bg(p.bg)
                .on_drag_move(
                    cx.listener(move |this, e: &DragMoveEvent<DrawerResize>, _, cx| {
                        let h = f32::from(e.bounds.bottom() - e.event.position.y);
                        this.drawer_drag = Some((drag_id.clone(), clamp(h)));
                        cx.notify();
                    }),
                )
                .child(bar)
                // `.pdrawer-term`: 14px in from the left like the bar (the terminal pads 6 itself).
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.))
                        .pl(z(8.))
                        .overflow_hidden()
                        .child(view),
                )
                .child(grip)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::drawer_height;

    #[test]
    fn drawer_height_keeps_the_minimum_and_three_quarters() {
        assert_eq!(drawer_height(280, 0.), 280.);
        assert_eq!(drawer_height(100, 0.), 180.);
        assert_eq!(drawer_height(280, 800.), 280.);
        assert_eq!(drawer_height(900, 800.), 600.);
        // Too short for both: the 75%.
        assert_eq!(drawer_height(280, 200.), 150.);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_job_for_a_process_that_is_gone() {
        assert_eq!(super::foreground_job(i64::from(i32::MAX)), None);
    }
}
