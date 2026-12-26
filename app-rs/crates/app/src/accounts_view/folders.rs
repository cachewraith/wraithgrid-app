//! Account folders in the Accounts table (`Group` in `AccountsView.tsx`): one level of
//! folders, each a heading over its rows; drag a row onto a heading (or onto the rows without
//! a folder) to move it; double-click or right-click a heading to rename it. The view says
//! what to change; the window changes the config.

use crate::tokens::cpx;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::accounts::FOLDERS_MAX;
use wraithgrid_core::config::{AccountFolder, Config};
use wraithgrid_i18n::t;

use super::{AccountsEvent, AccountsView};
use crate::a11y::A11y as _;
use crate::settings::screen::{self as ui, fa, field, hair, ic, menu_layer, mu, z, MenuItem};
use wraithgrid_core::agent_cli::AgentCli;

#[derive(Clone, Debug, PartialEq)]
pub enum FolderOp {
    Create(String),
    Rename(String, String),
    Toggle(String),
    Delete(String),
    /// An account into a folder, or out of any (None).
    Move(String, Option<String>),
}

/// The folder being renamed and the folder whose menu is open.
#[derive(Default)]
pub(super) struct Folders {
    renaming: Option<(String, Entity<InputState>, Subscription)>,
    menu: Option<(String, Point<Pixels>)>,
}

impl Folders {
    /// A folder that went away takes its rename and menu with it.
    pub(super) fn forget_gone(&mut self, config: &Config) {
        let gone = |id: &String| !config.account_folders.iter().any(|f| &f.id == id);
        if self.renaming.as_ref().is_some_and(|(id, ..)| gone(id)) {
            self.renaming = None;
        }
        if self.menu.as_ref().is_some_and(|(id, _)| gone(id)) {
            self.menu = None;
        }
    }

    /// Closes the folder menu; whether one was open.
    pub(super) fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }
}

/// An account being dragged: the whole row, lifted, follows the pointer (`.acc-tr.dragging`,
/// `ui.css` 2366) while its place in the table stays empty.
#[derive(Clone)]
pub(super) struct AccountDrag {
    pub id: String,
    pub name: String,
    pub line: Option<String>,
    pub cli: AgentCli,
    pub signed_in: bool,
    pub panes: usize,
    /// The row's width as last drawn.
    pub width: Pixels,
}

impl Render for AccountDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let name = div()
            .flex()
            .items_center()
            .gap(z(10.))
            .min_w(px(0.))
            .child(crate::shell::provider_mark(
                self.cli.as_str(),
                &self.name,
                16.,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w(px(0.))
                    .line_height(relative(1.35))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(self.name.clone()),
                    )
                    .when_some(self.line.clone(), |d, l| {
                        d.child(
                            div()
                                .text_size(z(12.))
                                .text_color(fa(cx))
                                .truncate()
                                .child(l),
                        )
                    }),
            )
            .into_any_element();
        let status = if self.signed_in {
            div()
                .flex()
                .items_center()
                .gap(z(6.))
                .text_color(mu(cx))
                .child(div().size(z(6.)).rounded_full().bg(theme.success))
                .child(t!("Signed in"))
        } else {
            div()
                .flex()
                .items_center()
                .gap(z(6.))
                .text_color(theme.warning)
                .child(ic("Warn", 13., theme.warning))
                .child(t!("Not signed in"))
        };
        let num = div()
            .text_color(mu(cx))
            .child(self.panes.to_string())
            .into_any_element();
        let more = div()
            .size(z(28.))
            .flex()
            .items_center()
            .justify_center()
            .child(ic("More", 16., mu(cx)))
            .into_any_element();
        div()
            .w(self.width)
            .min_h(z(44.))
            .px(z(8.))
            .py(z(8.))
            .flex()
            .items_center()
            .gap(z(12.))
            .rounded(crate::tokens::r2())
            .bg(theme.popover)
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.25),
                offset: point(px(0.), cpx(6.)),
                blur_radius: cpx(18.),
                spread_radius: px(0.),
                inset: false,
            }])
            .text_size(z(13.))
            .text_color(theme.foreground)
            .children(super::columns(
                [
                    name,
                    AccountsView::provider_cell(self.cli, cx),
                    status.into_any_element(),
                    num,
                ],
                Some(more),
            ))
    }
}

impl AccountsView {
    fn folder_op(&mut self, op: FolderOp, cx: &mut Context<Self>) {
        self.folders.menu = None;
        cx.emit(AccountsEvent::Folder(op));
        cx.notify();
    }

    fn new_folder(&mut self, cx: &mut Context<Self>) {
        let n = self.config.account_folders.len() + 1;
        self.folder_op(FolderOp::Create(t!("Folder {n}", n = n)), cx);
    }

    fn start_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = self.config.account_folders.iter().find(|f| f.id == id) else {
            return;
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(f.name.clone())
                .validate(|t, _| super::within_name_max(t))
        });
        let fid = id.to_string();
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, input, e: &InputEvent, _, cx| match e {
                InputEvent::PressEnter { .. } | InputEvent::Blur => {
                    if this.folders.renaming.take().is_none() {
                        return;
                    }
                    let name = input.read(cx).value().trim().to_string();
                    if !name.is_empty() {
                        this.folder_op(FolderOp::Rename(fid.clone(), name), cx);
                    }
                    cx.notify();
                }
                _ => {}
            },
        );
        window.focus(&input.focus_handle(cx), cx);
        self.folders.renaming = Some((id.to_string(), input, sub));
        self.folders.menu = None;
        cx.notify();
    }

    /// One folder's heading (a drop target) and its rows; `folder` None: the accounts in no
    /// folder, with a heading only once there are folders.
    pub(super) fn group(
        &mut self,
        folder: Option<AccountFolder>,
        rows: Vec<AnyElement>,
        show_head: bool,
        first: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let count = rows.len();
        let collapsed = folder.as_ref().is_some_and(|f| f.collapsed);
        let key = folder.as_ref().map_or("root".to_string(), |f| f.id.clone());
        let group_name = SharedString::from(format!("acc-grp-hd-{key}"));
        let renaming = folder.as_ref().and_then(|f| {
            self.folders
                .renaming
                .as_ref()
                .filter(|(id, ..)| *id == f.id)
                .map(|(_, input, _)| input.clone())
        });
        let head = show_head.then(|| {
            let mut head = div()
                .id(SharedString::from(format!("acc-grp-head-{key}")))
                .group(group_name.clone())
                .pt(z(16.))
                .pb(z(6.))
                .px(z(8.))
                .flex()
                .items_center()
                .gap(z(6.))
                .text_size(z(12.))
                .text_color(fa(cx))
                .when(!first, |d| d.border_t_1().border_color(hair(cx)));
            if let Some(f) = &folder {
                let (tg, rn, menu_id, rm) =
                    (f.id.clone(), f.id.clone(), f.id.clone(), f.id.clone());
                let f2 = ui::fill2(cx);
                head = head
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.folders.menu = Some((menu_id.clone(), e.position));
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("acc-grp-tg-{}", f.id)))
                            .role(Role::Button)
                            .aria_label(format!(
                                "{} {}",
                                if collapsed {
                                    t!("Expand")
                                } else {
                                    t!("Collapse")
                                },
                                f.name
                            ))
                            .aria_expanded(!collapsed)
                            .size(z(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(crate::tokens::r1())
                            .cursor_pointer()
                            .child(crate::motion::glow(None, f2, crate::tokens::r1()))
                            .child(
                                crate::icons::named("Chevron", z(12.), fa(cx))
                                    .map(|s| {
                                        s.with_transformation(Transformation::rotate(
                                            if collapsed {
                                                radians(0.)
                                            } else {
                                                radians(std::f32::consts::FRAC_PI_2)
                                            },
                                        ))
                                        .into_any_element()
                                    })
                                    .unwrap_or_else(|| div().into_any_element()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.folder_op(FolderOp::Toggle(tg.clone()), cx)
                            })),
                    )
                    .child(match renaming {
                        // Esc leaves the name as it was (`:338`).
                        Some(input) => div()
                            .w(z(180.))
                            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                                if e.keystroke.key == "escape" {
                                    cx.stop_propagation();
                                    this.folders.renaming = None;
                                    cx.notify();
                                }
                            }))
                            .child(field(&input, None, 24., cx).text_size(z(12.)))
                            .into_any_element(),
                        None => div()
                            .id(SharedString::from(format!("acc-grp-nm-{}", f.id)))
                            .cursor_pointer()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(mu(cx))
                            .child(f.name.clone())
                            .tooltip(|window, cx| {
                                crate::tooltip::tip(t!("Double-click or right-click to rename"))
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                                if e.click_count() == 2 {
                                    this.start_rename(&rn, window, cx);
                                }
                            }))
                            .into_any_element(),
                    })
                    .child(format!("· {count}"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id(SharedString::from(format!("acc-grp-rm-{}", f.id)))
                            .a11y_button(t!(
                                "Delete folder {name} (its accounts stay)",
                                name = f.name
                            ))
                            .size(z(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(crate::tokens::r2())
                            .cursor_pointer()
                            .opacity(0.)
                            .group_hover(group_name.clone(), |d| d.opacity(1.))
                            .child(crate::motion::glow(None, f2, crate::tokens::r2()))
                            .hover(|d| d.opacity(1.))
                            .child(ic("Close", 12., mu(cx)))
                            .tooltip(|window, cx| {
                                crate::tooltip::tip(t!("Delete folder (its accounts stay)"))
                                    .build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.folder_op(FolderOp::Delete(rm.clone()), cx)
                            })),
                    );
            } else {
                head = head.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(mu(cx))
                        .child(t!("No folder")),
                );
                head = head.child(format!("· {count}"));
            }
            head
        });
        let empty_note = (!collapsed && count == 0 && show_head).then(|| {
            div()
                .px(z(8.))
                .pt(z(10.))
                .pb(z(14.))
                .text_size(z(12.))
                .text_color(fa(cx))
                .child(if folder.is_some() {
                    t!("Drop accounts here.")
                } else {
                    t!("Drop here to take an account out of its folder.")
                })
        });
        let drop_to = folder.as_ref().map(|f| f.id.clone());
        let (over, line) = (ui::fill(cx), theme.foreground.opacity(0.16));
        let label = folder.as_ref().map_or(t!("No folder").to_string(), |f| {
            t!("Folder {name}", name = f.name)
        });
        div()
            .id(SharedString::from(format!("acc-grp-{key}")))
            .role(Role::RowGroup)
            .aria_label(label)
            .rounded(crate::tokens::r2())
            .border_1()
            .border_color(transparent_black())
            .drag_over::<AccountDrag>(move |d, _, _, _| d.bg(over).border_color(line))
            .on_drop(cx.listener(move |this, drag: &AccountDrag, _, cx| {
                this.folder_op(FolderOp::Move(drag.id.clone(), drop_to.clone()), cx)
            }))
            .children(head)
            .when(!collapsed, |d| d.children(rows))
            .children(empty_note)
            .into_any_element()
    }

    /// A folder heading's right-click menu.
    pub(super) fn folder_menu_layer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (id, at) = self.folders.menu.clone()?;
        let f = self
            .config
            .account_folders
            .iter()
            .find(|f| f.id == id)?
            .clone();
        let count = self.config.account_folders.len();
        let mut new = MenuItem::new(t!("New folder"), "Plus");
        new.enabled = count < FOLDERS_MAX;
        let mut delete = MenuItem::new(t!("Delete folder (accounts stay)"), "Trash");
        delete.danger = true;
        let items = vec![
            MenuItem::new(t!("Rename"), "Rename"),
            MenuItem::new(
                if f.collapsed {
                    t!("Expand")
                } else {
                    t!("Collapse")
                },
                "Folder",
            ),
            new,
            delete,
        ];
        Some(menu_layer(
            "acc-fold-menu",
            t!("Folder {name}", name = f.name),
            at,
            220.,
            items,
            move |this: &mut Self, i, window, cx| match i {
                0 => this.start_rename(&id, window, cx),
                1 => this.folder_op(FolderOp::Toggle(id.clone()), cx),
                2 => this.new_folder(cx),
                _ => this.folder_op(FolderOp::Delete(id.clone()), cx),
            },
            |this: &mut Self, _| this.folders.menu = None,
            window,
            cx,
        ))
    }
}
