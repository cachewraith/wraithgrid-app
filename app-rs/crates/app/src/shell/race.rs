//! Race this prompt, the window's side (#195; the store's `startRace`, `openRace`,
//! `keepRaceRunner`, `discardRaceRunners`, `finishRace`, `openRunnerPreview`): worktrees from
//! one commit, a chat per runner that gets the prompt once its worktree is set up, the Race
//! page, keeping one and cleaning up.

use crate::tokens::cpx;
use gpui_kit::*;
use wraithgrid_core::config::WorktreePort;
use wraithgrid_core::paths::{contract_home, home_dir, new_worktrees_root, resolve_user_path};
use wraithgrid_core::types::{ChatMode, PaneView};
use wraithgrid_git::{
    add_worktree_from, discard_runner, head_commit, keep_runner, GitCli, KeepHow, WorktreeFrom,
};
use wraithgrid_i18n::t;

use super::{Modal, Shell};
use crate::a11y::A11y as _;
use crate::dialogs::{RaceDialog, RaceDialogEvent, RaceTarget};
use crate::race::{
    assign_port, race_branch, race_slug, races_of, setup_worktree, Race, RaceBase, Runner,
    RunnerStats, RACES_MAX,
};
use crate::race_view::{KeepPick, RaceView, RaceViewEvent, RunnerRow};

impl Shell {
    /// "Race this prompt…": for the focused chat (its folder and account), the prompt typed.
    pub(super) fn open_race_dialog(
        &mut self,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.blocked.is_some() {
            return;
        }
        let c = self.config().clone();
        let ws = c.active();
        let pane = self
            .focused
            .as_ref()
            .and_then(|f| ws.panes.iter().find(|p| &p.id == f));
        let cwd = pane
            .map(|p| p.cwd.clone())
            .or_else(|| ws.project_folder())
            .unwrap_or_else(|| c.settings.default_cwd.clone());
        let from = pane.and_then(|p| p.account_id.clone());
        let (ws_id, remote) = (ws.id.clone(), ws.machine_id.is_some());
        let worktree = ws.worktree_port(&cwd, &home_dir()).is_some();
        let dialog = cx
            .new(|cx| RaceDialog::new(&c, cwd.clone(), worktree, from, prompt, remote, window, cx));
        cx.subscribe_in(
            &dialog,
            window,
            move |this, d, e: &RaceDialogEvent, window, cx| match e {
                RaceDialogEvent::Cancel => this.close_modal(window, cx),
                RaceDialogEvent::Start {
                    prompt,
                    targets,
                    mode,
                } => this.start_race(
                    ws_id.clone(),
                    cwd.clone(),
                    prompt.clone(),
                    *mode,
                    targets
                        .iter()
                        .map(|t| RaceTarget {
                            account: t.account.clone(),
                            model: t.model.clone(),
                        })
                        .collect(),
                    d.clone(),
                    cx,
                ),
            },
        )
        .detach();
        self.modal = Some(Modal::Race(dialog));
        cx.notify();
    }

    /// Debug builds (`WRAITHGRID_OPEN=race|race-page`): the dialog with
    /// `WRAITHGRID_RACE_PROMPT` typed, or the page of the project's newest race, once the
    /// chats are up.
    pub(super) fn open_race_from_env(
        &mut self,
        what: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = what == "race-page";
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(1500))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if page {
                    let ws = this.config().active_workspace.clone();
                    if let Some(r) = this.races_in(&ws).last() {
                        let id = r.id.clone();
                        this.open_race(&id, window, cx);
                    }
                } else {
                    let prompt = std::env::var("WRAITHGRID_RACE_PROMPT").unwrap_or_default();
                    this.open_race_dialog(prompt, window, cx);
                }
            });
        })
        .detach();
    }

    /// `startRace`: the commit to start from, a `race/<slug>-<n>` worktree per runner from it
    /// (all undone when one fails), then a chat each, set up and sent the prompt.
    #[allow(clippy::too_many_arguments)]
    fn start_race(
        &mut self,
        ws_id: String,
        cwd: String,
        prompt: String,
        mode: Option<ChatMode>,
        targets: Vec<RaceTarget>,
        dialog: Entity<RaceDialog>,
        cx: &mut Context<Self>,
    ) {
        if targets
            .iter()
            .any(|t| self.config().account(&t.account).is_none())
        {
            return dialog.update(cx, |d, cx| {
                d.failed(t!("An account of this race was removed.").into(), cx)
            });
        }
        let home = home_dir();
        let dir = resolve_user_path(&cwd, &home);
        let slug = race_slug(&prompt);
        let n = targets.len();
        let chosen = self.worktree_folder();
        let this = self.lead().at(&self.id);
        cx.spawn(async move |_, cx| {
            let made = cx
                .background_spawn(async move {
                    let git = GitCli::default();
                    let (branch, sha) = head_commit(&git, &dir)?;
                    let root = new_worktrees_root(&home, &chosen)?;
                    let mut made: Vec<(String, std::path::PathBuf)> = vec![];
                    let mut next = 1;
                    for _ in 0..n {
                        let mut last = Err(String::new());
                        while next < 50 {
                            let b = race_branch(&slug, next);
                            next += 1;
                            last = add_worktree_from(
                                &git,
                                &dir,
                                &b,
                                &root,
                                false,
                                WorktreeFrom::New,
                                Some(&sha),
                            )
                            .map(|d| (b, d));
                            match &last {
                                Err(e)
                                    if ["exist", "checked out", "used"]
                                        .iter()
                                        .any(|w| e.to_lowercase().contains(w)) =>
                                {
                                    continue
                                }
                                _ => break,
                            }
                        }
                        match last {
                            Ok(m) => made.push(m),
                            Err(e) => {
                                // Nothing half-made stays behind.
                                for (_, d) in &made {
                                    let _ = discard_runner(&git, d, true);
                                }
                                return Err(e);
                            }
                        }
                    }
                    Ok((branch, sha, made))
                })
                .await;
            let _ = this
                .finish(cx, |this, window, cx| match made {
                    Err(e) => dialog.update(cx, |d, cx| d.failed(e, cx)),
                    Ok((branch, sha, made)) => {
                        if matches!(this.modal, Some(Modal::Race(_))) {
                            this.close_modal(window, cx);
                        }
                        this.add_runners(ws_id, cwd, prompt, mode, branch, sha, targets, made, cx);
                    }
                })
                .await;
        })
        .detach();
    }

    /// The runners' chats, ports and the race record, then each worktree's setup and prompt.
    #[allow(clippy::too_many_arguments)]
    fn add_runners(
        &mut self,
        ws_id: String,
        cwd: String,
        prompt: String,
        mode: Option<ChatMode>,
        branch: Option<String>,
        sha: String,
        targets: Vec<RaceTarget>,
        made: Vec<(String, std::path::PathBuf)>,
        cx: &mut Context<Self>,
    ) {
        let home = home_dir();
        let home_s = home.to_string_lossy().into_owned();
        if self.config().active_workspace != ws_id {
            self.select_workspace(ws_id.clone(), cx);
        }
        let setup = self
            .config()
            .workspaces
            .iter()
            .find(|w| w.id == ws_id)
            .map(|w| w.worktree_setup.clone())
            .unwrap_or_default();
        let mut runners = vec![];
        for (i, (target, (b, d))) in targets.into_iter().zip(made).enumerate() {
            let dir = contract_home(&d.to_string_lossy(), &home_s);
            let taken: Vec<u16> = self
                .config()
                .workspaces
                .iter()
                .flat_map(|w| &w.worktree_ports)
                .map(|p| p.port)
                .collect();
            let port = assign_port(setup.base_port, &taken);
            let name = self
                .config()
                .account(&target.account)
                .map_or_else(|| "runner".to_string(), |a| a.name.clone());
            let pane = self.add_pane(
                Some(ws_id.clone()),
                Some(target.account.clone()),
                dir.clone(),
                vec![],
                false,
                true,
                cx,
            );
            let (pid, model, wid, dir2) = (
                pane.clone(),
                target.model.clone(),
                ws_id.clone(),
                dir.clone(),
            );
            self.update(cx, |c| {
                for p in c
                    .workspaces
                    .iter_mut()
                    .flat_map(|w| w.panes.iter_mut())
                    .filter(|p| p.id == pid)
                {
                    p.title = format!("#{} {name}", i + 1);
                    if model.is_some() {
                        p.model = model.clone();
                    }
                    // `chatMode: mode ?? settings.chatMode`.
                    p.chat_mode = mode.or(c.settings.chat_mode);
                }
                if let (Some(port), Some(w)) = (port, c.workspaces.iter_mut().find(|w| w.id == wid))
                {
                    w.worktree_ports.push(WorktreePort {
                        dir: dir2.clone(),
                        port,
                    });
                    let over = w.worktree_ports.len().saturating_sub(64);
                    w.worktree_ports.drain(..over);
                }
            });
            runners.push(Runner {
                id: format!("r{}", i + 1),
                pane_id: pane.clone(),
                account_id: target.account,
                model: target.model,
                branch: b,
                dir: dir.clone(),
            });
            // Set up, then the prompt (`firstMessages` waits for the setup).
            let (from, to, setup, text) = (
                resolve_user_path(&cwd, &home),
                d,
                setup.clone(),
                prompt.clone(),
            );
            let this = self.lead().holding(&pane);
            cx.spawn(async move |_, cx| {
                let note = cx
                    .background_spawn(async move { setup_worktree(&from, &to, &setup, port) })
                    .await;
                let _ = this
                    .finish(cx, |this, window, cx| {
                        this.race_first_message(pane, note, text, window, cx)
                    })
                    .await;
            })
            .detach();
        }
        let race = Race {
            id: wraithgrid_core::ids::new_id("race"),
            prompt,
            created_at: wraithgrid_usage::now_ms(),
            base: RaceBase { cwd, branch, sha },
            runners,
            kept_id: None,
        };
        let v = race.to_value();
        self.update(cx, |c| {
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws_id) {
                w.races.push(v);
                let over = w.races.len().saturating_sub(RACES_MAX);
                w.races.drain(..over);
            }
        });
        cx.notify();
    }

    /// The setup's note in the runner's chat, then the prompt, once its chat view is up.
    fn race_first_message(
        &mut self,
        pane: String,
        note: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(chat) = self.chats.get(&pane) else {
            // Its chat view isn't made yet (a page covers the grid): try again shortly, for a
            // while, as long as the pane is there.
            let this = self.lead().holding(&pane);
            cx.spawn(async move |_, cx| {
                for _ in 0..100 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(100))
                        .await;
                    let Ok(state) = this.update(cx, |this, _| {
                        let open = this
                            .config()
                            .workspaces
                            .iter()
                            .flat_map(|w| &w.panes)
                            .any(|p| p.id == pane);
                        (open, this.chats.contains_key(&pane))
                    }) else {
                        return;
                    };
                    match state {
                        (false, _) => return,
                        (true, true) => {
                            let _ = this
                                .finish(cx, |this, window, cx| {
                                    this.race_first_message(pane, note, text, window, cx)
                                })
                                .await;
                            return;
                        }
                        (true, false) => {}
                    }
                }
            })
            .detach();
            return;
        };
        chat.update(cx, |c, cx| {
            if let Some(err) = note.strip_prefix('!') {
                c.add_notice(wraithgrid_chat::ItemLevel::Error, err, cx);
            } else if !note.is_empty() {
                c.add_notice(wraithgrid_chat::ItemLevel::Info, &note, cx);
            }
            c.send_now(&text, window, cx);
        });
    }

    fn races_in(&self, ws_id: &str) -> Vec<Race> {
        self.config()
            .workspaces
            .iter()
            .find(|w| w.id == ws_id)
            .map(|w| races_of(&w.races))
            .unwrap_or_default()
    }

    /// Where a race is: its project and record.
    fn find_race(&self, race_id: &str) -> Option<(String, Race)> {
        self.config().workspaces.iter().find_map(|w| {
            races_of(&w.races)
                .into_iter()
                .find(|r| r.id == race_id)
                .map(|r| (w.id.clone(), r))
        })
    }

    /// The page's rows: each runner's account, status, PORT and what its turns took.
    fn race_rows(&self, ws_id: &str, race: &Race, cx: &App) -> Vec<RunnerRow> {
        let c = self.config();
        let ws = c.workspaces.iter().find(|w| w.id == ws_id);
        let home = home_dir();
        race.runners
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let account = c.account(&r.account_id);
                let open = c
                    .workspaces
                    .iter()
                    .flat_map(|w| &w.panes)
                    .any(|p| p.id == r.pane_id);
                let chat = self.chats.get(&r.pane_id).map(|v| v.read(cx));
                let items = chat.map(|v| v.items().to_vec()).unwrap_or_default();
                let started = chat.and_then(|v| v.thread().turn_started_at);
                let turns = items
                    .iter()
                    .any(|it| matches!(it, wraithgrid_chat::ChatItem::Turn { .. }));
                let status = if race.kept_id.as_deref() == Some(r.id.as_str()) {
                    "kept"
                } else if !open {
                    "closed"
                } else {
                    match self.pane_status(&r.pane_id) {
                        Some("running" | "background") => "working",
                        Some("approval") => "needs approval",
                        Some("login") => "sign in",
                        Some("exited") => "exited",
                        _ if turns => "done",
                        _ => "starting",
                    }
                };
                RunnerRow {
                    id: r.id.clone(),
                    n: i + 1,
                    pane: r.pane_id.clone(),
                    account: account.map_or_else(|| "removed".into(), |a| a.name.clone()),
                    cli: account.map_or_else(|| "claude".into(), |a| a.cli.as_str().to_string()),
                    model: r.model.clone(),
                    branch: r.branch.clone(),
                    dir: r.dir.clone(),
                    port: ws.and_then(|w| w.worktree_port(&r.dir, &home)),
                    status,
                    // The running turn's time is added by the page as its clock ticks.
                    stats: if items.is_empty() {
                        RunnerStats::default()
                    } else {
                        crate::race::runner_stats(&items, None)
                    },
                    started,
                }
            })
            .collect()
    }

    /// The Race page for `race_id` (`openRace`).
    pub(super) fn open_race(&mut self, race_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((ws_id, race)) = self.find_race(race_id) else {
            return;
        };
        self.side_show_grid();
        self.modal = None;
        let rows = self.race_rows(&ws_id, &race, cx);
        let view = cx.new(|cx| RaceView::new(race, rows, cx));
        let id = race_id.to_string();
        cx.subscribe_in(
            &view,
            window,
            move |this, v, e: &RaceViewEvent, window, cx| {
                this.race_event(&id, v.clone(), e, window, cx)
            },
        )
        .detach();
        window.focus(&view.focus_handle(cx), cx);
        self.race_view = Some(view);
        cx.notify();
    }

    /// The page follows its runners (statuses, turns): pushed while it is open.
    pub(super) fn refresh_race_view(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.race_view.clone() else {
            return;
        };
        let id = view.read(cx).race_id().to_string();
        match self.find_race(&id) {
            Some((ws, race)) => {
                let rows = self.race_rows(&ws, &race, cx);
                view.update(cx, |v, cx| v.set_data(race, rows, cx));
            }
            None => self.race_view = None,
        }
    }

    fn race_event(
        &mut self,
        race_id: &str,
        view: Entity<RaceView>,
        e: &RaceViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((ws_id, race)) = self.find_race(race_id) else {
            return;
        };
        match e {
            RaceViewEvent::Close => {
                self.race_view = None;
                cx.notify();
            }
            RaceViewEvent::OpenChat(pane) => {
                self.race_view = None;
                self.reveal_chat(&ws_id, pane, window, cx);
            }
            RaceViewEvent::Preview(runner) => {
                if let Some(r) = race.runner(runner).cloned() {
                    self.race_view = None;
                    self.runner_preview(
                        &ws_id,
                        &r,
                        race.runners.iter().position(|x| x.id == r.id).unwrap_or(0) + 1,
                        cx,
                    );
                }
            }
            RaceViewEvent::Keep { runner, how } => {
                self.keep_runner(ws_id, race, runner.clone(), *how, view, cx)
            }
            RaceViewEvent::Discard { runners } => {
                self.discard_runners(&ws_id, &race, runners.clone(), view, cx)
            }
            RaceViewEvent::Finish => self.finish_race(&ws_id, race_id, cx),
        }
    }

    /// `openRunnerPreview`: a preview pane in the runner's folder, "Preview #n".
    fn runner_preview(&mut self, ws_id: &str, r: &Runner, n: usize, cx: &mut Context<Self>) {
        let id = self.add_pane(
            Some(ws_id.into()),
            None,
            r.dir.clone(),
            vec![],
            true,
            false,
            cx,
        );
        self.update(cx, |c| {
            if let Some(p) = c
                .workspaces
                .iter_mut()
                .flat_map(|w| &mut w.panes)
                .find(|p| p.id == id)
            {
                p.view = PaneView::Preview;
                p.title = t!("Preview #{n}", n = n);
            }
        });
    }

    /// `keepRaceRunner`: merged or cherry-picked onto where the race began, or kept as a pane.
    #[allow(clippy::too_many_arguments)]
    fn keep_runner(
        &mut self,
        ws_id: String,
        race: Race,
        runner: String,
        how: KeepPick,
        view: Entity<RaceView>,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = race.runner(&runner).cloned() else {
            return;
        };
        let home = home_dir();
        let job = match (how, race.base.branch.clone()) {
            (KeepPick::Pane, _) => None,
            (_, None) => {
                return view.update(cx, |v, cx| {
                    v.kept(
                        Err(t!(
                        "The race began on a detached HEAD: keep it as a pane and merge by hand."
                    )
                        .into()),
                        cx,
                    )
                })
            }
            (how, Some(branch)) => {
                let (winner, target) = (
                    resolve_user_path(&r.dir, &home),
                    resolve_user_path(&race.base.cwd, &home),
                );
                let (base, msg) = (
                    race.base.sha.clone(),
                    crate::race::keep_message(&race.prompt),
                );
                let how = if how == KeepPick::Merge {
                    KeepHow::Merge
                } else {
                    KeepHow::CherryPick
                };
                Some(move || {
                    keep_runner(
                        &GitCli::default(),
                        &winner,
                        &target,
                        &branch,
                        &base,
                        how,
                        &msg,
                    )
                })
            }
        };
        let (rid, branch) = (r.id.clone(), r.branch.clone());
        let this = self.lead().at(&self.id);
        cx.spawn(async move |_, cx| {
            let done = match job {
                Some(job) => cx.background_spawn(async move { job() }).await,
                None => Ok(t!("Kept {branch} as a pane", branch = branch)),
            };
            let _ = this.update(cx, |this, cx| {
                if done.is_ok() {
                    let race_id = race.id.clone();
                    this.update(cx, |c| {
                        if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws_id) {
                            for v in w.races.iter_mut() {
                                if v.get("id").and_then(|i| i.as_str()) == Some(race_id.as_str()) {
                                    v["keptId"] = serde_json::Value::String(rid.clone());
                                }
                            }
                        }
                    });
                    this.refresh_race_view(cx);
                }
                view.update(cx, |v, cx| v.kept(done, cx));
            });
        })
        .detach();
    }

    /// `discardRaceRunners`: their chats and previews close, their worktrees and `race/…`
    /// branches go (their uncommitted files with them, as the page said); then the race ends.
    fn discard_runners(
        &mut self,
        ws_id: &str,
        race: &Race,
        ids: Vec<String>,
        view: Entity<RaceView>,
        cx: &mut Context<Self>,
    ) {
        let home = home_dir();
        let gone: Vec<Runner> = race
            .runners
            .iter()
            .filter(|r| ids.contains(&r.id))
            .cloned()
            .collect();
        for r in &gone {
            let dir = resolve_user_path(&r.dir, &home);
            let panes: Vec<String> = self
                .config()
                .workspaces
                .iter()
                .flat_map(|w| &w.panes)
                .filter(|p| {
                    p.id == r.pane_id
                        || (p.view == PaneView::Preview && resolve_user_path(&p.cwd, &home) == dir)
                })
                .map(|p| p.id.clone())
                .collect();
            for p in panes {
                self.drop_pane(&p, false, cx);
            }
        }
        let dirs: Vec<String> = gone.iter().map(|r| r.dir.clone()).collect();
        let (wid, race_id) = (ws_id.to_string(), race.id.clone());
        let this = self.lead().at(&self.id);
        cx.spawn(async move |_, cx| {
            let dirs2 = dirs.clone();
            let failed = cx
                .background_spawn(async move {
                    let git = GitCli::default();
                    dirs2
                        .iter()
                        .filter_map(|d| {
                            discard_runner(&git, &resolve_user_path(d, &home_dir()), true).err()
                        })
                        .next()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.update(cx, |c| {
                    if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == wid) {
                        w.worktree_ports.retain(|p| !dirs.contains(&p.dir));
                    }
                });
                match failed {
                    Some(e) => view.update(cx, |v, cx| v.cleaned(Err(e), cx)),
                    None => {
                        view.update(cx, |v, cx| v.cleaned(Ok(()), cx));
                        this.finish_race(&wid, &race_id, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// `finishRace`: the record goes; its chats and worktrees stay as they are.
    fn finish_race(&mut self, ws_id: &str, race_id: &str, cx: &mut Context<Self>) {
        let (w, r) = (ws_id.to_string(), race_id.to_string());
        self.update(cx, |c| {
            if let Some(ws) = c.workspaces.iter_mut().find(|x| x.id == w) {
                ws.races
                    .retain(|v| v.get("id").and_then(|i| i.as_str()) != Some(r.as_str()));
            }
        });
        self.race_view = None;
        cx.notify();
    }

    /// `RaceBar`: "Race · <prompt>", how many runners work, and Compare (the Race page).
    pub(super) fn race_bar(&self, ws_id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        use gpui_kit::component::ActiveTheme as _;
        let races = self.races_in(ws_id);
        let race = crate::race::open_race(&races)?.clone();
        let working = race
            .runners
            .iter()
            .filter(|r| matches!(self.pane_status(&r.pane_id), Some("running" | "background")))
            .count();
        let n = race.runners.len();
        let theme = cx.theme().clone();
        let id = race.id.clone();
        Some(
            div()
                .flex_none()
                .mx(cpx(6.))
                .mt(cpx(6.))
                .px(cpx(12.))
                .h(cpx(34.))
                .flex()
                .items_center()
                .gap(cpx(10.))
                .rounded(crate::tokens::r2())
                .border_1()
                .border_color(theme.border)
                .text_size(cpx(13.))
                .children(crate::icons::named(
                    "Race",
                    cpx(14.),
                    theme.muted_foreground,
                ))
                .child(div().flex_1().min_w_0().truncate().child(t!(
                    "Race · {lines}",
                    lines = race.prompt.lines().next().unwrap_or("")
                )))
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child(if working > 0 {
                            t!("{working} of {n} working", working = working, n = n)
                        } else {
                            t!("{n} runners", n = n)
                        }),
                )
                .child(
                    div()
                        .id("race-compare")
                        .a11y_button(t!("Compare"))
                        .px(cpx(10.))
                        .py(cpx(3.))
                        .rounded(crate::tokens::r2())
                        .cursor_pointer()
                        .bg(theme.secondary)
                        .child(t!("Compare"))
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.open_race(&id, window, cx)),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The palette's race rows: "Race: compare N runners" per race in the open project.
    pub(super) fn palette_races(&self) -> Vec<(String, usize, String)> {
        let ws = self.config().active_workspace.clone();
        self.races_in(&ws)
            .into_iter()
            .map(|r| (r.id, r.runners.len(), r.prompt.chars().take(80).collect()))
            .collect()
    }
}
