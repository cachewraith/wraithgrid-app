//! The issue a chat was started from (#276), on a line over its message box: its key and title
//! (a click opens its page), and its status, which is asked for and changed only on a click.
//! The issue is on the pane (`Pane::task`), so it stays after a restart and after the chat goes
//! on under another account or CLI.

use crate::tokens::cpx;
use std::path::PathBuf;
use wraithgrid_i18n::t;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use wraithgrid_core::task_link::{TaskLink, TaskSource};
use wraithgrid_git::GitCli;
use wraithgrid_tasks::{Fail, Github, Integrations, Move, Stage, Status, Tracker};

use crate::a11y::A11y as _;
use crate::page::{pal, z};

/// The status popup's content.
enum Choices {
    Loading,
    Failed(String),
    Here(Status, Vec<Move>),
}

type Unlink = Box<dyn Fn(&mut Window, &mut App)>;

pub struct TaskLine {
    link: TaskLink,
    /// The chat's folder: where `gh` runs.
    cwd: PathBuf,
    /// The status as last asked or set.
    known: Option<Status>,
    open: bool,
    choices: Choices,
    /// Bumped by every question: an older answer is dropped.
    asked: u64,
    setting: bool,
    unlink: Unlink,
}

/// The linked issue's tracker, wherever the issue is.
fn tracker(link: &TaskLink, cwd: &std::path::Path) -> Result<Box<dyn Tracker>, Fail> {
    if link.source == TaskSource::Github {
        let gh = crate::changes::gh();
        return Github::of(link, GitCli::default(), gh, cwd)
            .map(|g| Box::new(g) as Box<dyn Tracker>)
            .ok_or(Fail::NotFound);
    }
    Integrations::open()
        .linked(link)
        .map(|s| s as Box<dyn Tracker>)
}

impl TaskLine {
    pub fn new(
        link: TaskLink,
        cwd: PathBuf,
        unlink: impl Fn(&mut Window, &mut App) + 'static,
    ) -> TaskLine {
        TaskLine {
            link,
            cwd,
            known: None,
            open: false,
            choices: Choices::Loading,
            asked: 0,
            setting: false,
            unlink: Box::new(unlink),
        }
    }

    /// Opens the statuses the issue can go to from where it is now.
    fn toggle(&mut self, cx: &mut Context<Self>) {
        self.open = !self.open;
        cx.notify();
        if !self.open || self.setting {
            return;
        }
        self.choices = Choices::Loading;
        self.asked += 1;
        let (asked, link, cwd) = (self.asked, self.link.clone(), self.cwd.clone());
        cx.spawn(async move |this, cx| {
            let source = link.source;
            let got = cx
                .background_spawn(async move {
                    let t = tracker(&link, &cwd)?;
                    let now = t.task(&link.key)?.row.status;
                    Ok::<_, Fail>((now, t.moves(&link.key)?))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.asked != asked {
                    return;
                }
                this.choices = match got {
                    Ok((now, moves)) => {
                        this.known = Some(now.clone());
                        // Jira offers the way back to where it is, too.
                        let others = moves.into_iter().filter(|m| m.name != now.name).collect();
                        Choices::Here(now, others)
                    }
                    Err(f) => Choices::Failed(f.say(source)),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// A status was clicked: the only place that changes one.
    fn set(&mut self, to: Move, cx: &mut Context<Self>) {
        if self.setting {
            return;
        }
        self.setting = true;
        self.asked += 1;
        self.choices = Choices::Loading;
        cx.notify();
        let (link, cwd) = (self.link.clone(), self.cwd.clone());
        cx.spawn(async move |this, cx| {
            let source = link.source;
            let status = Status {
                name: to.name.clone(),
                stage: to.stage,
            };
            let done = cx
                .background_spawn(async move { tracker(&link, &cwd)?.set_status(&link.key, &to) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.setting = false;
                match done {
                    Ok(()) => {
                        this.known = Some(status);
                        this.open = false;
                    }
                    Err(f) => {
                        this.open = true;
                        this.choices = Choices::Failed(f.say(source));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn popup(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = pal(cx);
        let note = |text: String, color: Hsla| {
            div()
                .px(z(8.))
                .py(z(6.))
                .text_size(z(13.))
                .line_height(relative(1.45))
                .text_color(color)
                .child(text)
        };
        let list = div()
            .id("task-status-list")
            .role(Role::Menu)
            .aria_label(t!("Change the issue\u{2019}s status"))
            .occlude()
            .w(z(240.))
            .max_h(z(300.))
            .overflow_y_scroll()
            .mb(z(4.))
            .p(z(4.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(p.panel)
            .shadow(crate::page::pop_shadow(cx));
        let list = match &self.choices {
            Choices::Loading => list.child(note(
                if self.setting {
                    t!("Changing\u{2026}")
                } else {
                    t!("Asking\u{2026}")
                }
                .into(),
                p.mu,
            )),
            Choices::Failed(e) => list.child(note(e.clone(), p.err)),
            Choices::Here(now, moves) => list
                .child(note(
                    if moves.is_empty() {
                        t!("{key} is {name}.", key = self.link.key, name = now.name)
                    } else {
                        t!("{key} is {name}. Change it to:", key = self.link.key, name = now.name)
                    },
                    p.fa,
                ))
                .when(moves.is_empty(), |d| {
                    d.child(note(
                        t!("{label} offers you no other status. Your account may need permission to change it: ask the project\u{2019}s admin.", label = self.link.source.label()),
                        p.mu,
                    ))
                })
                .children(moves.iter().enumerate().map(|(i, m)| {
                    let to = m.clone();
                    div()
                        .id(SharedString::from(format!("task-to-{i}")))
                        .role(Role::MenuItem)
                        .aria_label(m.name.clone())
                        .min_h(z(30.))
                        .px(z(8.))
                        .flex()
                        .items_center()
                        .gap(z(8.))
                        .rounded(crate::tokens::r2())
                        .cursor_pointer()
                        .text_size(z(13.))
                        .child(crate::motion::glow(None, p.fill2, crate::tokens::r2()))
                        .child(dot(m.stage, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .child(m.name.clone()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.set(to.clone(), cx)))
                })),
        };
        let size = window.viewport_size();
        div()
            .absolute()
            .right_0()
            .top_0()
            .child(
                deferred(
                    anchored().position(point(px(0.), px(0.))).child(
                        div()
                            .id("task-status-scrim")
                            .occlude()
                            .w(size.width)
                            .h(size.height)
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.open = false;
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    ),
                )
                .with_priority(3),
            )
            .child(
                deferred(
                    anchored()
                        .anchor(Anchor::BottomRight)
                        .snap_to_window_with_margin(cpx(8.))
                        .child(crate::motion::rise_in(list, "task-status-in", 130, 4.)),
                )
                .with_priority(4),
            )
            .into_any_element()
    }
}

/// The Tasks tab's status dot: a ring to do, blue at work, green done.
fn dot(stage: Stage, cx: &App) -> Div {
    use gpui_kit::component::ActiveTheme as _;
    let t = cx.theme();
    let d = div().flex_none().size(z(7.)).rounded_full();
    match stage {
        Stage::Todo => d.border_1().border_color(t.muted_foreground),
        Stage::Doing => d.bg(t.info),
        Stage::Done => d.bg(t.success),
    }
}

impl Render for TaskLine {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        let (key, title) = (self.link.key.clone(), self.link.title.clone());
        let url = self.link.url.clone();
        let tip = SharedString::from(t!(
            "{title}\nOpen on {label}",
            title = title,
            label = self.link.source.label()
        ));
        let label = self
            .known
            .as_ref()
            .map_or_else(|| t!("Status").to_string(), |s| s.name.clone());
        let status = div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id("task-status")
                    .a11y_button(t!("Status of {key}: {label}", key = key, label = label))
                    .aria_expanded(self.open)
                    .h(z(24.))
                    .px(z(8.))
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .rounded(crate::tokens::r2())
                    .cursor_pointer()
                    .child(crate::motion::glow(None, p.fill, crate::tokens::r2()))
                    .hover(|d| d.text_color(p.tx))
                    .children(self.known.as_ref().map(|s| dot(s.stage, cx)))
                    .child(label)
                    .children(crate::icons::named("Chevron", z(11.), p.fa).map(|i| {
                        i.with_transformation(Transformation::rotate(radians(
                            std::f32::consts::FRAC_PI_2,
                        )))
                    }))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle(cx))),
            )
            .when(self.open, |d| d.child(self.popup(window, cx)));
        div()
            .id("task-line")
            .role(Role::Group)
            .aria_label(t!("Linked issue {key}", key = key))
            .mx_2()
            .mt_2()
            .pl(cpx(12.))
            .pr(cpx(6.))
            .min_h(cpx(32.))
            .flex()
            .items_center()
            .gap_2()
            .text_size(cpx(13.))
            .text_color(p.mu)
            .children(crate::icons::named("List", z(13.), p.fa))
            .child(
                div()
                    .id("task-open")
                    .a11y_button(t!("Open {key}", key = key))
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .cursor_pointer()
                    .hover(|d| d.text_color(p.tx))
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    .child(format!("{key}  {title}"))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            )
            .child(status)
            .child(
                crate::page::icon_btn("task-unlink", t!("Unlink the issue"), "Close", cx)
                    .tooltip(|window, cx| {
                        crate::tooltip::tip(t!("Unlink the issue from this chat")).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, window, cx| (this.unlink)(window, cx))),
            )
    }
}
