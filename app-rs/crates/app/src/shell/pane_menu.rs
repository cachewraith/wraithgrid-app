//! A pane's menu (`Pane.tsx`'s ContextMenu): from its ⋯ button, a right-click on its header or
//! Shift+F10. And the confirm before
//! closing a pane whose process still works (`CloseConfirm`).

use beekumi_core::layout::pane_ids;
use beekumi_core::types::{PaneView, ShortcutId, SplitDir};
use beekumi_i18n::t;
use gpui_kit::*;

use super::icons::{glyph, small, z, Glyph};
use super::menu::MenuItem;
use super::sidebar::pal;
use super::{BtnKind, Shell};
use crate::a11y::A11y as _;
use crate::branch_picker::PickerMode;

#[derive(Clone, Copy)]
enum Act {
    NewConversation,
    Resume(bool),
    ShowChanges,
    SwitchBranch,
    OpenBranch,
    NewWindow,
    Restart,
    Close,
    CloseOthers,
    Rename,
    CopyPath,
    Drawer,
    /// The same conversation in the CLI's own screen, or back as a chat.
    AsCli,
    AsChat,
    Split(SplitDir),
    NextPane,
    /// The whole chat as a document (#204).
    Export(crate::chat_view::ExportKind),
    /// "Save what this chat learned" to the folder's project memory.
    Learn,
}

impl Shell {
    /// Opens a pane's menu at a point; `keys`: from the keyboard, its first row shows lit.
    pub(super) fn open_pane_menu(
        &mut self,
        pane_id: String,
        at: Point<Pixels>,
        keys: bool,
        cx: &mut Context<Self>,
    ) {
        self.close_menus(cx);
        // A tab behind another stays there until it is clicked.
        if pane_ids(self.layout_now().as_ref()).contains(&pane_id) {
            self.focused = Some(pane_id.clone());
        }
        self.pane_menu = Some((pane_id, at));
        self.menu_opened(keys);
        cx.notify();
    }

    fn pane_menu_items(&self, pane_id: &str, cx: &App) -> Vec<MenuItem<(String, Act)>> {
        let p = pal(cx);
        let c = self.config();
        let Some(pane) = c
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .find(|p| p.id == pane_id)
        else {
            return vec![];
        };
        let chat = pane.view == PaneView::Chat && !self.as_terminal.contains(&pane.id);
        let cli = pane
            .account_id
            .as_deref()
            .and_then(|id| c.account(id))
            .map(|a| a.cli);
        // Only a CLI that can resume a conversation offers to (`canResume`).
        let resumable =
            !pane.shell && pane.view.runs() && cli.is_none_or(|c| c.spec().resume_args.is_some());
        let repo = self.git_heads.get(&pane.cwd).is_some_and(|g| g.repo);
        let remote = self.machine_of_pane(pane_id).is_some();
        let item = |label: &str, act: Act| MenuItem::new(label, (pane_id.to_string(), act));
        let icon = |g: Glyph| small(g, p.mu, p.panel);
        let mut items = vec![
            item(t!("Rename…"), Act::Rename).icon(icon(Glyph::Rename)),
            item(t!("Copy the path"), Act::CopyPath).icon(icon(Glyph::Folder)),
        ];
        if chat {
            let open = pane.drawer.as_ref().is_some_and(|d| d.open);
            let label = t!(
                "{open} the terminal",
                open = if open { t!("Hide") } else { t!("Show") }
            );
            items.push(
                item(&label, Act::Drawer)
                    .icon(crate::icons::named_or_blank("Terminal", z(14.), p.mu))
                    .kbd(self.hint(ShortcutId::Drawer)),
            );
        }
        if self.can_switch_view(pane) {
            let (label, act, name) = if chat {
                (t!("Open in the CLI"), Act::AsCli, "Terminal")
            } else {
                (t!("Open as a chat"), Act::AsChat, "Chat")
            };
            items.push(item(label, act).icon(crate::icons::named_or_blank(name, z(14.), p.mu)));
        }
        items.push(MenuItem {
            divider: true,
            ..item(t!("Split right"), Act::Split(SplitDir::Row)).icon(icon(Glyph::Preset2))
        });
        items.push(item(t!("Split down"), Act::Split(SplitDir::Col)));
        if self.next_pane(pane_id).is_some() {
            items.push(item(t!("Move to the next pane"), Act::NextPane));
        }
        let first = items.len();
        if chat {
            items.push(
                item(t!("New conversation"), Act::NewConversation).icon(icon(Glyph::Compose)),
            );
            use crate::chat_view::ExportKind as K;
            for (label, k) in [
                (t!("Save chat as PDF\u{2026}"), K::Pdf),
                (t!("Save chat as Word\u{2026}"), K::Docx),
                (t!("Save chat as Markdown\u{2026}"), K::Markdown),
            ] {
                items.push(item(label, Act::Export(k)));
            }
            items.push(item(t!("Save what this chat learned"), Act::Learn));
        }
        if resumable && !chat {
            let label = t!(
                "Continue conversation on restore: {resume}",
                resume = if pane.resume { t!("on") } else { t!("off") }
            );
            let mut it = MenuItem::new(label, (pane_id.to_string(), Act::Resume(!pane.resume)));
            if pane.resume {
                it = it.icon(small(Glyph::Check, p.tx, p.panel));
            }
            items.push(it);
        }
        if repo {
            items.push(item(t!("Show changes"), Act::ShowChanges).kbd(self.hint(ShortcutId::Diff)));
            items.push(item(t!("Switch branch…"), Act::SwitchBranch).icon(icon(Glyph::Branch)));
            if !remote {
                items.push(item(t!("Open a branch in a new pane…"), Act::OpenBranch));
            }
        }
        if !self.alone(pane_id) {
            items.push(item(t!("Open in new window"), Act::NewWindow));
        }
        if !pane.view.is_doc() {
            items.push(item(t!("Restart"), Act::Restart).icon(icon(Glyph::Restart)));
        }
        if let Some(it) = items.get_mut(first) {
            it.divider = true;
        }
        items.push(MenuItem {
            danger: true,
            divider: true,
            ..item(t!("Close"), Act::Close)
                .icon(small(Glyph::Close, p.err, p.panel))
                .kbd(self.hint(ShortcutId::ClosePane))
        });
        if self.has_other_tabs(pane_id) {
            items.push(item(t!("Close the other tabs"), Act::CloseOthers));
        }
        items
    }

    fn run_pane_act(
        &mut self,
        pane_id: String,
        act: Act,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Switch branch… opens the picker where this menu was (`Pane.tsx`).
        let menu_at = self.pane_menu.as_ref().map(|m| m.1);
        self.close_menus(cx);
        match act {
            Act::NewConversation => {
                if let Some(chat) = self.chats.get(&pane_id) {
                    chat.update(cx, |c, cx| c.new_conversation(window, cx));
                }
            }
            Act::Resume(on) => self.update(cx, |c| {
                if let Some(p) = c
                    .workspaces
                    .iter_mut()
                    .flat_map(|w| &mut w.panes)
                    .find(|p| p.id == pane_id)
                {
                    p.resume = on;
                }
            }),
            // `toggleDiff(true)`: the panel shows this pane's folder.
            Act::ShowChanges => {
                if let Some(panel) = self.show_changes(&pane_id, window, cx) {
                    panel.update(cx, |p, cx| p.set_tab(crate::changes::Tab::Changes, cx));
                }
            }
            Act::SwitchBranch | Act::OpenBranch => {
                self.focused = Some(pane_id.clone());
                let mode = if matches!(act, Act::OpenBranch) {
                    PickerMode::Open
                } else {
                    PickerMode::Switch
                };
                self.open_branches(pane_id, mode, menu_at, window, cx);
            }
            Act::NewWindow => {
                self.open_in_new_window(super::windows::Carry::Pane(pane_id), None, window, cx)
            }
            Act::Restart => self.restart_pane(pane_id, cx),
            Act::Close => self.request_close_pane(pane_id, cx),
            Act::CloseOthers => self.close_other_tabs(&pane_id, cx),
            Act::Rename => self.rename_tab(&pane_id, window, cx),
            Act::CopyPath => {
                if let Some((_, pane)) = self.pane_by_id(&pane_id) {
                    let path = beekumi_core::paths::resolve_user_path(
                        pane.file.as_deref().unwrap_or(&pane.cwd),
                        &beekumi_core::paths::home_dir(),
                    );
                    cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                }
            }
            Act::Drawer => {
                self.focused = Some(pane_id);
                self.toggle_drawer(window, cx);
            }
            Act::AsCli => self.open_in_cli(&pane_id, cx),
            Act::AsChat => self.open_as_chat(pane_id, cx),
            Act::Split(dir) => self.split_tab(&pane_id, dir, cx),
            Act::NextPane => self.move_to_next_pane(&pane_id, cx),
            Act::Export(k) => {
                if let Some(chat) = self.chats.get(&pane_id) {
                    chat.update(cx, |c, cx| c.export_chat(k, cx));
                }
            }
            Act::Learn => {
                if let Some(chat) = self.chats.get(&pane_id) {
                    chat.update(cx, |c, cx| c.save_learned(false, window, cx));
                }
            }
        }
        cx.notify();
    }

    /// The menu at the pointer, over a scrim that closes it.
    pub(super) fn pane_menu_layer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (pane_id, at) = self.pane_menu.clone()?;
        let items = self.pane_menu_items(&pane_id, cx);
        let card = self.menu_card(
            "pane-menu",
            t!("Pane actions"),
            items,
            None,
            |this, (id, act), window, cx| this.run_pane_act(id, act, window, cx),
            window,
            cx,
        );
        Some(self.menu_layer("pane-menu-scrim", at, card, window, cx))
    }

    /// `closePane` from the UI: a pane still working asks first.
    pub(super) fn request_close_pane(&mut self, pane_id: String, cx: &mut Context<Self>) {
        // The question is drawn over the pane, in the window that has it.
        let id = pane_id.clone();
        if self.over_there(&pane_id, cx, |s, _, cx| s.request_close_pane(id, cx)) {
            return;
        }
        let busy = matches!(
            self.pane_status(&pane_id),
            Some("running" | "approval" | "background")
        );
        // What isn't saved in a file is asked about in its tab.
        if let Some(view) = (self.file_tabs.get(&pane_id)).filter(|v| v.read(cx).unsaved_tab()) {
            self.bring_up(&pane_id, cx);
            view.update(cx, |v, cx| v.close_tab(cx));
        } else if busy {
            self.focused = Some(pane_id.clone());
            self.closing = Some(pane_id);
            self.close_focus_pending = true;
            cx.notify();
        } else {
            self.close_pane(pane_id, cx);
        }
    }

    /// "Process is still running", over the pane being closed; Cancel takes the keyboard,
    /// Esc cancels.
    pub(super) fn close_confirm(
        &mut self,
        pane_id: &str,
        command: &str,
        cwd: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.closing.as_deref() != Some(pane_id) {
            return None;
        }
        let p = pal(cx);
        let focus = self
            .close_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        if std::mem::take(&mut self.close_focus_pending) {
            window.focus(&focus, cx);
        }
        let pid = self
            .pids
            .get(pane_id)
            .filter(|p| *p > 0)
            .map_or(String::new(), |p| format!(" (pid {p})"));
        let mono = crate::terminal::mono(cx);
        let (cancel, close) = (pane_id.to_string(), pane_id.to_string());
        Some(
            div()
                .id(SharedString::from(format!("close-scrim-{pane_id}")))
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.45))
                .flex()
                .items_center()
                .justify_center()
                .p(z(12.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id(SharedString::from(format!("close-dlg-{pane_id}")))
                        .role(Role::AlertDialog)
                        .aria_label(t!("Close pane"))
                        .w_full()
                        .max_w(z(360.))
                        .p(z(16.))
                        .rounded(crate::tokens::r3())
                        .border_1()
                        .border_color(p.line2)
                        .bg(p.raise)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(z(10.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(z(8.))
                                .text_size(z(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(glyph(Glyph::Warn, 16., p.warn, p.raise))
                                .child(t!("Process is still running")),
                        )
                        .child(
                            div()
                                .text_size(z(13.))
                                .text_color(p.mu)
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .child(div().font_family(mono.clone()).text_color(p.tx).child(command.to_string()))
                                        .child(format!("\u{a0}{}\u{a0}", t!("is still running in")))
                                        .child(div().font_family(mono).child(cwd.to_string()))
                                        .child(format!("{pid}.")),
                                )
                                .child(
                                    t!("Closing the pane ends the process. Unsaved work in this session stops."),
                                ),
                        )
                        .child(
                            div()
                                .mt(z(4.))
                                .flex()
                                .justify_end()
                                .gap(z(8.))
                                .child(
                                    super::ui_btn(
                                        SharedString::from(format!("close-cancel-{pane_id}")),
                                        BtnKind::Ghost,
                                        &p,
                                    )
                                    .a11y_button(t!("Cancel"))
                                    .track_focus(&focus)
                                    .focus_visible(|s| s.border_color(p.acc))
                                    .child(t!("Cancel"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.closing.as_deref() == Some(cancel.as_str()) {
                                            this.closing = None;
                                            this.focus_pane_view(&cancel.clone(), window, cx);
                                        }
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    super::ui_btn(
                                        SharedString::from(format!("close-ok-{pane_id}")),
                                        BtnKind::Danger,
                                        &p,
                                    )
                                    .a11y_button(t!("Close pane"))
                                    .child(t!("Close pane"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.closing = None;
                                        this.close_pane(close.clone(), cx);
                                    })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}
