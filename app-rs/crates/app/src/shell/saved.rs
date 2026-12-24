//! Using saved prompts and commands (#279): the window's side. It finds what `{{branch}}`,
//! `{{file}}` and `{{selection}}` stand for, asks for the rest, then puts a prompt in the chat's
//! message box and types a command in a terminal. Everything goes by the pane, never by its
//! account or CLI, so the same items work in every chat and after a switch.

use gpui_kit::base::TextSelection;
use gpui_kit::*;
use wraithgrid_core::config::{drawer_pane_id, Pane, Settings};
use wraithgrid_core::pane_env::Os;
use wraithgrid_core::paths::{expand_home, home_dir};
use wraithgrid_core::platform::{find_on_path, resolve_pane_shell};
use wraithgrid_core::saved::{upsert, SavedItem, SavedKind, ShellKind};
use wraithgrid_core::types::PaneView;

use super::hand_over::{HandAs, HandOver};
use super::{Modal, Shell};
use crate::chat_view::saved::SavedAsk;
use crate::dialogs::{new_saved_item, Fill, FillEvent, SavedDialog, SavedEvent, SavedFill};

/// The shell new terminals on this computer run, by Settings.
fn local_shell(s: &Settings) -> ShellKind {
    let env = crate::runtime::spawn_env_now();
    let get = |k: &str| env.get(k).cloned();
    let home = home_dir().to_string_lossy().into_owned();
    resolve_pane_shell(
        Os::current(),
        &get,
        &|name| find_on_path(name, get, Os::current()),
        &|p| p.exists(),
        &expand_home(s.shell_path.trim(), &home),
        &s.shell_args,
    )
    .map_or(ShellKind::Other, |c| {
        ShellKind::of(&c.file.to_string_lossy())
    })
}

impl Shell {
    pub(super) fn saved_ask(
        &mut self,
        pane_id: &str,
        ask: &SavedAsk,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ask {
            SavedAsk::Run(id) => self.run_saved(id, Some(pane_id), window, cx),
            SavedAsk::New(text) => self.open_saved(Some(text.clone()), window, cx),
            SavedAsk::Manage => self.open_saved(None, window, cx),
        }
    }

    /// The list of saved items; with a text, the form to save it as a prompt.
    pub(super) fn open_saved(
        &mut self,
        text: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let config = self.config().clone();
        let first = text.map(|t| new_saved_item(SavedKind::Prompt, t));
        let dialog = cx.new(|cx| SavedDialog::new(&config, first, window, cx));
        cx.subscribe_in(&dialog, window, |this, d, e: &SavedEvent, window, cx| {
            match e {
                SavedEvent::Close => return this.close_modal(window, cx),
                SavedEvent::Save(item) => {
                    let item = item.clone();
                    let mut kept = true;
                    this.update(cx, |c| kept = upsert(&mut c.settings.saved_prompts, item));
                    if !kept {
                        this.saved_note("The list is full. Delete one first.".into(), cx);
                    }
                }
                SavedEvent::Remove(id) => {
                    this.update(cx, |c| c.settings.saved_prompts.retain(|i| i.id != *id))
                }
            }
            let items = this.config().settings.saved_prompts.clone();
            d.update(cx, |d, cx| d.set_items(items, cx));
        })
        .detach();
        self.close_menus(cx);
        self.modal = Some(Modal::Account(dialog.into()));
        cx.notify();
    }

    fn saved_note(&mut self, body: String, cx: &mut Context<Self>) {
        let pane = self.focused.clone().unwrap_or_default();
        self.show_toast(&pane, "Saved prompts and commands".into(), body, cx);
    }

    /// Uses a saved item in `pane`, the focused one when None: at once when everything it needs
    /// is known, else after asking.
    pub(super) fn run_saved(
        &mut self,
        id: &str,
        pane: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.modal = None;
        let config = self.config();
        let found = config.settings.saved_prompts.iter().find(|i| i.id == id);
        let Some(item) = found.cloned() else {
            return self.close_modal(window, cx);
        };
        let want = pane.map(String::from).or_else(|| self.focused.clone());
        let pane = config
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .find(|p| Some(&p.id) == want.as_ref())
            .cloned();
        let remote = match &pane {
            Some(p) => self.machine_of_pane(&p.id).is_some(),
            None => self.config().active().machine_id.is_some(),
        };
        let shell = if item.kind == SavedKind::Prompt || remote {
            // A machine's shell is a Unix one (hosts run on Linux).
            ShellKind::Unix
        } else {
            local_shell(&self.config().settings)
        };
        let fill = Fill {
            known: self.saved_values(&item, pane.as_ref(), window, cx),
            item,
            shell,
        };
        match fill.ready() {
            Ok(text) => self.use_saved(&fill.item, text, pane.as_ref(), window, cx),
            Err(e) if fill.fields().is_empty() => {
                self.close_modal(window, cx);
                self.saved_note(e, cx);
            }
            Err(_) => {
                let item = fill.item.clone();
                let dialog = cx.new(|cx| SavedFill::new(fill, window, cx));
                cx.subscribe_in(
                    &dialog,
                    window,
                    move |this, _, e: &FillEvent, window, cx| match e {
                        FillEvent::Cancel => this.close_modal(window, cx),
                        FillEvent::Go(text) => {
                            this.use_saved(&item, text.clone(), pane.as_ref(), window, cx)
                        }
                    },
                )
                .detach();
                self.modal = Some(Modal::Account(dialog.into()));
                cx.notify();
            }
        }
    }

    /// What is known here of the placeholders Wraithgrid fills in.
    fn saved_values(
        &self,
        item: &SavedItem,
        pane: Option<&Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(String, String)> {
        let Some(pane) = pane else { return vec![] };
        let chat = self.chats.get(&pane.id).map(|c| c.read(cx));
        let chat_open = chat.is_some();
        let branch = self
            .git_heads
            .get(&pane.cwd)
            .filter(|g| g.repo)
            .and_then(|g| g.branch.clone());
        // A file named like an option must not be read as one.
        let file = chat.and_then(|c| c.file_at_hand(cx)).map(|f| {
            if item.kind == SavedKind::Command && f.starts_with('-') {
                format!("./{f}")
            } else {
                f
            }
        });
        let selected = chat.and_then(|c| c.selected_text()).or_else(|| {
            [pane.id.clone(), drawer_pane_id(&pane.id)]
                .iter()
                .find_map(|id| self.terminals.get(id)?.read(cx).selected_text())
        });
        // Still selected in the chat after a scroll took its Reply button away.
        let selection = selected.or_else(|| {
            let on = chat_open && TextSelection::has_selection(window, cx);
            on.then(|| TextSelection::selected_text(window, cx))
        });
        [("branch", branch), ("file", file), ("selection", selection)]
            .into_iter()
            .filter_map(|(name, v)| {
                let v = v.filter(|v| !v.trim().is_empty())?;
                Some((name.to_string(), v))
            })
            .collect()
    }

    fn use_saved(
        &mut self,
        item: &SavedItem,
        text: String,
        pane: Option<&Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The pane may have closed while the values were asked for.
        let pane = pane.filter(|p| self.pane_is_open(&p.id));
        match item.kind {
            SavedKind::Prompt => self.insert_prompt(item, text, pane, window, cx),
            SavedKind::Command => {
                self.close_modal(window, cx);
                self.type_command(item, text, pane, window, cx)
            }
        }
    }

    fn pane_is_open(&self, id: &str) -> bool {
        let mut panes = self.config().workspaces.iter().flat_map(|w| &w.panes);
        panes.any(|p| p.id == id)
    }

    fn folder_for_saved(&self, pane: Option<&Pane>) -> String {
        pane.map(|p| p.cwd.clone())
            .or_else(|| self.config().active().project_folder())
            .unwrap_or_else(|| self.config().settings.default_cwd.clone())
    }

    /// In the chat's box, after what is typed there; set to send at once, it goes when it is
    /// all there is, so a draft is never sent along with it.
    fn insert_prompt(
        &mut self,
        item: &SavedItem,
        text: String,
        pane: Option<&Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = pane.filter(|p| p.view == PaneView::Chat && !self.as_terminal.contains(&p.id));
        let to = HandOver {
            folder: self.folder_for_saved(pane),
            pane: chat.map(|p| p.id.clone()),
            text: text.clone(),
            how: HandAs::Text,
        };
        let done = self.hand_over(&to, window, cx);
        // After it: the keyboard goes to the chat that took the text, not back to a terminal.
        self.close_modal(window, cx);
        match done {
            Ok(id) => {
                if let Some(chat) = self.chats.get(&id).cloned().filter(|_| item.send) {
                    chat.update(cx, |c, cx| c.send_if_only(&text, window, cx));
                }
            }
            Err(e) => self.saved_note(e, cx),
        }
    }

    /// Whether a saved command can go to this terminal: no program there would get it instead,
    /// and one that runs at once finds an empty prompt, so it never enters what was only typed.
    /// Where that can't be told, one that runs at once doesn't.
    fn terminal_is_free(&mut self, pty: &str, run: bool, cx: &App) -> bool {
        if self.job_of(pty).is_some() {
            return false;
        }
        let Some(view) = self.terminals.get(pty).cloned() else {
            // Not shown yet: a new shell, or one from before whose prompt isn't known.
            return !run || !self.states.contains_key(pty);
        };
        let view = view.read(cx);
        if view.ended().is_some() {
            return true;
        }
        let known = super::drawer::CAN_TELL && self.pids.contains_key(pty);
        !view.full_screen() && (!run || (known && !view.line_open()))
    }

    /// In the focused terminal, or a chat's own terminal under it; a new one in that folder when
    /// there is none or it isn't free.
    fn type_command(
        &mut self,
        item: &SavedItem,
        input: String,
        pane: Option<&Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = pane.filter(|p| p.view == PaneView::Chat && !self.as_terminal.contains(&p.id));
        let pty = match (chat, pane) {
            (Some(c), _) => Some(drawer_pane_id(&c.id)),
            (None, Some(p)) if p.shell => Some(p.id.clone()),
            _ => None,
        };
        let free = pty.filter(|id| self.terminal_is_free(id, item.send, cx));
        let view = free.as_ref().and_then(|id| self.terminals.get(id)).cloned();
        let live = view.filter(|v| v.read(cx).ended().is_none());
        match (free, chat, live) {
            (Some(pty), Some(chat), live) => {
                if live.is_none() {
                    self.states.remove(&pty);
                }
                self.show_drawer(chat, window, cx);
                self.focus_pty(pty.clone(), window, cx);
                match live {
                    Some(view) => view.update(cx, |v, _| v.type_input(&input)),
                    None => self.type_when_ready(pty, input, cx),
                }
            }
            (Some(_), None, Some(view)) => view.update(cx, |v, _| v.type_input(&input)),
            _ => {
                let cwd = self.folder_for_saved(pane);
                let ws = pane
                    .and_then(|p| {
                        let mut all = self.config().workspaces.iter();
                        all.find(|w| w.panes.iter().any(|x| x.id == p.id))
                    })
                    .unwrap_or_else(|| self.config().active())
                    .id
                    .clone();
                let id = self.add_pane(Some(ws.clone()), None, cwd, vec![], true, false, cx);
                let (pid, title) = (id.clone(), item.name.clone());
                self.update(cx, |c| {
                    let mut panes = c.workspaces.iter_mut().flat_map(|w| w.panes.iter_mut());
                    if let Some(p) = panes.find(|p| p.id == pid) {
                        p.title = title;
                    }
                });
                self.reveal_chat(&ws, &id, window, cx);
                self.type_when_ready(id, input, cx);
            }
        }
    }

    /// Debug builds: `WRAITHGRID_OPEN=saved` opens the list, `saved-new` the form.
    pub(super) fn open_saved_from_env(
        &mut self,
        what: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = (what == "saved-new").then(|| "Review {{branch}} for bugs.".to_string());
        self.open_saved(text, window, cx);
    }
}
