//! Paced streaming (#240, 2.16 `usePacedText` in `ChatView.tsx`): the answer being written
//! shows a word at a time every 50ms instead of in the bursts it arrives in
//! (`wraithgrid_chat::pace`). Only the drawing waits; the thread and the saved view hold all of
//! it. Everything shows at once when the turn ends (or a step comes next), when the reader
//! scrolls, and when the view was away (another chat, a hidden pane); with motion off it is
//! never paced.

use std::time::{Duration, Instant};

use gpui_kit::*;
use wraithgrid_chat::pace::{StreamPace, REVEAL_MS};
use wraithgrid_chat::ChatItem;

use super::ChatView;

/// Not drawn for this long: the view was away, and catches up.
const AWAY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct Pacer {
    pace: StreamPace,
    /// When the paced answer was last drawn, and the last step.
    drawn: Option<Instant>,
    stepped: Option<Instant>,
    task: Option<Task<()>>,
}

impl Pacer {
    /// The reader scrolled: all that came shows now.
    pub fn catch_up(&mut self) {
        self.pace.catch_up();
    }
}

impl ChatView {
    /// What of answer `id` to draw now.
    pub(super) fn paced<'a>(
        &mut self,
        id: &str,
        text: &'a str,
        streaming: bool,
        cx: &mut Context<Self>,
    ) -> &'a str {
        let p = &mut self.pacer;
        if !streaming || crate::motion::x() <= 0. {
            if p.pace.id() == Some(id) {
                p.pace.clear();
            }
            return text;
        }
        let chars = text.chars().count();
        p.pace.follow(id, chars);
        p.drawn = Some(Instant::now());
        if p.pace.behind(chars) && p.task.is_none() {
            p.stepped = Some(Instant::now());
            p.task = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(REVEAL_MS))
                    .await;
                match this.update(cx, |this, cx| this.pace_step(cx)) {
                    Ok(true) => {}
                    _ => break,
                }
            }));
        }
        self.pacer.pace.visible(id, text)
    }

    /// One 50ms step; false when nothing is waiting any more (the loop ends).
    fn pace_step(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.pacer.pace.id().and_then(|id| {
            self.thread.items.iter().rev().find_map(|it| match it {
                ChatItem::Assistant { id: i, text, .. } if i == id => Some(text.chars().count()),
                _ => None,
            })
        });
        let p = &mut self.pacer;
        let now = Instant::now();
        let Some(target) = text.filter(|_| self.thread.busy) else {
            p.pace.clear();
            p.task = None;
            return false;
        };
        if p.drawn.is_none_or(|at| now - at > AWAY) {
            p.pace.catch_up();
        }
        let dt = p
            .stepped
            .map_or(REVEAL_MS as f64, |at| (now - at).as_secs_f64() * 1000.);
        p.stepped = Some(now);
        if p.pace.tick(target, dt) {
            cx.notify();
        }
        if p.pace.behind(target) {
            return true;
        }
        p.task = None;
        false
    }
}
