//! Read aloud (#196, `lib/read-aloud.ts` + `speech-player.ts`): a reply's prose as plain text
//! (code left out, links read by their text, lists and headings as sentences), said by the
//! computer's speech command (`speech.rs`). One read at a time across the window; a note under
//! the reply for a few seconds when there is nothing to read or no voice.

use std::sync::Arc;
use std::time::Duration;
use wraithgrid_i18n::{mark, tr};

use gpui_kit::*;
use markdown::mdast::Node;

use crate::speech::{Os, SpeakError, Speaker, TEXT_MAX};

/// `NO_VOICE` and the other notes, and how long they show.
pub const NO_VOICE: &str = mark!("No speech voice on this computer");
pub const NOTHING: &str = mark!("Nothing to read in this reply");
const NOTE_FOR: Duration = Duration::from_secs(4);

/// The window's reader: what is being read (`<pane>:<item>`) and the note shown, by key.
#[derive(Default)]
pub struct Reader {
    speaker: Arc<Speaker>,
    pub playing: Option<String>,
    pub note: Option<(String, &'static str)>,
    /// Counts reads, so a note or an end only clears what it belongs to.
    gen: u64,
}

impl Global for Reader {}

impl Reader {
    pub fn is_playing(cx: &App, key: &str) -> bool {
        cx.try_global::<Reader>()
            .is_some_and(|r| r.playing.as_deref() == Some(key))
    }

    pub fn note_for(cx: &App, key: &str) -> Option<&'static str> {
        cx.try_global::<Reader>()
            .and_then(|r| r.note.as_ref())
            .filter(|(k, _)| k == key)
            .map(|(_, n)| *n)
    }

    pub fn stop(cx: &mut App) {
        if let Some(r) = cx.try_global::<Reader>() {
            r.speaker.stop();
        }
        if cx.has_global::<Reader>() {
            cx.update_global::<Reader, _>(|r, _| {
                r.playing = None;
                r.gen += 1;
            });
        }
    }

    /// Reads `markdown` for `key` (in `voice` when one is chosen), or stops it when it is the
    /// one being read.
    pub fn toggle(key: String, markdown: &str, rate: u32, voice: Option<String>, cx: &mut App) {
        if !cx.has_global::<Reader>() {
            cx.set_global(Reader::default());
        }
        if Reader::is_playing(cx, &key) {
            return Reader::stop(cx);
        }
        let text = speakable_text(markdown, TEXT_MAX);
        if text.is_empty() {
            return Reader::show_note(key, NOTHING, cx);
        }
        let (speaker, gen) = cx.update_global::<Reader, _>(|r, _| {
            r.gen += 1;
            r.playing = Some(key.clone());
            r.note = None;
            (r.speaker.clone(), r.gen)
        });
        cx.spawn(async move |cx| {
            let said = cx
                .background_spawn(async move {
                    speaker.speak(Os::current(), &text, rate, voice.as_deref())
                })
                .await;
            cx.update(|cx| {
                let mine = cx.global::<Reader>().gen == gen;
                if mine {
                    cx.update_global::<Reader, _>(|r, _| r.playing = None);
                }
                match said {
                    Err(SpeakError::Unavailable) if mine => Reader::show_note(key, NO_VOICE, cx),
                    Err(SpeakError::Failed(_)) if mine => Reader::show_note(key, NO_VOICE, cx),
                    _ => cx.refresh_windows(),
                }
            });
        })
        .detach();
        cx.refresh_windows();
    }

    fn show_note(key: String, note: &'static str, cx: &mut App) {
        let gen = cx.update_global::<Reader, _>(|r, _| {
            r.gen += 1;
            r.note = Some((key, tr(note)));
            r.gen
        });
        cx.refresh_windows();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(NOTE_FOR).await;
            cx.update(|cx| {
                if cx.global::<Reader>().gen == gen {
                    cx.update_global::<Reader, _>(|r, _| r.note = None);
                    cx.refresh_windows();
                }
            });
        })
        .detach();
    }
}

/// Settings → Read aloud voice (`readVoice`; empty: the speech command's own).
pub fn read_voice(prefs: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let v = wraithgrid_core::prefs::text(prefs, "readVoice").trim();
    (!v.is_empty()).then(|| v.to_string())
}

/// Settings → Read aloud speed, percent (`readSpeed`, 50–200, 100 when unset).
pub fn read_rate(prefs: &serde_json::Map<String, serde_json::Value>) -> u32 {
    match wraithgrid_core::prefs::number(prefs, "readSpeed") {
        n if n <= 0 => 100,
        n => n.clamp(50, 200) as u32,
    }
}

/// Inline text: code spans as they are, links by their text, bare addresses left out.
fn inline(nodes: &[Node]) -> String {
    let mut out = String::new();
    for n in nodes {
        match n {
            Node::Text(t) => out.push_str(&t.value),
            Node::InlineCode(c) => out.push_str(&c.value),
            Node::Break(_) => out.push(' '),
            Node::Image(_) | Node::Html(_) => {}
            other => {
                if let Some(c) = other.children() {
                    out.push_str(&inline(c));
                }
            }
        }
    }
    out.split_whitespace()
        .filter(|w| !(w.starts_with("http://") || w.starts_with("https://")))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A line ends as a sentence, so a voice pauses between headings, items and paragraphs.
fn sentence(s: &str) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return t;
    }
    if t.ends_with(['.', '!', '?', ':', ';', '…']) {
        t
    } else {
        format!("{t}.")
    }
}

fn block_text(n: &Node, out: &mut Vec<String>) {
    match n {
        Node::Code(_) | Node::ThematicBreak(_) | Node::Html(_) | Node::Definition(_) => {}
        Node::Heading(h) => out.push(sentence(&inline(&h.children))),
        Node::Paragraph(p) => out.push(sentence(&inline(&p.children))),
        Node::List(l) => {
            for item in &l.children {
                if let Node::ListItem(li) = item {
                    for (i, c) in li.children.iter().enumerate() {
                        match c {
                            // The item's own line, then anything nested under it.
                            Node::Paragraph(p) if i == 0 => {
                                out.push(sentence(&inline(&p.children)))
                            }
                            other => block_text(other, out),
                        }
                    }
                }
            }
        }
        Node::Blockquote(q) => q.children.iter().for_each(|c| block_text(c, out)),
        Node::Table(t) => {
            for row in &t.children {
                if let Node::TableRow(r) = row {
                    let cells: Vec<String> = r
                        .children
                        .iter()
                        .filter_map(|c| c.children().map(|c| inline(c)))
                        .collect();
                    out.push(sentence(&cells.join(", ")));
                }
            }
        }
        other => {
            if let Some(c) = other.children() {
                c.iter().for_each(|c| block_text(c, out));
            }
        }
    }
}

/// What "Read aloud" says for a reply's markdown: '' when it is all code.
pub fn speakable_text(md: &str, max: usize) -> String {
    let Ok(root) = markdown::to_mdast(md, &markdown::ParseOptions::gfm()) else {
        return String::new();
    };
    let mut lines = Vec::new();
    block_text(&root, &mut lines);
    let text = lines
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if text.chars().count() <= max {
        return text;
    }
    // Cut at the last sentence end that fits.
    let cut: String = text.chars().take(max).collect();
    let end = cut.rfind(". ").into_iter().chain(cut.rfind('\n')).max();
    match end {
        Some(e) if e > cut.len() / 2 => cut[..=e].trim().to_string(),
        _ => cut.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{read_rate, speakable_text};

    #[test]
    fn prose_is_read_code_is_not() {
        let md = "# Plan\n\nFirst read [the docs](https://x.y/z) now\n\n```ts\nconst a = 1\n```\n\n- one\n- two!\n\n> quoted\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nSee https://example.com for more";
        assert_eq!(
            speakable_text(md, 20_000),
            "Plan.\nFirst read the docs now.\none.\ntwo!\nquoted.\na, b.\n1, 2.\nSee for more."
        );
        assert_eq!(speakable_text("```\nonly code\n```", 20_000), "");
        assert_eq!(
            speakable_text("`inline` code reads", 20_000),
            "inline code reads."
        );
    }

    #[test]
    fn long_text_is_cut_at_a_sentence() {
        let md = "One two three. Four five six. Seven eight nine.";
        assert_eq!(speakable_text(md, 32), "One two three. Four five six.");
    }

    #[test]
    fn rate_from_settings() {
        let mut p = serde_json::Map::new();
        assert_eq!(read_rate(&p), 100);
        p.insert("readSpeed".into(), 150.into());
        assert_eq!(read_rate(&p), 150);
        p.insert("readSpeed".into(), 900.into());
        assert_eq!(read_rate(&p), 200);
    }
}
