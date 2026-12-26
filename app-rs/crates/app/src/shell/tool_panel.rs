//! The tool panel at the window's right (#291): Files, Changes, History, Pull request and Tasks
//! of the focused pane's folder (`changes.rs` draws what is under the tabs). Its tabs sit in
//! one line with the panes' own, and end with the panel's button and the window's. The panes
//! keep a width a chat can be read at: the panel gives way first, and where both don't fit it
//! opens over them (Esc closes it). Which tab shows and how wide it is belong to the project.

use serde_json::{json, Value};
use wraithgrid_core::config::Workspace;
use wraithgrid_core::types::{DIFF_WIDTH_DEFAULT, DIFF_WIDTH_MAX, DIFF_WIDTH_MIN};

use wraithgrid_i18n::{t, tr};

use super::plugins::hub;
use super::sidebar::pal;
use super::tabs::BAR;
use super::*;
use crate::changes::{Tab, TABS};
use crate::plugin_panel::PluginPanel;
use crate::tokens::{radius, FILL2, PRESS, R2, TEXT_META, TEXT_UI};

/// What the panes keep (CSS px): one column, and two or more side by side.
const PANES_MIN: f32 = 420.;
const PANES_MIN_2: f32 = 640.;
/// Under this the panel takes the whole width when it opens over the panes.
const ALL_BELOW: f32 = 520.;
/// Where the project keeps its panel (`Workspace.extra`, kept by versions that don't know it).
const KEY: &str = "toolPanel";

#[derive(Default)]
pub(super) struct ToolPanel {
    /// The left edge being dragged: the width it would have.
    drag: Option<f32>,
    /// Open over the panes, where there is no room beside them.
    over: bool,
    /// The project whose tab shows.
    ws: Option<String>,
    focus: Vec<FocusHandle>,
    /// A plugin's side panel, in this one's place while it is open (#290).
    pub(super) plugin: Option<Entity<PluginPanel>>,
}

/// Where the panel is drawn, in window px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PanelPlace {
    pub width: f32,
    pub over: bool,
    /// Over all of the panes: their tab row, and the Menu button in it, are under the panel.
    pub covers: bool,
}

/// The panel's left edge being dragged.
#[derive(Clone)]
struct PanelResize;

impl Render for PanelResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// How many panes stand side by side at most.
fn columns(node: &LayoutNode) -> usize {
    match node {
        LayoutNode::Split { dir, children, .. } => {
            let each = children.iter().map(columns);
            if *dir == SplitDir::Row {
                each.sum()
            } else {
                each.max().unwrap_or(1)
            }
        }
        _ => 1,
    }
}

/// The width beside panes that need `need` of `main`, if there is room for the panel at all.
fn beside(main: f32, need: f32, wanted: f32, least: f32) -> Option<f32> {
    let room = main - need;
    (room >= least).then(|| wanted.clamp(least, room))
}

fn tab_named(name: &str) -> Option<Tab> {
    TABS.iter().find(|t| t.1 == name).map(|t| t.0)
}

fn saved<'a>(ws: &'a Workspace, key: &str) -> Option<&'a Value> {
    ws.extra.get(KEY)?.get(key)
}

fn save(ws: &mut Workspace, key: &str, value: Value) {
    let all = ws.extra.entry(KEY.to_string()).or_insert_with(|| json!({}));
    if !all.is_object() {
        *all = json!({});
    }
    all[key] = value;
}

impl Shell {
    pub(super) fn zoom_scale(&self) -> f32 {
        self.config().settings.ui_zoom as f32
    }

    fn panes_need(&self) -> f32 {
        let one = self.zoomed.is_some() || self.layout_now().is_none_or(|l| columns(&l) < 2);
        if one {
            PANES_MIN
        } else {
            PANES_MIN_2
        }
    }

    /// The width the project's panel wants, in window px.
    fn panel_wants(&self) -> f32 {
        let c = self.config();
        let own = saved(c.active(), "width").and_then(Value::as_f64);
        let w = self
            .tool
            .drag
            .unwrap_or(own.unwrap_or(c.settings.diff_width as f64) as f32);
        w.clamp(DIFF_WIDTH_MIN as f32, DIFF_WIDTH_MAX as f32)
    }

    /// Its width beside the panes; None where it has to open over them.
    fn panel_beside(&self, window: &Window) -> Option<f32> {
        let z = self.zoom_scale();
        beside(
            self.main_width(window) * z,
            self.panes_need() * z,
            self.panel_wants(),
            DIFF_WIDTH_MIN as f32 * z,
        )
    }

    /// Where the panel is drawn now; None while it is closed or folded away.
    pub(super) fn panel_place(&self, window: &Window) -> Option<PanelPlace> {
        let grid = self.side_view() == "grid" && !self.config().active().panes.is_empty();
        if (self.changes.is_none() && self.tool.plugin.is_none()) || !grid {
            return None;
        }
        if let Some(width) = self.panel_beside(window) {
            return Some(PanelPlace {
                width,
                over: false,
                covers: false,
            });
        }
        let main = self.main_width(window) * self.zoom_scale();
        let width = if main < ALL_BELOW * self.zoom_scale() {
            main
        } else {
            self.panel_wants().min(main)
        };
        (self.tool.over).then_some(PanelPlace {
            width,
            over: true,
            covers: width >= main,
        })
    }

    /// The panel on `cwd`, opened at the project's tab when it wasn't open there.
    pub(super) fn open_panel(
        &mut self,
        cwd: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChangesPanel> {
        self.tool.over = self.panel_beside(window).is_none();
        self.tool.plugin = None;
        cx.notify();
        if let Some(panel) = self.changes.clone().filter(|p| p.read(cx).cwd() == cwd) {
            return panel;
        }
        let panel = cx.new(|cx| ChangesPanel::new(cwd, window, cx));
        self.changes = Some(panel.clone());
        self.tool.ws = None;
        self.follow_project(&panel, cx);
        panel
    }

    /// Another project's panel is at the tab it was left at.
    fn follow_project(&mut self, panel: &Entity<ChangesPanel>, cx: &mut Context<Self>) {
        let ws = self.config().active();
        if self.tool.ws.as_deref() == Some(ws.id.as_str()) {
            return;
        }
        let tab = saved(ws, "tab").and_then(Value::as_str).and_then(tab_named);
        self.tool.ws = Some(ws.id.clone());
        if let Some(tab) = tab.filter(|t| *t != panel.read(cx).tab()) {
            panel.update(cx, |p, cx| p.set_tab(tab, cx));
        }
    }

    /// Shows or hides the panel for the focused pane's folder (else the project's).
    pub(super) fn toggle_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        match self.panel_place(window) {
            Some(PanelPlace { over: true, .. }) => {
                self.tool.over = false;
                return;
            }
            Some(_) => {
                self.changes = None;
                self.tool.plugin = None;
                return;
            }
            None if self.blocked.is_some() => return,
            None => {}
        }
        let ws = self.config().active();
        let cwd = self
            .focused
            .as_ref()
            .and_then(|f| ws.panes.iter().find(|p| &p.id == f))
            .map(|p| p.cwd.clone())
            .unwrap_or_else(|| {
                if ws.folder.is_empty() {
                    self.config().settings.default_cwd.clone()
                } else {
                    ws.folder.clone()
                }
            });
        let dir = wraithgrid_core::paths::resolve_user_path(&cwd, &home_dir());
        self.open_panel(dir, window, cx);
    }

    /// A plugin's side panel, in the tool panel's place.
    pub(super) fn open_plugin_panel(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.tool.plugin.as_ref();
        if open.is_none_or(|p| p.read(cx).id != id) {
            self.tool.plugin = PluginPanel::new(id, cx);
        }
        self.tool.over = self.panel_beside(window).is_none();
        cx.notify();
    }

    /// Back to the files and changes, or to no panel when they weren't open.
    fn close_plugin_panel(&mut self, cx: &mut Context<Self>) {
        self.tool.plugin = None;
        self.tool.over &= self.changes.is_some();
        cx.notify();
    }

    /// The plugins with a side panel, in a menu; one alone just opens.
    fn offer_plugins(
        &mut self,
        at: Point<Pixels>,
        keys: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let list = hub(cx).map_or_else(Vec::new, |h| h.read(cx).with_panel());
        if let [(id, ..)] = &list[..] {
            return self.open_plugin_panel(id, window, cx);
        }
        let shell = cx.entity().downgrade();
        let choice = Choice {
            label: t!("Plugin panels"),
            items: (list.iter())
                .map(|(_, title, _)| (title.clone(), None, false))
                .collect(),
            run: Box::new(move |i, window, cx| {
                let id = list[i].0.clone();
                let _ = shell.update(cx, |s, cx| s.open_plugin_panel(&id, window, cx));
            }),
        };
        self.offer(choice, at, keys, cx);
    }

    /// A plugin's panel says whose it is: this line is the app's, not the plugin's.
    fn plugin_head(
        &mut self,
        panel: &Entity<PluginPanel>,
        covers: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let id = panel.read(cx).id.clone();
        // A plugin's panel never hides the way to the account button (#290).
        let rail = covers.then(|| self.menu_button(window, cx)).flatten();
        let m = panel.read(cx).installed(cx).map(|i| i.manifest);
        let (name, icon) = m.map_or((id.clone(), String::new()), |m| {
            let icon = m.panel.as_ref().map(|x| x.icon.clone());
            (m.name.clone(), icon.unwrap_or_default())
        });
        let icon = crate::icons::named(&icon, z(14.), p.mu)
            .or_else(|| crate::icons::named("Plug", z(14.), p.mu));
        let menu = self
            .bar_btn(
                "plugin-menu".into(),
                "More",
                t!("Plugin menu").into(),
                false,
                cx,
            )
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                let (shell, id) = (cx.entity().downgrade(), id.clone());
                let choice = Choice {
                    label: t!("Plugin menu"),
                    items: vec![
                        (t!("Plugin settings").into(), None, false),
                        (t!("Turn off").into(), None, false),
                    ],
                    run: Box::new(move |i, window, cx| {
                        let _ = shell.update(cx, |s, cx| {
                            if i == 0 {
                                return s.show_plugins_page(window, cx);
                            }
                            s.close_plugin_panel(cx);
                            let Some(hub) = hub(cx) else { return };
                            let (plugins, id) = (hub.read(cx).plugins.clone(), id.clone());
                            cx.background_spawn(async move { plugins.set_enabled(&id, false) })
                                .detach();
                        });
                    }),
                };
                this.offer(choice, e.position(), e.is_keyboard(), cx);
            }));
        let close = self
            .bar_btn(
                "plugin-close".into(),
                "Close",
                t!("Close panel").into(),
                false,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.close_plugin_panel(cx)));
        let blank = self.drag_area(div().id("tool-blank").flex_1().min_w(px(0.)).h_full());
        let end = self.window_end(window, cx);
        div()
            .flex_none()
            .h(z(BAR))
            .pl(z(if rail.is_some() { 8. } else { 16. }))
            .pr(z(6.))
            .flex()
            .items_center()
            .gap(z(2.))
            .text_size(z(TEXT_UI))
            .children(rail)
            .children(icon)
            .child(
                div()
                    .ml(z(6.))
                    .min_w(px(0.))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name),
            )
            .child(blank)
            .child(menu)
            .child(close)
            .children(end)
            .into_any_element()
    }

    /// Esc: the panel over the panes goes first.
    pub(super) fn close_panel_over(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let over = self.panel_place(window).is_some_and(|p| p.over);
        if over {
            self.tool.over = false;
            cx.notify();
        }
        over
    }

    /// A tab chosen by hand: the project keeps it.
    fn pick_tool(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let Some(panel) = self.changes.clone() else {
            return;
        };
        panel.update(cx, |p, cx| p.set_tab(tab, cx));
        let name = TABS.iter().find(|t| t.0 == tab).map_or("", |t| t.1);
        let ws = self.config().active_workspace.clone();
        self.update(cx, |c| {
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws) {
                save(w, "tab", name.into());
            }
        });
    }

    /// The dragged edge let go: the project keeps the width, and new projects start with it.
    fn keep_width(&mut self, width: i64, cx: &mut Context<Self>) {
        self.tool.drag = None;
        let ws = self.config().active_workspace.clone();
        self.update(cx, |c| {
            c.settings.diff_width = width;
            if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == ws) {
                save(w, "width", width.into());
            }
        });
    }

    /// The panel's tabs, then its button and the window's own.
    fn tool_tabs(
        &mut self,
        panel: &Entity<ChangesPanel>,
        width: f32,
        covers: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = pal(cx);
        let (now, changed) = {
            let panel = panel.read(cx);
            (panel.tab(), panel.changed())
        };
        let (close, min_max) = self.controls_shown(window);
        let buttons = if self.tall_strip() {
            0.
        } else {
            36. * (f32::from(u8::from(close)) + 2. * f32::from(u8::from(min_max)))
        };
        // Words where they fit, else icons with the chosen one's word. In English they need 286.
        let spelled_out: f32 = (TABS.iter())
            .map(|(_, word, ..)| {
                crate::fonts::width(tr(word), TEXT_UI, FontWeight::MEDIUM, window) + 16.
            })
            .sum();
        // The way to the rail, the account button on it too, stays in view (#290).
        let menu = covers.then(|| self.menu_button(window, cx)).flatten();
        let lead = if menu.is_some() { 32. } else { 0. };
        let words = width - buttons - lead >= spelled_out.max(286.) + 50.;
        if self.tool.focus.is_empty() {
            self.tool.focus = TABS.iter().map(|_| cx.focus_handle()).collect();
        }
        let r = radius(R2);
        let tabs = TABS.iter().enumerate().map(|(i, (tab, word, name, icon))| {
            let (tab, on, name) = (*tab, *tab == now, tr(name));
            let count = (tab == Tab::Changes && changed > 0).then(|| changed.to_string());
            let said = match &count {
                Some(n) => format!("{name}, {n}"),
                None => name.to_string(),
            };
            let tip = SharedString::from(name);
            let spelled = words || on;
            div()
                .id(SharedString::from(format!("tool-tab-{word}")))
                .role(Role::Tab)
                .aria_label(said)
                .aria_selected(on)
                .track_focus(&self.tool.focus[i])
                .tab_ring(p.acct)
                .tab_stop(on)
                .occlude()
                .relative()
                .flex_none()
                .h(z(26.))
                .px(z(if spelled { 8. } else { 6. }))
                .flex()
                .items_center()
                .gap(z(5.))
                .rounded(r)
                .text_color(if on { p.tx } else { p.mu })
                .cursor_pointer()
                .hover(|s| s.text_color(p.tx))
                .active(move |s| s.bg(p.tx.opacity(PRESS)))
                .child(crate::motion::glow(
                    on.then(|| p.tx.opacity(FILL2)),
                    p.tx.opacity(FILL2),
                    r,
                ))
                .when(!words, |d| {
                    d.child(crate::icons::named_or_blank(
                        icon,
                        z(16.),
                        if on { p.tx } else { p.mu },
                    ))
                })
                .when(spelled, |d| d.child(tr(word)))
                .when_some(count, |d, n| {
                    d.child(div().text_size(z(TEXT_META)).text_color(p.fa).child(n))
                })
                .when(!spelled || tr(word) != name, |d| {
                    d.tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.pick_tool(tab, cx)))
                .on_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                    let n = TABS.len();
                    let to = match e.keystroke.key.as_str() {
                        "left" => (i + n - 1) % n,
                        "right" => (i + 1) % n,
                        "home" => 0,
                        "end" => n - 1,
                        _ => return,
                    };
                    if !e.keystroke.modifiers.modified() {
                        cx.stop_propagation();
                        this.pick_tool(TABS[to].0, cx);
                        window.focus(&this.tool.focus[to].clone(), cx);
                    }
                }))
        });
        let list = div()
            .id("tool-tabs")
            .role(Role::TabList)
            .aria_label(t!("Tool panel"))
            .min_w(px(0.))
            .overflow_hidden()
            .flex()
            .items_center()
            .children(tabs.collect::<Vec<_>>());
        let blank = self.drag_area(div().id("tool-blank").flex_1().min_w(px(0.)).h_full());
        let plugins = hub(cx).is_some_and(|h| !h.read(cx).with_panel().is_empty());
        let plugins = plugins.then(|| {
            self.bar_btn(
                "tool-plugins".into(),
                "Plug",
                t!("Plugin panels").into(),
                false,
                cx,
            )
            .on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
                this.offer_plugins(e.position(), e.is_keyboard(), window, cx)
            }))
        });
        let end = self.window_end(window, cx);
        div()
            .flex_none()
            .h(z(BAR))
            .pl(z(8.))
            .pr(z(6.))
            .flex()
            .items_center()
            .gap(z(2.))
            .text_size(z(TEXT_UI))
            .children(menu)
            .child(list)
            .child(blank)
            .children(plugins)
            .children(end)
            .into_any_element()
    }

    /// The panel where it is drawn now, with an edge to drag: live while dragging, saved on
    /// release, a double click resets.
    pub(super) fn tool_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let place = self.panel_place(window)?;
        let scale = self.zoom_scale();
        let (tabs, body) = if let Some(plugin) = self.tool.plugin.clone() {
            let head = self.plugin_head(&plugin, place.covers, window, cx);
            (head, plugin.into_any_element())
        } else {
            let panel = self.changes.clone()?;
            // The panel follows the focused pane and the Settings it draws with (changes/).
            self.follow_project(&panel, cx);
            let pane = self.changes_pane(cx);
            let prefs = crate::changes::Prefs::from(&self.config().settings.prefs);
            let shell = cx.entity().downgrade();
            panel.update(cx, |p, cx| p.follow(pane, prefs, shell, cx));
            let tabs = self.tool_tabs(&panel, place.width / scale, place.covers, window, cx);
            (tabs, panel.into_any_element())
        };
        let theme = cx.theme().clone();
        let most = (self.main_width(window) - self.panes_need()) * scale;
        let commit = |this: &mut Shell, cx: &mut Context<Shell>| {
            if let Some(w) = this.tool.drag {
                this.keep_width(w as i64, cx);
            }
        };
        // Inside the sheet, after a hairline inset from its ends; as a card of its own 8px off
        // the panes when they are cards (#232).
        let cards = self.cards_on(cx) && !place.over;
        let hair = theme.foreground.opacity(0.08);
        let area = self.changes_focus(cx);
        let edge = (!place.over).then(|| {
            // A 14px hit area over the edge (the gap and 4px each side).
            div()
                .id("changes-resize")
                .group("changes-resize")
                .role(Role::Splitter)
                .aria_label(t!("Resize the tool panel"))
                .absolute()
                .top_0()
                .bottom_0()
                .left(z(-RESIZE_HIT / 2.))
                .w(z(RESIZE_HIT))
                .cursor(CursorStyle::ResizeLeftRight)
                .tooltip(|window, cx| {
                    crate::tooltip::tip(t!("Drag to resize, double-click to reset"))
                        .build(window, cx)
                })
                .child(
                    div()
                        .absolute()
                        .top(px(18.))
                        .bottom(px(18.))
                        .left(z(RESIZE_HIT / 2. - 1.))
                        .w(px(2.))
                        .rounded(px(1.))
                        .bg(theme.ring)
                        .opacity(if self.tool.drag.is_some() { 0.6 } else { 0. })
                        .group_hover("changes-resize", |s| s.opacity(0.6)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, _, cx| {
                        if e.click_count == 2 {
                            this.keep_width(DIFF_WIDTH_DEFAULT, cx);
                        }
                    }),
                )
                .on_drag(PanelResize, |r, _, _, cx| cx.new(|_| r.clone()))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| commit(this, cx)),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| commit(this, cx)),
                )
        });
        let el = div()
            .id("changes-panel")
            .track_focus(&area)
            .w(px(place.width))
            .h_full()
            .flex_shrink_0()
            .map(|d| {
                if place.over {
                    d.absolute()
                        .top_0()
                        .right_0()
                        .occlude()
                        .bg(theme.background)
                        .shadow(crate::page::pop_shadow(cx))
                } else {
                    d.relative()
                }
            })
            .when(cards, |d| {
                d.ml(z(8.))
                    .bg(theme.background)
                    .rounded(z(PANEL_R))
                    .border_1()
                    .border_color(theme.foreground.opacity(0.1))
            })
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<PanelResize>, _, cx| {
                    let w = f32::from(e.bounds.right() - e.event.position.x);
                    let least = DIFF_WIDTH_MIN as f32;
                    let most = most.clamp(least, DIFF_WIDTH_MAX as f32);
                    this.tool.drag = Some(w.clamp(least, most).round());
                    cx.notify();
                }),
            )
            .child(
                div()
                    .size_full()
                    .overflow_hidden()
                    .when(cards, |d| d.rounded(z(PANEL_R)))
                    .flex()
                    .flex_col()
                    .child(tabs)
                    .child(div().flex_1().min_h(px(0.)).child(body)),
            )
            .when(!cards, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(z(8.))
                        .bottom(z(8.))
                        .w(px(1.))
                        .bg(hair),
                )
            })
            .children(edge);
        // It slides in from the right as it opens.
        let id = if place.over {
            "changes-over"
        } else {
            "changes-open"
        };
        let shown = crate::motion::animate(el, id, 160, crate::motion::ui_ease(), move |d, t| {
            let off = px(12. * (1. - t));
            let d = d.opacity(t);
            if place.over {
                d.right(-off)
            } else {
                d.left(off)
            }
        });
        Some(shown.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::{beside, columns, tab_named, TABS};
    use wraithgrid_core::config::LayoutNode;
    use wraithgrid_core::layout::{group, split};
    use wraithgrid_core::types::SplitDir::{Col, Row};

    #[test]
    fn the_panes_keep_their_width() {
        assert_eq!(beside(1000., 420., 440., 280.), Some(440.));
        // A panel saved wide gives way to the chat.
        assert_eq!(beside(966., 420., 792., 280.), Some(546.));
        assert_eq!(beside(700., 420., 792., 280.), Some(280.));
        assert_eq!(beside(699., 420., 300., 280.), None);
    }

    #[test]
    fn columns_are_counted_side_by_side() {
        let pane = |id: &str| -> LayoutNode { group(id.into(), vec![]) };
        let row = split(Row, vec![pane("a"), pane("b")], &[]);
        assert_eq!(columns(&pane("a")), 1);
        assert_eq!(columns(&row), 2);
        assert_eq!(columns(&split(Col, vec![pane("c"), row], &[])), 2);
    }

    #[test]
    fn a_saved_tab_is_found_by_its_word() {
        for (tab, word, ..) in TABS {
            assert_eq!(tab_named(word), Some(tab));
        }
        assert_eq!(tab_named("Gone"), None);
    }
}
