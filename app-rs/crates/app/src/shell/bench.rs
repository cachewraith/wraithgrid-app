//! `WRAITHGRID_BENCH_SIDEBAR=N`: 6 s after the window opens, folds/unfolds the sidebar N
//! times, 700 ms apart, and prints each toggle's frames to stderr: the time to the first
//! frame, the longest gap between frames, and how many were drawn in 600 ms. A long chat
//! must cost what a short one does (only rows in view are laid out).

use super::Shell;
use gpui_kit::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static STARTED: AtomicBool = AtomicBool::new(false);

pub(super) fn maybe_start(window: &mut Window, cx: &mut Context<Shell>) {
    if let Ok(prompt) = std::env::var("WRAITHGRID_BENCH_PROMPT") {
        if !STARTED.swap(true, Ordering::Relaxed) {
            // `WRAITHGRID_BENCH_PROMPT`: 4 s in, sends this to the focused chat.
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let chat = this
                        .focused
                        .as_ref()
                        .and_then(|id| this.chats.get(id))
                        .or_else(|| this.chats.values().next())
                        .cloned();
                    if let Some(chat) = chat {
                        chat.update(cx, |c, cx| c.send_text(&prompt, window, cx));
                    }
                });
            })
            .detach();
        }
        return;
    }
    let Some(n) = std::env::var("WRAITHGRID_BENCH_SIDEBAR")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    else {
        return;
    };
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    cx.spawn_in(window, async move |this, cx| {
        cx.background_executor().timer(Duration::from_secs(6)).await;
        let mut firsts = Vec::new();
        let mut maxes = Vec::new();
        for i in 0..n {
            let frames: Rc<RefCell<Vec<Instant>>> = Rc::default();
            let t0 = Instant::now();
            let f = frames.clone();
            let _ = this.update_in(cx, |this, window, cx| {
                this.update(cx, |c| {
                    c.settings.sidebar_collapsed = !c.settings.sidebar_collapsed
                });
                frames_after(f, t0, window, cx);
            });
            cx.background_executor()
                .timer(Duration::from_millis(700))
                .await;
            let fr = frames.borrow();
            let first = fr.first().map_or(0., |t| (*t - t0).as_secs_f64() * 1e3);
            let mut last = t0;
            let mut max = 0f64;
            for t in fr.iter() {
                max = max.max((*t - last).as_secs_f64() * 1e3);
                last = *t;
            }
            eprintln!(
                "bench: toggle {i}: first frame {first:.1} ms, longest gap {max:.1} ms, {} frames",
                fr.len()
            );
            firsts.push(first);
            maxes.push(max);
        }
        let med = |v: &mut Vec<f64>| {
            v.sort_by(|a, b| a.total_cmp(b));
            v.get(v.len() / 2).copied().unwrap_or(0.)
        };
        eprintln!(
            "bench: median first frame {:.1} ms, median longest gap {:.1} ms",
            med(&mut firsts),
            med(&mut maxes)
        );
        eprintln!("bench: done");
    })
    .detach();
}

fn frames_after(
    f: Rc<RefCell<Vec<Instant>>>,
    t0: Instant,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    cx.on_next_frame(window, move |_, window, cx| {
        let now = Instant::now();
        f.borrow_mut().push(now);
        if now - t0 < Duration::from_millis(600) {
            window.refresh();
            frames_after(f, t0, window, cx);
        }
    });
}
