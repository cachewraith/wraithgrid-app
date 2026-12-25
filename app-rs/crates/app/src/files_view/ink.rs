//! The code editor's colours (#277): `wraithgrid_files::syntax` read off the UI thread, drawn in
//! the theme's own terminal palette so every theme's code looks like its terminal. The kit's
//! highlighters stay off: they would colour (and re-read on every streamed word) the chats' code
//! blocks too.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::component::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
    InputHighlighterFactory, Rope,
};
use gpui_kit::*;
use wraithgrid_files::syntax::{colour_parts, Ink, Lang};

/// Typing goes on this long before the text is read again.
const PAUSE: Duration = Duration::from_millis(120);

type Pieces = Vec<(Range<usize>, Ink)>;

thread_local! {
    /// The palette of the theme drawn now; the editors read it as they paint.
    static PALETTE: Cell<Option<[Hsla; 8]>> = const { Cell::new(None) };
}

/// Takes the theme's colours, once per frame of the view.
pub(super) fn sync(cx: &App) {
    let Some(t) = cx.try_global::<crate::theme::TerminalColors>() else {
        return;
    };
    let a = t.ansi;
    let plain = t.foreground;
    // Comment, Text, Number, Keyword, Type, Function, Name, Tag.
    PALETTE.set(Some([
        crate::theme::faint(cx),
        a[2],
        a[3],
        a[5],
        a[6],
        a[4],
        plain.blend(a[6].opacity(0.45)),
        a[1],
    ]));
}

fn color(ink: Ink) -> Option<Hsla> {
    let p = PALETTE.get()?;
    Some(match ink {
        Ink::Comment => p[0],
        Ink::Text => p[1],
        Ink::Number => p[2],
        Ink::Keyword => p[3],
        Ink::Type => p[4],
        Ink::Function => p[5],
        Ink::Name => p[6],
        Ink::Tag => p[7],
    })
}

/// Colours for an editor on a file in `lang`; None leaves it plain.
pub(super) fn factory(lang: Option<Lang>) -> InputHighlighterFactory {
    Rc::new(move |name| {
        Some(Box::new(Colours {
            name: name.to_string().into(),
            lang: lang?,
            pieces: Rc::default(),
            read: false,
            stop: Arc::default(),
            _task: None,
        }))
    })
}

struct Colours {
    name: SharedString,
    lang: Lang,
    pieces: Rc<RefCell<Pieces>>,
    /// Read once already: the next readings wait for a pause in the typing.
    read: bool,
    stop: Arc<AtomicBool>,
    _task: Option<Task<()>>,
}

impl Drop for Colours {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Moves the pieces after an edit and drops those it touched, so the rest keeps its colours
/// until the text is read again.
fn shift(pieces: &mut Pieces, start: usize, old_end: usize, new_end: usize) {
    pieces.retain_mut(|(r, _)| {
        if r.end <= start {
            return true;
        }
        if r.start < old_end {
            return false;
        }
        r.start = r.start - old_end + new_end;
        r.end = r.end - old_end + new_end;
        true
    });
}

/// The runs that cover all of `range`, plain between the pieces.
fn runs(pieces: &Pieces, range: &Range<usize>) -> Vec<(Range<usize>, Option<Ink>)> {
    let mut out = Vec::new();
    let mut at = range.start;
    let first = pieces.partition_point(|(r, _)| r.end <= range.start);
    for (r, ink) in &pieces[first..] {
        if r.start >= range.end {
            break;
        }
        let (start, end) = (r.start.max(at), r.end.min(range.end));
        if at < start {
            out.push((at..start, None));
        }
        if start < end {
            out.push((start..end, Some(*ink)));
            at = end;
        }
    }
    if at < range.end {
        out.push((at..range.end, None));
    }
    out
}

impl InputHighlighter for Colours {
    fn language(&self) -> SharedString {
        self.name.clone()
    }

    fn update(
        &mut self,
        edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        window: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        if let Some(e) = edit {
            shift(
                &mut self.pieces.borrow_mut(),
                e.start_byte,
                e.old_end_byte,
                e.new_end_byte,
            );
        }
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        let (lang, stop, text) = (self.lang, self.stop.clone(), text.clone());
        let pieces = self.pieces.clone();
        let pause = std::mem::replace(&mut self.read, true).then_some(PAUSE);
        self._task = Some(cx.spawn_in(window, async move |editor, cx| {
            if let Some(pause) = pause {
                cx.background_executor().timer(pause).await;
            }
            let (parts, mut got) = futures::channel::mpsc::unbounded();
            let reading = cx.background_spawn(async move {
                colour_parts(lang, &text.to_string(), &stop, &mut |part| {
                    let _ = parts.unbounded_send(part);
                })
            });
            // The first time what is read shows as it comes; later the old colours stay until
            // all of the new ones are there.
            let mut all = Vec::new();
            while let Some(mut part) = got.next().await {
                if pause.is_none() {
                    pieces.borrow_mut().append(&mut part);
                    let _ = editor.update(cx, |_, cx| cx.notify());
                } else {
                    all.append(&mut part);
                }
            }
            if reading.await && pause.is_some() {
                *pieces.borrow_mut() = all;
                let _ = editor.update(cx, |_, cx| cx.notify());
            }
        }));
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        runs(&self.pieces.borrow(), range)
            .into_iter()
            .map(|(r, ink)| {
                let style = HighlightStyle {
                    color: ink.and_then(color),
                    ..Default::default()
                };
                (r, style)
            })
            .collect()
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn an_edit_moves_what_is_after_it() {
        let mut p = vec![
            (0..2, Ink::Keyword),
            (4..8, Ink::Text),
            (10..12, Ink::Number),
        ];
        // Two characters typed inside the second piece.
        shift(&mut p, 5, 5, 7);
        assert_eq!(p, [(0..2, Ink::Keyword), (12..14, Ink::Number)]);
        shift(&mut p, 2, 6, 2);
        assert_eq!(p, [(0..2, Ink::Keyword), (8..10, Ink::Number)]);
    }

    #[test]
    fn runs_cover_the_range_without_gaps() {
        let p = vec![(0..2, Ink::Keyword), (4..8, Ink::Text)];
        assert_eq!(
            runs(&p, &(1..10)),
            [
                (1..2, Some(Ink::Keyword)),
                (2..4, None),
                (4..8, Some(Ink::Text)),
                (8..10, None)
            ]
        );
        assert_eq!(runs(&p, &(8..9)), [(8..9, None)]);
        assert!(runs(&p, &(3..3)).is_empty());
    }
}
