//! `WRAITHGRID_BENCH_SIDEBAR=N`: 6 s after the window opens, folds/unfolds the sidebar N
//! times, 700 ms apart, and prints each toggle's frames to stderr: the time to the first
//! frame, the longest gap between frames, and how many were drawn in 600 ms. A long chat
//! must cost what a short one does (only rows in view are laid out).
//!
//! `WRAITHGRID_BENCH_GRID=N` (#209): 6 s in, with a chatty command running in the first
//! terminal, N rounds of split (a new shell pane), zoom, un-zoom, a divider drag (one pointer
//! step per frame for 60 frames) and close; for each step it prints the gaps between frames
//! and each frame's work (the UI thread's CPU time from render to the end of paint,
//! `frame_probe`), then the median of the
//! rounds' p95s. Under 16.7 ms is a frame at 60 Hz.
//!
//! `WRAITHGRID_BENCH_UI=N` (#291): the same figures for N rounds of a new tab beside the first
//! chat, a switch between the two, closing it, the tool panel opening and closing, and the
//! chat gliding up and back down.

use super::Shell;
use gpui_kit::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static STARTED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// When this frame's render began, and the frames' work while a grid step records.
    static FRAME_START: Cell<Option<f64>> = const { Cell::new(None) };
    static WORK: RefCell<Option<Vec<(Instant, f64)>>> = const { RefCell::new(None) };
    static DRAG_AT: Cell<Option<Point<Pixels>>> = const { Cell::new(None) };
}

/// The UI thread's CPU time (ms): a frame's work, not counting time other processes took
/// the core (other builds on the machine); wall time where there is no thread clock.
fn cpu_ms() -> f64 {
    #[cfg(unix)]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: clock_gettime writes the timespec it is given.
        if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } == 0 {
            return ts.tv_sec as f64 * 1e3 + ts.tv_nsec as f64 / 1e6;
        }
    }
    static T0: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    T0.elapsed().as_secs_f64() * 1e3
}

/// The rounds `WRAITHGRID_BENCH_GRID` or `WRAITHGRID_BENCH_UI` asks for, and which steps.
fn steps_bench() -> Option<(usize, &'static [&'static str])> {
    static ON: std::sync::LazyLock<Option<(usize, &'static [&'static str])>> =
        std::sync::LazyLock::new(|| {
            let rounds = |name: &str| std::env::var(name).ok()?.parse::<usize>().ok();
            (rounds("WRAITHGRID_BENCH_GRID").map(|n| (n, &GRID_STEPS[..])))
                .or_else(|| rounds("WRAITHGRID_BENCH_UI").map(|n| (n, &UI_STEPS[..])))
        });
    *ON
}

/// The window's render begins (timed only under those benches or `WRAITHGRID_TERM_TIMING`).
pub(super) fn frame_begin() {
    if steps_bench().is_some() || crate::terminal::timing() {
        FRAME_START.set(Some(cpu_ms()));
    }
}

/// Last in the window: its paint ends the frame's work (render, layout, prepaint, paint).
pub(super) fn frame_probe() -> Option<AnyElement> {
    if steps_bench().is_none() && !crate::terminal::timing() {
        return None;
    }
    Some(
        canvas(
            |_, _, _| {},
            |_, _, _, _| {
                let Some(start) = FRAME_START.take() else {
                    return;
                };
                let ms = cpu_ms() - start;
                if crate::terminal::timing() {
                    eprintln!(
                        "shell-frame: work {ms:.2} ms t={:.1}",
                        crate::terminal::stamp()
                    );
                }
                WORK.with_borrow_mut(|w| {
                    if let Some(w) = w.as_mut() {
                        w.push((Instant::now(), ms));
                    }
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element(),
    )
}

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
                        .or_else(|| this.chats.values().into_iter().next());
                    if let Some(chat) = chat {
                        chat.update(cx, |c, cx| c.send_text(&prompt, window, cx));
                    }
                });
            })
            .detach();
        }
        return;
    }
    if let Some((n, steps)) = steps_bench() {
        if !STARTED.swap(true, Ordering::Relaxed) {
            start_steps(n, steps, window, cx);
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
            let mut gaps = String::new();
            for t in fr.iter() {
                let gap = (*t - last).as_secs_f64() * 1e3;
                max = max.max(gap);
                gaps += &format!(" {gap:.0}");
                last = *t;
            }
            eprintln!(
                "bench: toggle {i}: first frame {first:.1} ms, longest gap {max:.1} ms, {} frames:{gaps}",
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

fn quantile(v: &[f64], q: f64) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    v.get(((v.len() as f64 - 1.) * q).round() as usize)
        .copied()
        .unwrap_or(0.)
}

const GRID_STEPS: [&str; 5] = ["split", "zoom", "unzoom", "drag", "close"];
const UI_STEPS: [&str; 7] = [
    "tab",
    "switch",
    "close",
    "panel",
    "unpanel",
    "glide-up",
    "glide-down",
];
/// How far the chat glides (px): a few hard turns of the wheel.
const GLIDE: f32 = 2400.;

/// The steps, N rounds of them: each step's frames are the ones the window draws by itself (the motion,
/// the drag's pointer steps, the terminal's output); nothing forces a full redraw.
fn start_steps(
    n: usize,
    steps: &'static [&'static str],
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let grid = steps == GRID_STEPS;
    cx.spawn_in(window, async move |this, cx| {
        cx.background_executor().timer(Duration::from_secs(6)).await;
        // A chatty command in the first terminal, as a dev server's log.
        let _ = this.update(cx, |this, cx| {
            let panes = &this.config().active().panes;
            if !grid {
                let chat = panes.iter().find(|p| this.chats.contains_key(&p.id));
                this.focused = chat.map(|p| p.id.clone());
                return cx.notify();
            }
            let first = panes.iter().find(|p| p.shell);
            if let Some(id) = first.map(|p| p.id.clone()) {
                this.host_for(&id)
                    .write(&id, "while :; do date; sleep 0.05; done\r");
            }
            cx.notify();
        });
        cx.background_executor().timer(Duration::from_secs(1)).await;
        let mut worst: Vec<Vec<(f64, f64)>> = vec![vec![]; steps.len()];
        for round in 0..n {
            let mut added: Option<String> = None;
            for (k, step) in steps.iter().enumerate() {
                WORK.set(Some(vec![]));
                let resized = crate::terminal::resizes_sent();
                let t0 = Instant::now();
                let ok = this.update_in(cx, |this, window, cx| {
                    match *step {
                        "split" | "tab" => {
                            let before: Vec<String> = (this.config().active().panes.iter())
                                .map(|p| p.id.clone())
                                .collect();
                            this.new_pane(None, cx);
                            added = (this.config().active().panes.iter())
                                .map(|p| p.id.clone())
                                .find(|id| !before.contains(id));
                            // A new pane opens as a tab; the grid's step puts it beside.
                            if let Some(id) = added.clone().filter(|_| grid) {
                                this.split_tab(&id, wraithgrid_core::types::SplitDir::Row, cx);
                            }
                        }
                        "zoom" | "unzoom" => this.toggle_zoom(added.clone(), cx),
                        "drag" => drag_frames(this, 0, window, cx),
                        "switch" => {
                            this.step_tab(1, false, window, cx);
                        }
                        "panel" | "unpanel" => this.toggle_changes(window, cx),
                        "glide-up" | "glide-down" => {
                            let by = if *step == "glide-up" { -GLIDE } else { GLIDE };
                            let chat = this.focused.as_ref().and_then(|id| this.chats.get(id));
                            if let Some(chat) = chat {
                                chat.update(cx, |c, cx| c.glide_by(by, cx));
                            }
                        }
                        _ => {
                            if let Some(id) = added.take() {
                                this.drop_pane(&id, false, cx);
                            }
                        }
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    return;
                }
                let wait = if *step == "drag" { 1600 } else { 700 };
                cx.background_executor()
                    .timer(Duration::from_millis(wait))
                    .await;
                let frames = WORK.take().unwrap_or_default();
                let resized = crate::terminal::resizes_sent() - resized;
                // The step's moving part: its first 300 ms (a drag: until it ends).
                let span = if *step == "drag" { 1500 } else { 300 };
                let moving: Vec<f64> = (frames.iter())
                    .filter(|(t, _)| *t - t0 < Duration::from_millis(span))
                    .map(|(_, w)| *w)
                    .collect();
                let gaps: Vec<f64> = (frames.windows(2))
                    .filter(|p| p[1].0 - t0 < Duration::from_millis(span))
                    .map(|p| (p[1].0 - p[0].0).as_secs_f64() * 1e3)
                    .collect();
                let first = frames.first().map_or(0., |f| (f.0 - t0).as_secs_f64() * 1e3);
                eprintln!(
                    "bench: round {round} {step}: {} frames, first after {first:.1} ms, gap p50 {:.1} p95 {:.1} ms, work p50 {:.1} p95 {:.1} max {:.1} ms, {resized} pty resizes",
                    moving.len(),
                    quantile(&gaps, 0.5),
                    quantile(&gaps, 0.95),
                    quantile(&moving, 0.5),
                    quantile(&moving, 0.95),
                    moving.iter().copied().fold(0., f64::max),
                );
                worst[k].push((quantile(&gaps, 0.95), quantile(&moving, 0.95)));
            }
        }
        for (k, step) in steps.iter().enumerate() {
            let gaps: Vec<f64> = worst[k].iter().map(|w| w.0).collect();
            let work: Vec<f64> = worst[k].iter().map(|w| w.1).collect();
            eprintln!(
                "bench: {step}: median p95 frame gap {:.1} ms, median p95 work {:.1} ms",
                quantile(&gaps, 0.5),
                quantile(&work, 0.5)
            );
        }
        eprintln!("bench: done");
    })
    .detach();
}

/// A divider drag as a hand makes it: one pointer step per frame for 60 frames, out 180px
/// and back, on the outermost split's first divider.
fn drag_frames(this: &mut Shell, i: usize, window: &mut Window, cx: &mut Context<Shell>) {
    if i == 0 {
        let Some(b) = this.split_bounds.borrow().get(&vec![]).copied() else {
            return;
        };
        let at = b.center();
        let dir = match this.config().active().layout.as_ref() {
            Some(wraithgrid_core::config::LayoutNode::Split { dir, .. }) => *dir,
            _ => wraithgrid_core::types::SplitDir::Row,
        };
        this.start_drag(vec![], 0, dir, at);
        DRAG_AT.set(Some(at));
    }
    cx.on_next_frame(window, move |this, window, cx| {
        let Some(at) = DRAG_AT.get() else { return };
        if i >= 60 {
            this.finish_drag(cx);
            DRAG_AT.set(None);
            return;
        }
        let x = 180. * (std::f32::consts::PI * (i as f32 + 1.) / 60.).sin();
        this.drag_to(at + point(px(x), px(x * 0.6)), cx);
        drag_frames(this, i + 1, window, cx);
    });
}
