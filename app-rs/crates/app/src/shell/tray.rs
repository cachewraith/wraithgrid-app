//! Keep in tray (`keepInTray`, `refreshTray`, `reopenWindow` in app.ts): "Keep running" closes
//! the window but not the app, so chats mid-turn (they run in this process) and scheduled jobs
//! carry on; the tray icon says how many agents run and brings the window back. The shell
//! outlives its window and is attached again to the next one. Start in tray (`startInTray`)
//! opens no window at launch, only the icon (#259).

use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::*;

use super::Shell;
use crate::tray::{Tray, TrayCommand};

/// Start in tray: how often, and how far apart, the tray is tried before the window opens.
const TRAY_TRIES: usize = 20;
const TRAY_RETRY: Duration = Duration::from_millis(500);

impl Shell {
    /// "Keep running" from the close button. Without a tray to come back through (Linux with
    /// no StatusNotifierWatcher) the window doesn't hide: the app quits with agents kept.
    pub(super) fn keep_in_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enter_tray(cx) {
            return self.quit(true, cx);
        }
        self.flush();
        self.flush_chats(cx);
        // Screens and dialogs belong to the window that goes.
        self.modal = None;
        self.drop_settings(cx);
        self.accounts_view = None;
        self.usage_view = None;
        self.mods_view = None;
        self.scheduled_view = None;
        self.project_view = None;
        self.changes = None;
        self.app.hidden(&cx.entity());
        window.remove_window();
    }

    /// Puts the icon up and listens to it; false when there is no tray.
    fn enter_tray(&mut self, cx: &mut Context<Self>) -> bool {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let Some(tray) = Tray::show(tx) else {
            return false;
        };
        self.tray.set(Some(tray));
        let this = self.lead();
        let commands = cx.spawn(async move |_, cx| {
            while let Some(c) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.tray_command(c, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        let this = self.lead();
        let refresh = cx.spawn(async move |_, cx| loop {
            if this.update(cx, |this, cx| this.refresh_tray(cx)).is_err() {
                break;
            }
            cx.background_executor().timer(Duration::from_secs(5)).await;
        });
        self._tray_tasks.set(vec![commands, refresh]);
        true
    }

    /// Settings → Start in tray is on (and the app isn't blocked by an Electron Wraithgrid).
    pub fn starts_in_tray(&self) -> bool {
        self.blocked.is_none()
            && wraithgrid_core::prefs::flag(&self.config().settings.prefs, "startInTray")
    }

    /// Start in tray (2.16 `start_in_tray`): only the icon at launch. At login the desktop's
    /// tray may come up after the app: it is tried for 10 s, then the window opens after all.
    pub fn start_in_tray(&mut self, cx: &mut Context<Self>) {
        self.notices.write().tray_waiting = true;
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            for _ in 0..TRAY_TRIES {
                // Opened meanwhile (a second launch, a notification): nothing to wait for.
                let done = this.update(cx, |this, cx| {
                    !this.notices.read().tray_waiting || this.enter_tray(cx)
                });
                if done.unwrap_or(true) {
                    return;
                }
                cx.background_executor().timer(TRAY_RETRY).await;
            }
            let _ = this.update(cx, |this, cx| {
                if std::mem::take(&mut this.notices.write().tray_waiting) {
                    let shell = cx.entity();
                    cx.defer(move |cx| crate::open_main_window(shell, cx));
                }
            });
        })
        .detach();
    }

    pub fn in_tray(&self) -> bool {
        self.tray.read().is_some()
    }

    fn tray_command(&mut self, c: TrayCommand, cx: &mut Context<Self>) {
        match c {
            TrayCommand::Open => self.reopen_window(cx),
            TrayCommand::StopAndQuit => self.quit(false, cx),
            TrayCommand::QuitKeep => self.quit(true, cx),
        }
    }

    /// Terminal agents plus chats mid-turn (`runningAgents`); a job due within
    /// 10 s brings the window back to run it; with nothing left to keep, the app quits.
    fn refresh_tray(&mut self, cx: &mut Context<Self>) {
        let host = self.host.clone();
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            let asked = cx.background_spawn(async move { host.try_running() }).await;
            let _ = this.update(cx, |this, cx| {
                // A host that doesn't say (busy, just woken up) may have agents.
                let live = (asked.ok()).map(|r| this.agents_running(&r, cx));
                match (&*this.tray.read(), live) {
                    (Some(tray), Some(live)) => tray.set_live(live),
                    (Some(_), None) => {}
                    (None, _) => return,
                }
                if this.event_wants_window(cx) {
                    return this.reopen_window(cx);
                }
                let jobs = &this.config().schedules;
                let now = wraithgrid_usage::now_ms();
                // Electron opens a hidden window for it; GPUI can't hide one on Linux.
                if wraithgrid_schedule::soonest_run(jobs).is_some_and(|t| t <= now + 10_000) {
                    return this.reopen_window(cx);
                }
                // Started in the tray and not opened yet: it stays with nothing running.
                let on = jobs.iter().any(|j| j.enabled) || super::bots::any(cx);
                if live == Some(0)
                    && !on
                    && !this.teams.read().on()
                    && !this.notices.read().tray_waiting
                {
                    this.quit(false, cx);
                }
            });
        })
        .detach();
    }

    /// The window to the front: out of the tray, opened when Start in tray is still waiting
    /// for one, else the open window raised.
    pub(super) fn bring_window_back(&mut self, cx: &mut Context<Self>) {
        if self.in_tray() {
            return self.reopen_window(cx);
        }
        if std::mem::take(&mut self.notices.write().tray_waiting) {
            let shell = cx.entity();
            return cx.defer(move |cx| crate::open_main_window(shell, cx));
        }
        cx.activate(true);
        if let Some((_, w)) = self.lead().open() {
            let _ = w.update(cx, |_, window, _| window.activate_window());
        }
    }

    /// `reopenWindow`: the tray goes and the window comes back with this shell in it.
    pub(super) fn reopen_window(&mut self, cx: &mut Context<Self>) {
        self.notices.write().tray_waiting = false;
        if self.tray.take().is_none() {
            return;
        }
        self._tray_tasks.take();
        let shell = cx.entity();
        cx.defer(move |cx| crate::open_main_window(shell, cx));
    }

    /// A window was opened for this shell: what runs per window starts again in it, and the
    /// chat views kept from the last one listen in this one.
    pub fn attach_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let resolved = crate::theme::resolve(self.config(), crate::theme::system_dark(window));
        crate::theme::apply(&resolved, Some(window), cx);
        self.app.shown_in(&cx.entity(), window.window_handle());
        self.watch_window(window, cx);
        self.start_polling(cx);
        self.start_schedules(cx);
        self.start_events(cx);
        self.take_reveal(window, cx);
        self.take_link(window, cx);
        self.window_opened(window, cx);
        if !self.opened.replace(true) {
            self.open_host_chats(window, cx);
            return self.open_from_env(window, cx);
        }
        // Another window beside the ones open: nothing comes back from the tray.
        if self.open_windows() > 1 {
            return cx.notify();
        }
        // Idle chats are made again from their saved views (they resume on the next message);
        // busy ones keep their turn going and are listened to here.
        for (id, view) in self.chats.entries() {
            if !view.read(cx).works() {
                self.chats.remove(&id);
                view.update(cx, |c, _| c.stop_session());
            }
        }
        for (id, view) in self.chats.entries() {
            view.update(cx, |v, cx| v.attach_window(window, cx));
            self.subscribe_chat(&view, id, window, cx);
        }
        // Terminals and previews follow as they are drawn (`settle_panes`).
        cx.notify();
    }

    /// Wraithgrid launched again (`second-instance`), or with a `wraithgrid://` link: show this
    /// window, from the tray too; a link opens New project from it (links.rs).
    pub fn listen_for_second_launch(
        &mut self,
        rx: std::sync::mpsc::Receiver<crate::runtime::Launch>,
        cx: &mut Context<Self>,
    ) {
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        let this = self.lead();
        self._second_launch
            .set(Some(cx.spawn(async move |_, cx| loop {
                let rx = rx.clone();
                let got = cx
                    .background_spawn(async move { rx.lock().unwrap().recv().ok() })
                    .await;
                let Some(link) = got else {
                    break;
                };
                let shown = this.update(cx, |this, cx| {
                    let had_window = !this.in_tray() && !this.notices.read().tray_waiting;
                    this.bring_window_back(cx);
                    if let Some(link) = link {
                        this.launched_with_link(link, had_window, cx);
                    }
                });
                if shown.is_err() {
                    break;
                }
            })));
    }
}
