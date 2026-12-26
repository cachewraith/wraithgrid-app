//! Computer use (#289) over a chat's message box: the question whether its agent may use an app,
//! what the agent does there now, Pause and Stop, and the list of all it did. What is allowed
//! and done is the `computer` crate's and `shell/computer.rs`'s; this draws it.

use crate::tokens::cpx;
use std::rc::Rc;
use std::sync::Arc;
use wraithgrid_i18n::{t, tr};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_computer::flow::Flow;
use wraithgrid_computer::grants::Who;
use wraithgrid_computer::policy::{short_path, App as Program};

use crate::chat_view::cards::card_button;
use crate::page::{pal, Btn};

/// Actions the list keeps.
const LOG_MAX: usize = 2_000;

#[derive(Clone, Copy, PartialEq)]
pub enum Said {
    Allow,
    Deny,
    Pause,
    Resume,
    Stop,
    /// The line is put away after a stop.
    Close,
}

pub struct Question {
    pub app: Program,
    /// Whose agent asked: a chat that went on as another account has to ask again.
    pub who: Who,
    pub answer: futures::channel::oneshot::Sender<bool>,
}

/// Why the chat may use nothing any more, in words for each.
#[derive(Clone, Copy)]
pub struct Ended {
    pub user: &'static str,
    pub agent: &'static str,
}

struct Entry {
    text: String,
    failed: bool,
}

type On = Rc<dyn Fn(Said, &mut Window, &mut App)>;

pub struct ComputerLine {
    pub question: Option<Question>,
    /// Names of the apps the chat may use now.
    pub apps: Vec<String>,
    /// Pause is for every chat at once: asked there, not kept here too.
    flow: Arc<Flow>,
    shortcut: Option<&'static str>,
    now: Vec<String>,
    log: Vec<Entry>,
    /// How many of `log` the transcript has.
    noted: usize,
    open: bool,
    ended: Option<Ended>,
    on: On,
}

impl ComputerLine {
    pub fn new(
        flow: Arc<Flow>,
        on: impl Fn(Said, &mut Window, &mut App) + 'static,
    ) -> ComputerLine {
        ComputerLine {
            question: None,
            apps: vec![],
            flow,
            shortcut: None,
            now: vec![],
            log: vec![],
            noted: 0,
            open: false,
            ended: None,
            on: Rc::new(on),
        }
    }

    pub fn begin(&mut self, what: String, cx: &mut Context<Self>) {
        self.now.push(what);
        cx.notify();
    }

    /// `what` as given to [`Self::begin`], and how it went.
    pub fn end(&mut self, what: &str, text: String, failed: bool, cx: &mut Context<Self>) {
        if let Some(i) = self.now.iter().position(|n| n == what) {
            self.now.remove(i);
        }
        self.log.push(Entry { text, failed });
        let over = self.log.len().saturating_sub(LOG_MAX);
        self.log.drain(..over);
        self.noted = self.noted.saturating_sub(over);
        cx.notify();
    }

    pub fn is_busy(&self) -> bool {
        !self.now.is_empty()
    }

    /// The user allowed `app`.
    pub fn allowed(&mut self, app: String, shortcut: Option<&'static str>, cx: &mut Context<Self>) {
        self.apps.push(app);
        (self.shortcut, self.ended) = (shortcut, None);
        cx.notify();
    }

    /// What the agent is told when it goes on after [`Self::over`].
    pub fn ended(&self) -> Option<&'static str> {
        self.ended.map(|e| e.agent)
    }

    /// The chat may use nothing any more, and why.
    pub fn over(&mut self, why: Ended, cx: &mut Context<Self>) {
        self.apps.clear();
        self.question = None;
        self.ended = Some(why);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        (self.ended, self.open) = (None, false);
        cx.notify();
    }

    /// What was done since the last time, for the chat's transcript.
    pub fn take_note(&mut self) -> Option<String> {
        let new = &self.log[self.noted..];
        let note = note(new.iter().map(|e| e.text.as_str()));
        self.noted = self.log.len();
        note
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        said: Said,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let on = self.on.clone();
        crate::page::btn(id, label, None, Btn::Ghost, true, true, cx)
            .on_click(move |_, window, cx| on(said, window, cx))
    }

    fn card(&self, q: &Question, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let answer = |id: &str, label: &'static str, said: Said| {
            let on = self.on.clone();
            card_button(id.to_string(), label, said == Said::Allow, cx)
                .on_click(move |_, window, cx| on(said, window, cx))
        };
        let title = t!("Let this chat’s agent use {name}?", name = q.app.name);
        div()
            .id("computer-ask")
            .role(Role::AlertDialog)
            .aria_label(title.clone())
            .mt_2()
            .mb_2()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .rounded(crate::tokens::r3())
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(rems(0.8125))
                    .children(crate::icons::named("Monitor", cpx(15.), theme.warning))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .text_size(cpx(13.))
                    .line_height(relative(1.45))
                    .text_color(theme.muted_foreground)
                    .child(t!(
                        "It can read the app’s windows, click, type and scroll in them, until \
                         this chat ends, goes on as another account, or you stop it. Password \
                         fields stay hidden from it."
                    ))
                    .child(
                        div()
                            .mt_1()
                            .font_family(crate::terminal::mono(cx))
                            .text_size(cpx(12.))
                            .child(short_path(&q.app).chars().take(300).collect::<String>()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(answer("computer-allow", t!("Allow"), Said::Allow))
                    .child(div().flex_1())
                    .child(answer("computer-deny", t!("Don’t allow"), Said::Deny)),
            )
            .into_any_element()
    }

    fn words(&self) -> Option<String> {
        if let Some(now) = self.now.last() {
            return Some(if self.flow.is_paused() {
                t!("Paused before: {now}", now = now)
            } else {
                format!("{now}…")
            });
        }
        if let Some(e) = self.ended {
            return Some(tr(e.user).into());
        }
        if self.apps.is_empty() {
            return None;
        }
        let apps = self.apps.join(", ");
        if self.flow.is_paused() {
            return Some(t!(
                "Paused. This chat’s agent can’t use {apps} until you resume.",
                apps = apps
            ));
        }
        let stop = self.shortcut.map_or(String::new(), |s| {
            format!(" {}", t!("{s} stops it.", s = s))
        });
        Some(t!(
            "This chat’s agent can use {apps}.{stop}",
            apps = apps,
            stop = stop
        ))
    }
}

/// One paragraph: `Computer use: read gedit · clicked …`, what was repeated once. None when
/// nothing was done.
fn note<'a>(done: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut all: Vec<(&str, usize)> = vec![];
    for d in done {
        match all.last_mut() {
            Some((last, n)) if *last == d => *n += 1,
            _ => all.push((d, 1)),
        }
    }
    let said = |(d, n): &(&str, usize)| match n {
        1 => d.to_string(),
        n => t!("{d} ({n} times)", d = d, n = n),
    };
    let all: Vec<String> = all.iter().map(said).collect();
    (!all.is_empty()).then(|| t!("Computer use: {all}", all = all.join(" · ")))
}

impl Render for ComputerLine {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let p = pal(cx);
        let card = self.question.as_ref().map(|q| self.card(q, cx));
        let busy = self.is_busy();
        let live = !self.apps.is_empty() || busy;
        let bar = self.words().map(|words| {
            div()
                .id("computer-line")
                .role(Role::Status)
                .aria_label(words.clone())
                .mx_2()
                .mt_2()
                .pl(cpx(12.))
                .min_h(cpx(32.))
                .flex()
                .items_center()
                .gap(cpx(6.))
                .text_size(cpx(13.))
                .text_color(p.mu)
                .map(|d| {
                    if busy && !self.flow.is_paused() {
                        d.child(crate::motion::orbit(
                            "computer-now",
                            12.,
                            1.5,
                            crate::theme::accent(cx),
                            1100,
                        ))
                    } else {
                        d.children(crate::icons::named("Monitor", cpx(13.), p.fa))
                    }
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .when(busy, |d| d.text_color(theme.foreground))
                        .child(words),
                )
                .when(!self.log.is_empty(), |d| {
                    let label = if self.open {
                        t!("Hide list")
                    } else {
                        t!("Show list")
                    };
                    d.child(
                        crate::page::btn("computer-list", label, None, Btn::Ghost, true, true, cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open = !this.open;
                                cx.notify();
                            })),
                    )
                })
                .when(live && self.flow.is_paused(), |d| {
                    d.child(self.button("computer-resume", t!("Resume"), Said::Resume, cx))
                })
                .when(live && !self.flow.is_paused(), |d| {
                    d.child(self.button("computer-pause", t!("Pause"), Said::Pause, cx))
                })
                .when(live, |d| {
                    d.child(self.button("computer-stop", t!("Stop"), Said::Stop, cx))
                })
                .when(!live, |d| {
                    d.child(self.button("computer-close", t!("Close"), Said::Close, cx))
                })
        });
        let list = (bar.is_some() && self.open && !self.log.is_empty()).then(|| {
            div()
                .id("computer-log")
                .role(Role::List)
                .aria_label(t!("What the agent did in other apps"))
                .mx_2()
                .max_h(cpx(160.))
                .overflow_y_scroll()
                .px(cpx(12.))
                .py(cpx(6.))
                .border_t_1()
                .border_color(theme.foreground.opacity(0.08))
                .text_size(cpx(12.))
                .line_height(cpx(18.))
                .text_color(p.mu)
                // The newest first.
                .children(self.log.iter().rev().map(|e| {
                    div()
                        .truncate()
                        .when(e.failed, |x| x.text_color(theme.warning))
                        .child(SharedString::from(e.text.clone()))
                }))
        });
        div()
            .flex()
            .flex_col()
            .children(card)
            .children(bar)
            .children(list)
    }
}

/// The sign on the screen while an agent uses an app: dark, with the words and nothing else, so
/// it reads on any wallpaper.
#[cfg(target_os = "linux")]
pub fn paint_sign(text: &str, scale: f64) -> Option<wraithgrid_computer::Painted> {
    use cairo::{Context as Draw, FontSlant, FontWeight as Weight, Format, ImageSurface};
    let (size, pad) = (13. * scale, 14. * scale);
    let font = |c: &Draw| {
        c.select_font_face("sans-serif", FontSlant::Normal, Weight::Normal);
        c.set_font_size(size);
    };
    let probe = Draw::new(&ImageSurface::create(Format::Rgb24, 1, 1).ok()?).ok()?;
    font(&probe);
    let width = probe.text_extents(text).ok()?.x_advance();
    let dot = 7. * scale;
    let (w, h) = (
        (width + 2. * pad + 2. * dot).ceil().min(4_000.) as i32,
        (30. * scale).ceil() as i32,
    );
    let mut s = ImageSurface::create(Format::Rgb24, w, h).ok()?;
    {
        let c = Draw::new(&s).ok()?;
        c.set_source_rgb(0.09, 0.09, 0.1);
        c.paint().ok()?;
        // The colour of something that waits for or watches the user.
        c.set_source_rgb(0.95, 0.65, 0.2);
        let r = dot / 2.;
        c.arc(pad + r, h as f64 / 2., r, 0., std::f64::consts::TAU);
        c.fill().ok()?;
        font(&c);
        c.set_source_rgb(0.95, 0.95, 0.95);
        c.move_to(pad + 2. * dot, h as f64 / 2. + size * 0.35);
        c.show_text(text).ok()?;
    }
    s.flush();
    let stride = s.stride() as usize;
    let data = s.data().ok()?;
    let line = w as usize * 4;
    let bgrx = data
        .chunks(stride)
        .take(h as usize)
        .flat_map(|r| r[..line].iter().copied())
        .collect();
    Some(wraithgrid_computer::Painted {
        w: w as u16,
        h: h as u16,
        bgrx,
    })
}

#[cfg(not(target_os = "linux"))]
pub fn paint_sign(_: &str, _: f64) -> Option<wraithgrid_computer::Painted> {
    None
}

#[cfg(test)]
mod tests {
    use super::note;
    #[cfg(target_os = "linux")]
    use super::paint_sign;

    #[test]
    fn each_action_is_in_the_note() {
        assert_eq!(note([].into_iter()), None);
        assert_eq!(
            note(["Read gedit", "Scrolled", "Scrolled", "Clicked “Save”"].into_iter()).unwrap(),
            "Computer use: Read gedit · Scrolled (2 times) · Clicked “Save”"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_sign_has_words_on_it() {
        let p = paint_sign("Wraithgrid: an agent is using gedit", 2.).unwrap();
        assert_eq!(p.bgrx.len(), p.w as usize * p.h as usize * 4);
        assert!(p.w > 200 && p.h == 60);
        // On an X server that takes the bytes as they are, blue first.
        assert!(p.bgrx.chunks(4).any(|c| c[0] > 200 && c[2] > 200));
    }
}
