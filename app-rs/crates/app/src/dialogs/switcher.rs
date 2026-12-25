//! "Switch project" (`WorkspaceSwitcher.tsx`, #223): the projects filtered as you type, each
//! with its icon, panes and accounts, its Ctrl+Shift+N key for the first 9, Rename and
//! Delete. ↑↓ move, Enter opens, F2 renames inline, Del asks inline before deleting (in the
//! search field only while it is empty, so Del still edits what was typed).

use super::*;
use crate::page::{btn, Btn};
use crate::tokens::cpx;

pub enum SwitcherEvent {
    Open(String),
    Rename(String, String),
    Delete(String),
    NewProject,
    Cancel,
}

/// One project as the list shows it.
struct Row {
    id: String,
    name: String,
    icon: String,
    panes: usize,
    /// Its panes' accounts, once each: name and colour.
    accounts: Vec<(String, Hsla)>,
}

enum RowMode {
    Rename(String, Entity<InputState>),
    Delete(String),
}

pub struct WorkspaceSwitcher {
    query: Entity<InputState>,
    rows: Vec<Row>,
    active: String,
    cursor: usize,
    mode: Option<RowMode>,
    /// The rename field was just made: it takes the keyboard once it is drawn.
    focus_rename: bool,
    scroll: ScrollHandle,
    focus: ModalFocus,
    _subscription: Subscription,
}

impl EventEmitter<SwitcherEvent> for WorkspaceSwitcher {}

/// The longest project name (`maxLength`).
const NAME_MAX: usize = 64;

impl WorkspaceSwitcher {
    pub fn new(config: &Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Switch project…"));
        let sub = cx.subscribe_in(&query, window, |this, _, e: &InputEvent, _, cx| {
            if let InputEvent::Change = e {
                this.select(0, cx);
            }
        });
        window.focus(&query.focus_handle(cx), cx);
        let mut s = WorkspaceSwitcher {
            query,
            rows: Vec::new(),
            active: String::new(),
            cursor: 0,
            mode: None,
            focus_rename: false,
            scroll: ScrollHandle::new(),
            focus: ModalFocus::child_first(),
            _subscription: sub,
        };
        s.refresh(config);
        s
    }

    /// The projects as they are now (after a rename or a delete).
    pub fn refresh(&mut self, config: &Config) {
        self.active = config.active_workspace.clone();
        self.rows = config
            .workspaces
            .iter()
            .map(|w| {
                let mut accounts: Vec<(String, Hsla)> = Vec::new();
                for id in w.panes.iter().filter_map(|p| p.account_id.as_deref()) {
                    if let Some(a) = config.account(id) {
                        if !accounts.iter().any(|(n, _)| n == &a.name) {
                            let color =
                                crate::shell::parse_hex(&a.color).unwrap_or(rgb(0x7c5cff).into());
                            accounts.push((a.name.clone(), color));
                        }
                    }
                }
                Row {
                    id: w.id.clone(),
                    name: w.name.clone(),
                    icon: w.icon.clone(),
                    panes: w.panes.len(),
                    accounts,
                }
            })
            .collect();
    }

    /// The rows matching the search: their places in `rows`.
    fn items(&self, cx: &App) -> Vec<usize> {
        let q = self.query.read(cx).value().trim().to_lowercase();
        (0..self.rows.len())
            .filter(|&i| q.is_empty() || self.rows[i].name.to_lowercase().contains(&q))
            .collect()
    }

    fn select(&mut self, n: usize, cx: &mut Context<Self>) {
        self.cursor = n;
        self.scroll.scroll_to_item(n);
        cx.notify();
    }

    fn can_delete(&self) -> bool {
        self.rows.len() > 1
    }

    fn start_rename(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(i) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(row.name.clone()));
        input.update(cx, |s, cx| s.select_all(window, cx));
        self.focus_rename = true;
        self.mode = Some(RowMode::Rename(row.id.clone(), input));
        cx.notify();
    }

    fn start_delete(&mut self, i: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(i).filter(|_| self.can_delete()) {
            self.mode = Some(RowMode::Delete(row.id.clone()));
            cx.notify();
        }
    }

    /// Back to the list, the keyboard in the search field.
    fn end_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = None;
        window.focus(&self.query.focus_handle(cx), cx);
        cx.notify();
    }

    fn rename_text(input: &Entity<InputState>, cx: &App) -> String {
        input
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(NAME_MAX)
            .collect()
    }

    fn save_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(RowMode::Rename(id, input)) = &self.mode {
            let name = Self::rename_text(input, cx);
            if name.is_empty() {
                return;
            }
            cx.emit(SwitcherEvent::Rename(id.clone(), name));
        }
        self.end_mode(window, cx);
    }

    fn confirm_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(RowMode::Delete(id)) = &self.mode {
            cx.emit(SwitcherEvent::Delete(id.clone()));
        }
        self.end_mode(window, cx);
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.items(cx);
        let selected = items
            .get(self.cursor.min(items.len().saturating_sub(1)))
            .copied();
        let key = e.keystroke.key.as_str();
        match (&self.mode, key) {
            (Some(_), "escape") => self.end_mode(window, cx),
            (Some(RowMode::Rename(..)), "enter") => self.save_rename(window, cx),
            (Some(RowMode::Delete(_)), "enter") => self.confirm_delete(window, cx),
            (Some(_), _) => return,
            (None, "escape") => cx.emit(SwitcherEvent::Cancel),
            (None, "enter") => {
                if let Some(i) = selected {
                    cx.emit(SwitcherEvent::Open(self.rows[i].id.clone()));
                }
            }
            (None, "f2") => match selected {
                Some(i) => self.start_rename(i, window, cx),
                None => return,
            },
            _ => return,
        }
        cx.stop_propagation();
    }
}

/// `.keys kbd` (parts.css): a key cap on the soft fill.
fn key_cap(k: &str, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .min_w(cpx(26.))
        .h(cpx(24.))
        .px(cpx(7.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(crate::tokens::r2())
        .bg(fill2(theme))
        .text_size(cpx(12.))
        .text_color(theme.foreground)
        .child(k.to_string())
}

impl Render for WorkspaceSwitcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        // After `keep`, which sees only what was drawn last frame (#223).
        if std::mem::take(&mut self.focus_rename) {
            if let Some(RowMode::Rename(_, input)) = &self.mode {
                window.focus(&input.focus_handle(cx), cx);
                cx.notify();
            }
        }
        let theme = cx.theme().clone();
        let (mu, fg) = (theme.muted_foreground, theme.foreground);
        let fa = mu.opacity(0.72);
        let (raise, line2) = (theme.muted, theme.input);
        let items = self.items(cx);
        let count = items.len();
        let cursor = self.cursor.min(count.saturating_sub(1));
        let can_delete = self.can_delete();
        let (mod_key, shift_key) = if crate::keymap::MAC {
            ("⌘", "⇧")
        } else {
            ("Ctrl", "Shift")
        };
        let query = self.query.read(cx).value().to_string();
        let rows = items
            .iter()
            .enumerate()
            .map(|(n, &i)| {
                let row = &self.rows[i];
                let on = n == cursor;
                let row_id = SharedString::from(format!("wsr-{}", row.id));
                match &self.mode {
                    Some(RowMode::Delete(id)) if id == &row.id => {
                        // `.wsr.del`: a red tint and ring, the question, Cancel and Delete.
                        let closes = if row.panes > 0 {
                            format!("Its {} panes close. ", row.panes)
                        } else {
                            String::new()
                        };
                        return div()
                            .id(row_id)
                            .flex()
                            .items_center()
                            .gap(cpx(6.))
                            .pl(cpx(4.))
                            .pr(cpx(6.))
                            .py(cpx(4.))
                            .rounded(crate::tokens::r2())
                            .bg(rgba(0xbe123c1f))
                            .shadow(vec![ring(rgba(0xfb718566).into())])
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .p(cpx(8.))
                                    .text_size(cpx(13.))
                                    .text_color(mu)
                                    .child({
                                        let text = format!(
                                            "Delete {}? {closes}Project folders and accounts are not touched.",
                                            row.name
                                        );
                                        let name = 7..7 + row.name.len();
                                        StyledText::new(text).with_highlights([(
                                            name,
                                            HighlightStyle {
                                                color: Some(fg),
                                                font_weight: Some(FontWeight::BOLD),
                                                ..Default::default()
                                            },
                                        )])
                                    }),
                            )
                            .child(
                                btn("wsr-del-cancel", "Cancel", None, Btn::Ghost, false, true, cx)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.end_mode(window, cx)
                                    })),
                            )
                            .child(
                                btn("wsr-del-ok", "Delete", None, Btn::Danger, false, true, cx)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_delete(window, cx)
                                    })),
                            )
                            .into_any_element();
                    }
                    Some(RowMode::Rename(id, input)) if id == &row.id => {
                        let ok = !Self::rename_text(input, cx).is_empty();
                        return div()
                            .id(row_id)
                            .flex()
                            .items_center()
                            .gap(cpx(6.))
                            .pl(cpx(4.))
                            .pr(cpx(6.))
                            .py(cpx(4.))
                            .rounded(crate::tokens::r2())
                            .bg(raise)
                            .shadow(vec![ring(line2)])
                            .child(
                                div().flex_1().min_w_0().m(cpx(4.)).child(
                                    Input::new(input)
                                        .text_size(cpx(13.))
                                        .w_full(),
                                ),
                            )
                            .child(
                                btn("wsr-ren-cancel", "Cancel", None, Btn::Ghost, false, true, cx)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.end_mode(window, cx)
                                    })),
                            )
                            .child(
                                btn("wsr-ren-save", "Save", None, Btn::Primary, false, ok, cx)
                                    .when(ok, |d| {
                                        d.on_click(cx.listener(|this, _, window, cx| {
                                            this.save_rename(window, cx)
                                        }))
                                    }),
                            )
                            .into_any_element();
                    }
                    _ => {}
                }
                let current = row.id == self.active;
                let meta = if row.panes == 0 {
                    "No panes".to_string()
                } else {
                    let names: Vec<&str> = row.accounts.iter().map(|(n, _)| n.as_str()).collect();
                    format!(
                        "{} {}{}",
                        row.panes,
                        if row.panes == 1 { "pane" } else { "panes" },
                        if names.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", names.join(", "))
                        }
                    )
                };
                let open_id = row.id.clone();
                let icon_btn = |bid: String, icon: &'static str, label: String, tip: &'static str, enabled: bool| {
                    div()
                        .id(SharedString::from(bid))
                        .a11y_button(label)
                        .flex_none()
                        .size(cpx(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(crate::tokens::r2())
                        .when(enabled, |d| d.cursor_pointer().child(crate::motion::glow(None, fill2(&theme), crate::tokens::r2())))
                        .when(!enabled, |d| d.opacity(0.4))
                        .tooltip(move |window, cx| {
                            crate::tooltip::tip(tip).build(window, cx)
                        })
                        .child(ic(icon, 16., mu))
                };
                div()
                    .id(row_id)
                    .flex()
                    .items_center()
                    .gap(cpx(6.))
                    .pl(cpx(4.))
                    .pr(cpx(6.))
                    .py(cpx(4.))
                    .rounded(crate::tokens::r2())
                    .when(on, |d| d.bg(raise).shadow(vec![ring(line2)]))
                    .when(!on, |d| d.child(crate::motion::glow(None, raise, crate::tokens::r2())))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.cursor != n && this.mode.is_none() {
                            this.cursor = n;
                            cx.notify();
                        }
                    }))
                    .child(
                        // `.go`: icon, name (+ "current"), meta, account dots.
                        div()
                            .id(SharedString::from(format!("wsr-go-{}", row.id)))
                            .role(Role::ListBoxOption)
                            .aria_label(row.name.clone())
                            .aria_selected(on)
                            .when(on, |d| d.aria_active_descendant())
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(cpx(12.))
                            .p(cpx(8.))
                            .rounded(crate::tokens::r2())
                            .cursor_pointer()
                            .child(crate::shell::project_mark(&row.icon, 16., if on { fg } else { mu }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(cpx(2.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_baseline()
                                            .gap(cpx(4.))
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(cpx(13.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(fg)
                                                    .child(row.name.clone()),
                                            )
                                            .when(current, |d| {
                                                d.child(
                                                    div()
                                                        .flex_none()
                                                        .text_size(cpx(12.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme.link)
                                                        .child("current"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(cpx(12.))
                                            .text_color(fa)
                                            .child(meta),
                                    ),
                            )
                            .child(div().flex().items_center().gap(cpx(3.)).children(
                                row.accounts.iter().map(|(_, c)| {
                                    div().size(cpx(10.)).flex_none().rounded_full().bg(*c)
                                }),
                            ))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(SwitcherEvent::Open(open_id.clone()))
                            })),
                    )
                    .when(i < 9, |d| {
                        let digit = (i + 1).to_string();
                        d.child(
                            div()
                                .flex_none()
                                .mx(cpx(6.))
                                .flex()
                                .items_center()
                                .gap(cpx(4.))
                                .child(key_cap(mod_key, cx))
                                .child(key_cap(shift_key, cx))
                                .child(key_cap(&digit, cx)),
                        )
                    })
                    .child(
                        icon_btn(
                            format!("wsr-ren-{}", row.id),
                            "Rename",
                            format!("Rename {}", row.name),
                            "Rename (F2)",
                            true,
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.cursor = n;
                            this.start_rename(i, window, cx)
                        })),
                    )
                    .child(
                        icon_btn(
                            format!("wsr-del-{}", row.id),
                            "Trash",
                            format!("Delete {}", row.name),
                            if can_delete {
                                "Delete (Del)"
                            } else {
                                "The last project cannot be deleted"
                            },
                            can_delete,
                        )
                        .when(can_delete, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| {
                                this.cursor = n;
                                this.start_delete(i, cx)
                            }))
                        }),
                    )
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let room = (window.viewport_size().height - px(96. + 90.)).max(cpx(220.));
        div()
            .id("ws-switcher")
            .a11y_dialog("Switch project")
            .track_focus(&focus)
            .w(cpx(600.))
            .max_w(crate::page::fit(window))
            .max_h(room)
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(theme.popover)
            .shadow(crate::page::pop_shadow(cx))
            .overflow_hidden()
            .capture_key_down(
                cx.listener(|this, e: &KeyDownEvent, window, cx| this.on_key(e, window, cx)),
            )
            // The search field takes up and down as actions (they never arrive as keys).
            .capture_action(cx.listener(move |this, _: &input::MoveDown, _, cx| {
                if this.mode.is_none() && count > 0 {
                    this.select((cursor + 1).min(count - 1), cx);
                }
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(move |this, _: &input::MoveUp, _, cx| {
                if this.mode.is_none() && count > 0 {
                    this.select(cursor.saturating_sub(1), cx);
                }
                cx.stop_propagation();
            }))
            // Del arrives as the field's action: in an empty search field it asks to delete.
            .capture_action(cx.listener(move |this, _: &input::Delete, _, cx| {
                if this.mode.is_none() && this.query.read(cx).value().is_empty() {
                    if let Some(&i) = items.get(cursor) {
                        this.start_delete(i, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            // `.srch`: a magnifier, the field on no box, Esc; a hairline under it.
            .child(
                div()
                    .flex_none()
                    .min_h(cpx(56.))
                    .px(cpx(16.))
                    .flex()
                    .items_center()
                    .gap(cpx(10.))
                    .border_b_1()
                    .border_color(hair(&theme))
                    .child(ic("Search", 16., fa))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.query)
                                .appearance(false)
                                .px_0()
                                .text_size(cpx(16.)),
                        ),
                    )
                    .child(key_cap("Esc", cx).bg(transparent_black()).text_color(mu)),
            )
            .child(
                div()
                    .id("wsl")
                    .role(Role::ListBox)
                    .aria_label("Projects")
                    .flex()
                    .flex_col()
                    .gap(cpx(2.))
                    .min_h(px(0.))
                    .flex_shrink(1.)
                    .p(cpx(8.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .when(count == 0, |d| {
                        // `.wsl-empty`.
                        d.child(
                            div()
                                .p(cpx(16.))
                                .text_size(cpx(13.))
                                .text_center()
                                .text_color(fa)
                                .child(format!("No project matches “{query}”.")),
                        )
                    })
                    .children(rows),
            )
            .child(
                // `.dlg-ft` (parts.css): no hairline, 4px over, 18px under.
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(cpx(8.))
                    .px(cpx(22.))
                    .pt(cpx(4.))
                    .pb(cpx(18.))
                    .child(
                        div()
                            .mr_auto()
                            .text_size(cpx(12.))
                            .text_color(fa)
                            .child("↑↓ move · Enter open · F2 rename · Del delete"),
                    )
                    .child(
                        btn(
                            "wsl-new",
                            "New project",
                            Some("Plus"),
                            Btn::Plain,
                            false,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(SwitcherEvent::NewProject))),
                    ),
            )
    }
}

/// `box-shadow: inset 0 0 0 1px <color>`: a 1px ring inside the row.
fn ring(color: Hsla) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(1.),
        inset: true,
    }
}
