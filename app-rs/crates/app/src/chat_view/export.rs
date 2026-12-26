//! Answers, plans and whole chats saved as PDF, Word or Markdown (#204): rendered on device by
//! `wraithgrid-docs` off the UI thread, written where the system save dialog says (Cancel does
//! nothing), then a quiet note with "Show in folder". And documents the agent wrote in a turn
//! (`.pdf`, `.docx`, `.doc`) as file cards with Open and Save as… under the turn.

use crate::tokens::cpx;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;
use wraithgrid_i18n::t;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::{ApprovalDecision, ChatItem, ToolKind, ToolPreview};

use super::ChatView;
use crate::a11y::A11y as _;

/// How long the "Saved" note stays.
const NOTE_FOR: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Docx,
    Markdown,
}

impl Kind {
    pub fn ext(self) -> &'static str {
        match self {
            Kind::Pdf => "pdf",
            Kind::Docx => "docx",
            Kind::Markdown => "md",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Kind::Pdf => "PDF",
            Kind::Docx => t!("Word (.docx)"),
            Kind::Markdown => t!("Markdown (.md)"),
        }
    }
}

#[derive(Default)]
pub(super) struct ExportState {
    /// The export menu open, by its key (an answer's or a plan's).
    menu: Option<String>,
    /// The file just saved, shown with "Show in folder", and which save it was.
    saved: Option<(PathBuf, u64)>,
    seq: u64,
    /// The documents each ended turn's steps wrote, by its footer's id (looked up once).
    docs: HashMap<String, Rc<Vec<PathBuf>>>,
}

/// The CLI's name as a heading says it.
fn cli_name(cli: &str) -> String {
    match cli {
        "agy" => "Antigravity".into(),
        "opencode" => "OpenCode".into(),
        c => {
            let mut s = c.to_string();
            if let Some(f) = s.get_mut(..1) {
                f.make_ascii_uppercase();
            }
            s
        }
    }
}

/// A path as a markdown image destination (angle brackets keep spaces in).
fn md_dest(p: &str) -> String {
    format!("<{}>", p.replace(['<', '>'], ""))
}

/// The whole chat as markdown: the title, then each message under who said it ("You" with
/// its saved images, the CLI with its answers), and proposed plans. Tool steps, thinking and
/// notices are left out.
pub fn chat_markdown(
    title: &str,
    items: &[ChatItem],
    image_paths: &BTreeMap<String, Vec<String>>,
    cli: &str,
) -> String {
    let who = cli_name(cli);
    let mut out = format!(
        "# {}\n",
        if title.trim().is_empty() {
            "Chat"
        } else {
            title.trim()
        }
    );
    let mut last: Option<&str> = None;
    for it in items {
        match it {
            ChatItem::User { id, text, .. } => {
                out.push_str("\n## You\n\n");
                out.push_str(text.trim());
                out.push('\n');
                for p in image_paths.get(id).into_iter().flatten() {
                    out.push_str(&format!("\n![image]({})\n", md_dest(p)));
                }
                last = Some("user");
            }
            ChatItem::Assistant { text, .. } if !text.trim().is_empty() => {
                if last != Some("assistant") {
                    out.push_str(&format!("\n## {who}\n"));
                }
                out.push('\n');
                out.push_str(text.trim());
                out.push('\n');
                last = Some("assistant");
            }
            ChatItem::Tool(t) => {
                if let Some(plan) = super::plan::plan_of(t) {
                    out.push_str("\n### Proposed plan\n\n");
                    out.push_str(plan.trim());
                    out.push('\n');
                    last = Some("plan");
                }
            }
            _ => {}
        }
    }
    out
}

/// A message's first line, cut at a word to about 80 characters.
fn heading_of(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if line.chars().count() <= 80 {
        return line.to_string();
    }
    let mut out = String::new();
    for w in line.split_whitespace() {
        if out.chars().count() + w.chars().count() > 80 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    format!("{out}\u{2026}")
}

const DOC_EXTS: [&str; 3] = [".pdf", ".docx", ".doc"];

fn is_doc(s: &str) -> bool {
    let l = s.to_lowercase();
    DOC_EXTS.iter().any(|e| l.ends_with(e) && l.len() > e.len())
}

/// The document paths a step names: an edit's file, or the words of a command that end in
/// `.pdf`, `.docx` or `.doc` (`-o report.pdf`, `--output=report.pdf`, `> report.docx`).
fn named_docs(t: &wraithgrid_chat::ToolItem) -> Vec<String> {
    let mut texts = vec![t.subtitle.as_str()];
    match &t.preview {
        Some(ToolPreview::Diff { path, .. }) => texts.push(path.as_str()),
        Some(ToolPreview::Code { text }) => texts.push(text.as_str()),
        _ => {}
    }
    let mut out: Vec<String> = Vec::new();
    for text in texts {
        for word in text.split(|c: char| c.is_whitespace() || "\"'`=<>|;,()".contains(c)) {
            let w = word.trim_end_matches(['.', ':']);
            let w = if is_doc(w) { w } else { word };
            if is_doc(w) && !out.iter().any(|o| o == w) {
                out.push(w.to_string());
            }
        }
    }
    out
}

/// The documents the steps among `items[range]` wrote that are on disk now: edits and
/// commands that went through (reads and searches only look). Relative paths are the folder's.
pub fn turn_documents(
    items: &[ChatItem],
    range: std::ops::Range<usize>,
    cwd: &Path,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for it in &items[range] {
        let ChatItem::Tool(t) = it else { continue };
        let went = !t.is_error
            && t.output.is_some()
            && !t
                .approval
                .as_ref()
                .is_some_and(|a| a.decided == Some(ApprovalDecision::Deny));
        if !went
            || !matches!(
                t.tool_kind,
                ToolKind::Edit | ToolKind::Shell | ToolKind::Other
            )
        {
            continue;
        }
        for name in named_docs(t) {
            let p = Path::new(&name);
            let p = if p.is_absolute() {
                p.to_path_buf()
            } else {
                cwd.join(p)
            };
            if p.is_file() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// Renders and writes a document, off the UI thread.
fn write_doc(kind: Kind, title: &str, md: &str, base: PathBuf, path: &Path) -> Result<(), String> {
    let bytes = match kind {
        Kind::Markdown => md.as_bytes().to_vec(),
        Kind::Pdf | Kind::Docx => {
            let format = if kind == Kind::Pdf {
                wraithgrid_docs::Format::Pdf
            } else {
                wraithgrid_docs::Format::Docx
            };
            wraithgrid_docs::render(
                format,
                title,
                md,
                &wraithgrid_docs::local_images(Some(base)),
            )?
        }
    };
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

impl ChatView {
    /// Asks where, then saves `md` as `kind`; named `<prefix>-<chat title>.<ext>`.
    pub(super) fn export_doc(
        &mut self,
        md: String,
        prefix: &'static str,
        kind: Kind,
        cx: &mut Context<Self>,
    ) {
        self.exp.menu = None;
        let title = self.plan_title();
        let name = wraithgrid_docs::file_name(prefix, &title, kind.ext());
        let dir = self.setup.cwd.clone();
        let pick = cx.prompt_for_new_path(&dir, Some(&name));
        let doc_title = if title.is_empty() {
            prefix.to_string()
        } else {
            title
        };
        cx.spawn(async move |this, cx| {
            // Cancelled (or no dialog): nothing to do, nothing to say.
            let Ok(Ok(Some(path))) = pick.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.write_export(md, kind, doc_title, dir, path, cx)
            });
        })
        .detach();
        cx.notify();
    }

    /// Renders and writes the document off the UI thread, then the note (or why it failed).
    fn write_export(
        &mut self,
        md: String,
        kind: Kind,
        doc_title: String,
        dir: PathBuf,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let at = path.clone();
            let res = cx
                .background_executor()
                .spawn(async move { write_doc(kind, &doc_title, &md, dir, &at) })
                .await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(()) => this.show_saved(path, cx),
                Err(e) => {
                    this.error = Some(t!("Could not save the document: {e}", e = e));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn chat_md(&self) -> String {
        chat_markdown(
            &self.chat_heading(),
            &self.thread.items,
            &self.thread.image_paths,
            &self.setup.cli,
        )
    }

    /// The chat document's heading: its first message's first line, up to about 80
    /// characters (the file name keeps the short title).
    fn chat_heading(&self) -> String {
        self.thread
            .items
            .iter()
            .find_map(|i| match i {
                ChatItem::User { text, .. } => {
                    Some(heading_of(&wraithgrid_chat::compose::split_quotes(text).1))
                }
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The whole chat as a document (the pane's menu).
    pub fn export_chat(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let md = self.chat_md();
        self.export_doc(md, "chat", kind, cx);
    }

    /// Debug builds only (the chat script's `save=pdf:/path`): the whole chat written to
    /// `path` as the dialog's choice would be, for headless checks.
    pub(super) fn debug_export(&mut self, arg: &str, cx: &mut Context<Self>) {
        let Some((kind, path)) = arg.split_once(':') else {
            return;
        };
        let kind = match kind {
            "pdf" => Kind::Pdf,
            "docx" => Kind::Docx,
            _ => Kind::Markdown,
        };
        let md = self.chat_md();
        let title = self.plan_title();
        let dir = self.setup.cwd.clone();
        self.write_export(md, kind, title, dir, PathBuf::from(path), cx);
    }

    /// "Saved <name>" with "Show in folder", for a while.
    fn show_saved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.exp.seq += 1;
        let seq = self.exp.seq;
        self.exp.saved = Some((path, seq));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTE_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this.exp.saved.as_ref().is_some_and(|(_, s)| *s == seq) {
                    this.exp.saved = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The note after a save, at the foot of the chat.
    pub(super) fn saved_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (path, seq) = self.exp.saved.clone()?;
        let theme = cx.theme().clone();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Some(
            div()
                .absolute()
                .bottom(cpx(12.))
                .right(cpx(16.))
                .child(crate::motion::rise_in(
                    div()
                        .id(SharedString::from(format!("saved-{}", self.pane_id)))
                        .role(Role::Status)
                        .aria_label(t!("Saved {name}", name = name))
                        .occlude()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .rounded(crate::tokens::r2())
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .text_xs()
                        .child(super::ic::ic("Check", 12., theme.muted_foreground))
                        .child(
                            div()
                                .max_w(cpx(260.))
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(t!("Saved {name}", name = name)),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("saved-show-{}", self.pane_id)))
                                .a11y_button(t!("Show in folder"))
                                .px_1()
                                .rounded(crate::tokens::r1())
                                .cursor_pointer()
                                .child(crate::motion::glow(None, theme.secondary, rems(0.25)))
                                .child(t!("Show in folder"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.reveal_path(&path);
                                    this.exp.saved = None;
                                    cx.notify();
                                })),
                        ),
                    SharedString::from(format!("saved-note-{seq}")),
                    200,
                    6.,
                ))
                .into_any_element(),
        )
    }

    /// The export menu under a button: PDF, Word, and Markdown when `md` is offered.
    fn export_menu(
        &self,
        key: &str,
        md: &str,
        prefix: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let rows = [Kind::Pdf, Kind::Docx, Kind::Markdown].map(|kind| {
            let md = md.to_string();
            div()
                .id(SharedString::from(format!("exp-{key}-{}", kind.ext())))
                .a11y_button(t!("Save as {label}", label = kind.label()))
                .px_2()
                .py_1()
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .child(crate::motion::glow(
                    None,
                    theme.secondary,
                    crate::tokens::r2(),
                ))
                .child(kind.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if kind == Kind::Markdown && prefix == "plan" {
                        this.exp.menu = None;
                        this.save_plan(md.clone(), cx);
                    } else {
                        this.export_doc(md.clone(), prefix, kind, cx);
                    }
                }))
        });
        let frame = super::pickers::pop_frame(SharedString::from(format!("expm-{key}")), 160., cx)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.exp.menu = None;
                cx.notify();
            }))
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .pb(cpx(2.))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(t!("Save as")),
            )
            .children(rows);
        div()
            .absolute()
            .top_full()
            .right_0()
            .child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .offset(point(px(0.), cpx(4.)))
                        .snap_to_window_with_margin(cpx(8.))
                        .child(crate::motion::rise_in(frame, "pop", 200, -6.)),
                )
                .with_priority(2),
            )
            .into_any_element()
    }

    fn toggle_export(&mut self, key: &str, cx: &mut Context<Self>) {
        self.exp.menu = if self.exp.menu.as_deref() == Some(key) {
            None
        } else {
            Some(key.to_string())
        };
        cx.notify();
    }

    /// Under an answer: its export (PDF, Word, Markdown).
    pub(super) fn export_button(&self, id: &str, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let key = format!("ans-{id}");
        let open = self.exp.menu.as_deref() == Some(key.as_str());
        let k = key.clone();
        div()
            .relative()
            .child(
                div()
                    .id(SharedString::from(format!("export-{id}")))
                    .a11y_button(t!("Save answer as a document"))
                    .aria_expanded(open)
                    .size(cpx(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(crate::tokens::r2())
                    .cursor_pointer()
                    .child(crate::motion::glow(
                        None,
                        theme.secondary,
                        crate::tokens::r2(),
                    ))
                    .when(open, |d| d.bg(theme.secondary))
                    .tooltip(|window, cx| {
                        crate::tooltip::tip(t!("Save as PDF, Word or Markdown")).build(window, cx)
                    })
                    .child(super::ic::ic("Export", 14., crate::theme::faint(cx)))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_export(&k, cx))),
            )
            .when(open, |d| {
                d.child(self.export_menu(&key, text, "answer", cx))
            })
            .into_any_element()
    }

    /// The plan card's Save: Markdown as before, or PDF or Word.
    pub(super) fn plan_save_button(
        &self,
        tool_id: &str,
        plan: &str,
        base: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("plan-{tool_id}");
        let open = self.exp.menu.as_deref() == Some(key.as_str());
        let k = key.clone();
        div()
            .relative()
            .child(
                base.aria_expanded(open)
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_export(&k, cx))),
            )
            .when(open, |d| d.child(self.export_menu(&key, plan, "plan", cx)))
            .into_any_element()
    }

    fn turn_docs_list(&mut self, ix: usize) -> Rc<Vec<PathBuf>> {
        let Some(id) = self.thread.items.get(ix).map(|i| i.id().to_string()) else {
            return Rc::default();
        };
        if let Some(d) = self.exp.docs.get(&id) {
            return d.clone();
        }
        let range = super::files::turn_range(&self.thread.items, ix);
        let docs = Rc::new(turn_documents(&self.thread.items, range, &self.setup.cwd));
        self.exp.docs.insert(id, docs.clone());
        docs
    }

    /// The documents the turn whose footer is item `ix` wrote, as file cards.
    pub(super) fn turn_docs(&mut self, ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let docs = self.turn_docs_list(ix);
        if docs.is_empty() {
            return None;
        }
        let theme = cx.theme().clone();
        let small = |id: String, label: &'static str| {
            div()
                .id(SharedString::from(id))
                .a11y_button(label)
                .h(cpx(22.))
                .px(cpx(6.))
                .flex()
                .items_center()
                .rounded(crate::tokens::r2())
                .text_size(cpx(12.))
                .text_color(theme.muted_foreground)
                .cursor_pointer()
                .child(crate::motion::glow(
                    None,
                    theme.secondary,
                    crate::tokens::r2(),
                ))
                .hover(|d| d.text_color(theme.foreground))
                .child(label)
        };
        let cards = docs.iter().enumerate().map(|(i, path)| {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let dir = path
                .parent()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (open, save) = (path.clone(), path.clone());
            div()
                .id(SharedString::from(format!("doc-{ix}-{i}")))
                .role(Role::Group)
                .aria_label(t!("Document {name}", name = name))
                .flex()
                .items_center()
                .gap_2()
                .pl(cpx(10.))
                .pr(cpx(4.))
                .py(cpx(4.))
                .rounded(crate::tokens::r2())
                .border_1()
                .border_color(theme.border)
                .child(super::ic::ic("File", 14., theme.muted_foreground))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(rems(0.8125)).truncate().child(name.clone()))
                        .child(
                            div()
                                .text_xs()
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(dir),
                        ),
                )
                .child(
                    small(format!("doc-open-{ix}-{i}"), t!("Open"))
                        .on_click(move |_, _, cx| cx.open_with_system(&open)),
                )
                .child(
                    small(format!("doc-save-{ix}-{i}"), t!("Save as\u{2026}")).on_click(
                        cx.listener(move |this, _, _, cx| this.save_copy(save.clone(), cx)),
                    ),
                )
        });
        Some(
            div()
                .mt_1()
                .mb_2()
                .flex()
                .flex_col()
                .gap_1()
                .children(cards)
                .into_any_element(),
        )
    }

    /// Save as…: a copy of a document the agent wrote, where the save dialog says.
    fn save_copy(&mut self, from: PathBuf, cx: &mut Context<Self>) {
        let name = from
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir = from
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.setup.cwd.clone());
        let pick = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(to))) = pick.await else {
                return;
            };
            let res = if to == from {
                Ok(0)
            } else {
                std::fs::copy(&from, &to)
            };
            let _ = this.update(cx, |this, cx| match res {
                Ok(_) => this.show_saved(to, cx),
                Err(e) => {
                    this.error = Some(t!("Could not save the document: {e}", e = e));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;
    use wraithgrid_chat::ToolItem;

    fn tool(id: &str, kind: ToolKind, subtitle: &str, preview: Option<ToolPreview>) -> ChatItem {
        ChatItem::Tool(ToolItem {
            id: id.into(),
            name: "Bash".into(),
            tool_kind: kind,
            subtitle: subtitle.into(),
            preview,
            output: Some("ok".into()),
            is_error: false,
            approval: None,
            result: None,
            at: None,
            end_at: None,
        })
    }

    #[test]
    fn a_whole_chat_reads_as_who_said_what() {
        let items = vec![
            ChatItem::User {
                id: "u-1".into(),
                text: "Make a report".into(),
                images: 1,
                thumbs: None,
                at: None,
            },
            ChatItem::Assistant {
                id: "a-1".into(),
                text: "# Report\n\n| a | b |\n|---|---|\n| 1 | 2 |".into(),
                at: None,
            },
            ChatItem::Assistant {
                id: "a-2".into(),
                text: "More.".into(),
                at: None,
            },
        ];
        let mut paths = BTreeMap::new();
        paths.insert("u-1".to_string(), vec!["/tmp/my shot.png".to_string()]);
        let md = chat_markdown("Make a report", &items, &paths, "claude");
        assert!(md.starts_with("# Make a report\n"));
        assert!(md.contains("## You\n\nMake a report\n\n![image](</tmp/my shot.png>)"));
        assert_eq!(md.matches("## Claude").count(), 1);
        assert!(md.contains("| 1 | 2 |") && md.ends_with("More.\n"));
        assert_eq!(heading_of("\n Fix the N+1\nmore"), "Fix the N+1");
        let long = heading_of(&"word ".repeat(40));
        assert!(long.ends_with('\u{2026}') && long.chars().count() <= 81);
        // The image line reads back as an image.
        let blocks = wraithgrid_docs::model::parse(&md);
        assert!(blocks.iter().any(|b| matches!(
            b,
            wraithgrid_docs::model::Block::Image { src, .. } if src == "/tmp/my shot.png"
        )));
    }

    #[test]
    fn documents_the_agent_wrote_are_found_on_disk() {
        let dir = std::env::temp_dir().join(format!("wg-turn-docs-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("out")).unwrap();
        std::fs::write(dir.join("out/report.pdf"), b"%PDF").unwrap();
        std::fs::write(dir.join("notes.docx"), b"PK").unwrap();
        std::fs::write(dir.join("read.pdf"), b"%PDF").unwrap();
        let items = vec![
            tool(
                "t1",
                ToolKind::Shell,
                "pandoc report.md -o out/report.pdf",
                Some(ToolPreview::Code {
                    text: "pandoc report.md -o out/report.pdf".into(),
                }),
            ),
            tool(
                "t2",
                ToolKind::Edit,
                &dir.join("notes.docx").to_string_lossy(),
                None,
            ),
            // Only read: no card.
            tool("t3", ToolKind::Read, "read.pdf", None),
            // Never written: no card.
            tool("t4", ToolKind::Shell, "make missing.pdf", None),
        ];
        let found = turn_documents(&items, 0..items.len(), &dir);
        assert_eq!(
            found,
            vec![dir.join("out/report.pdf"), dir.join("notes.docx")]
        );
        assert_eq!(
            named_docs(
                match &tool(
                    "x",
                    ToolKind::Shell,
                    "soffice --outdir=. \"a b.doc\" > log.txt; cp x.PDF y.pdf.",
                    None
                ) {
                    ChatItem::Tool(t) => t,
                    _ => unreachable!(),
                }
            ),
            vec!["b.doc", "x.PDF", "y.pdf"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
