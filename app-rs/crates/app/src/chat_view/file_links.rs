//! Files named in a chat (#277): inline code and links that name one open it in the Files tab at
//! its line, a tool card's path does too, and a file dragged from the tree is mentioned.

use std::borrow::Cow;
use std::path::Path;

use gpui_kit::component::text::TextView;
use gpui_kit::*;
use wraithgrid_chat::thread::ToolItem;
use wraithgrid_chat::types::{ToolKind, ToolPreview};
use wraithgrid_files::link::{self, Target};
use wraithgrid_files::place;

use super::cards::CardHost;
use super::first::{add_to_draft, file_mention};
use super::ChatView;

/// An answer's Markdown with the files it names made links, once all of it is there: while it
/// streams it is only ever added to, so each word stays cheap to draw.
pub(super) fn with_links<'a>(shown: &'a str, whole: &str, streaming: bool) -> Cow<'a, str> {
    if streaming || shown.len() != whole.len() || !shown.contains('`') {
        return Cow::Borrowed(shown);
    }
    Cow::Owned(link::link_files(shown))
}

/// A link to a file opens it here; any other goes to the browser, as before.
pub(super) fn on_links<T: CardHost>(view: TextView, cx: &Context<T>) -> TextView {
    let host = cx.entity().downgrade();
    view.on_link_click(move |url, _, _, cx| match link::target(url) {
        Some(target) => {
            let _ = host.update(cx, |h, cx| h.open_file(target, None, cx));
        }
        None => cx.open_url(url),
    })
}

/// The file a step read or wrote, and what an edit wrote there.
fn file_of(t: &ToolItem, shown: &str) -> Option<(Target, Option<String>)> {
    if !matches!(t.tool_kind, ToolKind::Read | ToolKind::Edit) {
        return None;
    }
    let (path, near) = match &t.preview {
        Some(ToolPreview::Diff { path, after, .. }) => (path.as_str(), Some(after.clone())),
        _ => (shown, None),
    };
    // A path, not a sentence about one or a folder.
    let named = path.trim();
    let is_file = !named.is_empty()
        && !named.contains('\n')
        && !named.ends_with(['/', '\\'])
        && (t.preview.is_some() || link::looks_like_file(named) || named.contains(['/', '\\']));
    is_file
        .then(|| link::target(named))
        .flatten()
        .map(|t| (t, near.filter(|n| !n.trim().is_empty())))
}

/// A step's subtitle: its path opens the file, the rest of the row still folds the card.
pub(super) fn step_path<T: CardHost>(
    t: &ToolItem,
    full: &str,
    label: AnyElement,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some((target, near)) = file_of(t, full) else {
        return label;
    };
    div()
        .id(SharedString::from(format!("tool-open-{}", t.id)))
        .role(Role::Link)
        .aria_label(format!("Open {}", target.path))
        .cursor_pointer()
        .hover(|s| s.underline())
        .truncate()
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.open_file(target.clone(), near.clone(), cx)
        }))
        .child(label)
        .into_any_element()
}

/// Markdown outside a chat (the Files tab), as the chat draws it.
pub(crate) fn file_page(view: TextView, text: &str, cx: &App) -> TextView {
    super::ic::md(view, text, cx)
}

/// How a chat on `folder` names the file: from its folder, else by its whole path.
pub(crate) fn mention_of(folder: &Path, path: &Path) -> String {
    let named = place::rel_of(folder, path).filter(|r| !r.is_empty());
    file_mention(&named.unwrap_or_else(|| path.display().to_string()))
}

impl ChatView {
    /// A file dropped on the chat goes after what is typed, as the `@` menu writes it.
    pub(super) fn mention_path(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.composer.read(cx).value().to_string();
        let text = add_to_draft(&typed, &mention_of(&self.setup.cwd, path));
        self.put_in_box(&text, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{file_of, mention_of, with_links};
    use core::prelude::v1::test;
    use std::path::Path;
    use wraithgrid_chat::thread::ToolItem;
    use wraithgrid_chat::types::{ToolKind, ToolPreview};

    fn step(tool_kind: ToolKind, preview: Option<ToolPreview>) -> ToolItem {
        ToolItem {
            id: "t".into(),
            name: "Edit".into(),
            tool_kind,
            subtitle: String::new(),
            preview,
            output: None,
            is_error: false,
            approval: None,
            result: None,
            at: None,
            end_at: None,
        }
    }

    #[test]
    fn links_come_once_the_answer_is_whole() {
        let md = "See `src/a.rs:3`.";
        assert_eq!(with_links(md, md, true), md);
        assert_eq!(with_links("See `src", md, false), "See `src");
        assert_eq!(with_links(md, md, false), "See [`src/a.rs:3`](src/a.rs:3).");
    }

    #[test]
    fn a_step_names_its_file() {
        let edit = step(
            ToolKind::Edit,
            Some(ToolPreview::Diff {
                path: "/p/a.rs".into(),
                before: "x".into(),
                after: "y\n".into(),
            }),
        );
        let (t, near) = file_of(&edit, "a.rs").unwrap();
        assert_eq!((t.path.as_str(), near.as_deref()), ("/p/a.rs", Some("y\n")));
        let read = step(ToolKind::Read, None);
        assert_eq!(file_of(&read, "/p/b.rs:7").unwrap().0.line, Some(7));
        assert!(file_of(&read, "3 files").is_none());
        assert!(file_of(&step(ToolKind::Shell, None), "/p/b.rs").is_none());
    }

    #[test]
    fn a_mention_is_from_the_chats_folder() {
        let p = Path::new("/p");
        assert_eq!(mention_of(p, Path::new("/p/src/a.rs")), "@src/a.rs ");
        assert_eq!(mention_of(p, Path::new("/q/a.rs")), "@/q/a.rs ");
        assert_eq!(mention_of(p, Path::new("/p/a b.rs")), "\"a b.rs\" ");
    }
}
