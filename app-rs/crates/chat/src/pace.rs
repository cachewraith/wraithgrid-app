//! Smooth streaming (#52, #62, #240; 2.16 `lib/stream-pace.ts`): claude sends an answer in
//! uneven bursts, and drawing each burst as it lands makes the text jump. The view instead
//! reveals what has arrived at a steady pace that grows with what is waiting, a whole word at a
//! time, so it never trails the CLI by more than about [`CATCH_UP_S`]. Only the drawing is
//! paced: the thread (and the saved view) always holds all of the text.

/// Characters a second while little is waiting.
pub const BASE_CPS: f64 = 90.;
/// How far behind the reveal may fall: the rate is the backlog spread over this.
pub const CATCH_UP_S: f64 = 0.5;
/// A frame longer than this (a hidden or busy window) counts as this long.
const MAX_FRAME_MS: f64 = 100.;
/// How often streamed text shows more (`REVEAL_MS`): about as often as claude sends it.
pub const REVEAL_MS: u64 = 50;
/// A longer answer already there when the view first sees it (back to the pane) isn't
/// replayed.
pub const REPLAY_MAX: usize = 200;

/// How many characters to show after a frame of `dt_ms`, given `shown` of `target`.
pub fn pace_step(shown: usize, target: usize, dt_ms: f64) -> usize {
    if shown >= target {
        return target;
    }
    let cps = BASE_CPS.max((target - shown) as f64 / CATCH_UP_S);
    let step = ((cps * dt_ms.clamp(0., MAX_FRAME_MS)) / 1000.)
        .round()
        .max(1.) as usize;
    target.min(shown + step)
}

/// The first `n` characters, cut back to the end of the last whole word (#62), so a word
/// appears all at once and can fade in, never letter by letter. A word longer than what is
/// shown (a long link) waits until it is all there.
pub fn revealed_words(text: &str, n: usize) -> &str {
    // The byte where character `n` starts; None: all of it is shown.
    let Some((mut at, _)) = text.char_indices().nth(n) else {
        return text;
    };
    // Back to the space (or line break) that ends the last whole word.
    while at > 0 && !text[at..].starts_with(char::is_whitespace) {
        at = text[..at].char_indices().next_back().map_or(0, |(i, _)| i);
    }
    &text[..at]
}

/// The reveal of the answer being written: which one, how many of its characters are shown,
/// and how many bytes were drawn last (what is drawn never gets shorter).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreamPace {
    id: Option<String>,
    shown: usize,
    drawn: usize,
}

impl StreamPace {
    /// The answer `id` (of `chars` characters so far) is the one streaming: a new one starts
    /// from nothing, unless it is already long (a view opened on it mid-answer).
    pub fn follow(&mut self, id: &str, chars: usize) {
        if self.id.as_deref() != Some(id) {
            *self = StreamPace {
                id: Some(id.to_string()),
                shown: if chars < REPLAY_MAX { 0 } else { chars },
                drawn: 0,
            };
        }
    }

    /// The answer being paced.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// Nothing streams any more (the turn ended, a tool call came next): all of it shows.
    pub fn clear(&mut self) {
        *self = StreamPace::default();
    }

    /// Everything that arrived shows at once (the reader scrolled, the view was away).
    pub fn catch_up(&mut self) {
        self.shown = usize::MAX;
    }

    /// One step of `dt_ms` toward `target` characters; true when more is shown.
    pub fn tick(&mut self, target: usize, dt_ms: f64) -> bool {
        let next = pace_step(self.shown.min(target), target, dt_ms);
        let more = next > self.shown.min(target);
        if self.shown != usize::MAX {
            self.shown = next;
        }
        more
    }

    /// More has arrived than is shown.
    pub fn behind(&self, target: usize) -> bool {
        self.id.is_some() && self.shown < target
    }

    /// What of `text` to draw for the answer `id`: all of it unless it is the one streaming.
    /// Never shorter than what was drawn before, so a word once shown stays.
    pub fn visible<'a>(&mut self, id: &str, text: &'a str) -> &'a str {
        if self.id.as_deref() != Some(id) {
            return text;
        }
        let mut end = revealed_words(text, self.shown).len();
        if end < self.drawn && self.drawn <= text.len() && text.is_char_boundary(self.drawn) {
            end = self.drawn;
        }
        self.drawn = end;
        &text[..end]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveals_a_little_at_a_time_at_the_base_rate() {
        // 20 chars waiting, one 60 Hz frame: 90 cps × 16.7 ms ≈ 1.5 → 2 chars.
        assert_eq!(pace_step(0, 20, 1000. / 60.), 2);
        assert_eq!(pace_step(20, 20, 16.), 20);
        assert_eq!(pace_step(30, 20, 16.), 20);
        // Always moves, even on a tiny frame.
        assert_eq!(pace_step(0, 5, 0.), 1);
        // One 50 ms tick at the base rate: 4.5 → 5 characters, about a word.
        assert_eq!(pace_step(0, 40, REVEAL_MS as f64), 5);
    }

    #[test]
    fn speeds_up_with_the_backlog_so_it_never_falls_far_behind() {
        // 3000 chars arrive at once: one second of 50 ms ticks shows nearly all of it.
        let mut shown = 0;
        for _ in 0..20 {
            shown = pace_step(shown, 3000, REVEAL_MS as f64);
        }
        assert!(shown > 3000 * 8 / 10, "{shown}");
        assert!(shown <= 3000);
        assert!(pace_step(0, 3000, 16.) > (BASE_CPS * 16. / 1000.).round() as usize);
        const { assert!(CATCH_UP_S <= 1.) };
    }

    #[test]
    fn a_long_frame_counts_as_100ms_never_a_jump_to_the_end() {
        assert_eq!(pace_step(0, 100_000, 5000.), pace_step(0, 100_000, 100.));
        assert_eq!(pace_step(0, 100_000, -5.), 1);
    }

    #[test]
    fn cuts_back_to_the_end_of_the_last_whole_word() {
        assert_eq!(revealed_words("Hello world foo", 8), "Hello");
        assert_eq!(revealed_words("Hello world foo", 11), "Hello world");
        assert_eq!(revealed_words("Hello world foo", 3), "");
        assert_eq!(revealed_words("Hello world", 11), "Hello world");
        assert_eq!(revealed_words("Hello", 99), "Hello");
        assert_eq!(revealed_words("one\ntwo three", 6), "one");
        // Characters, not bytes: never inside an emoji or a letter of another script.
        assert_eq!(revealed_words("hi 😀😀 there", 4), "hi");
        assert_eq!(revealed_words("hi 😀😀 there", 5), "hi 😀😀");
        assert_eq!(revealed_words("привет мир", 8), "привет");
        assert_eq!(revealed_words("", 0), "");
    }

    #[test]
    fn a_new_answer_starts_from_nothing_and_grows_a_word_at_a_time() {
        let mut p = StreamPace::default();
        let text = "The quick brown fox jumps";
        p.follow("a1", text.chars().count());
        assert_eq!(p.visible("a1", text), "");
        assert!(p.behind(25));
        assert!(p.tick(25, 50.));
        let one = p.visible("a1", text).to_string();
        assert!(text.starts_with(&one) && one.len() < text.len());
        // Other answers are never paced.
        assert_eq!(p.visible("other", "all of it"), "all of it");
        // Ticks run it to the end.
        for _ in 0..40 {
            p.tick(25, 50.);
        }
        assert_eq!(p.visible("a1", text), text);
        assert!(!p.behind(25));
        // The same id again keeps its place.
        p.follow("a1", 25);
        assert_eq!(p.visible("a1", text), text);
    }

    #[test]
    fn a_long_answer_seen_mid_way_is_not_replayed() {
        let mut p = StreamPace::default();
        let text = "word ".repeat(60);
        p.follow("a", text.chars().count());
        assert_eq!(p.visible("a", &text), text);
    }

    #[test]
    fn catching_up_shows_all_and_what_is_drawn_never_shrinks() {
        let mut p = StreamPace::default();
        p.follow("a", 0);
        assert_eq!(p.visible("a", "hello wor"), "");
        p.catch_up();
        // All that arrived, even half a word.
        assert_eq!(p.visible("a", "hello wor"), "hello wor");
        // More arrives: the half word stays drawn, never cut back to "hello".
        assert!(!p.behind("hello world and more".chars().count()));
        assert_eq!(
            p.visible("a", "hello world and more"),
            "hello world and more"
        );
        // Not caught up: the drawn part still never gets shorter.
        let mut q = StreamPace::default();
        q.follow("b", 0);
        q.shown = 7;
        assert_eq!(q.visible("b", "hello world"), "hello");
        // All 9 that had come were shown (half a word); then the rest of the word arrives.
        q.shown = 9;
        assert_eq!(q.visible("b", "hello wor"), "hello wor");
        assert_eq!(q.visible("b", "hello world"), "hello wor");
        // Replaced text (shorter than what was drawn): what fits.
        assert_eq!(q.visible("b", "hi"), "hi");
        // Done streaming: all of it.
        q.clear();
        assert_eq!(q.visible("b", "hello world"), "hello world");
    }
}
