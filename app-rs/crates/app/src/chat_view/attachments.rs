//! Up to 20 images or files a message (#206): pasted, dropped or picked ones are made to fit
//! off the UI thread (`attach::to_image`), past the limit a quiet note says how many were left
//! out; sent images are saved once in the chat's own folder (`views::attachments_dir`), their
//! paths kept with the message so they open full size later and a rewind attaches them again;
//! the chooser opens in the folder last attached from, per workspace.

use crate::tokens::cpx;
use beekumi_i18n::{t, tn};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use beekumi_chat::attach::{copied_images, read_picked_into, to_image};
use beekumi_chat::{ChatImage, ChatImageType, CHAT_ATTACH_MAX};
use futures::future::Shared;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;

use super::ChatView;

#[derive(Default)]
pub(super) struct AttachState {
    /// Attachments the last attach couldn't take: the note under them says so.
    pub left_out: usize,
    /// Being made to fit off the UI thread: they count against the limit already.
    pending: usize,
    /// The last message's send, so the next waits for it (saving its images takes a moment).
    pub chain: Option<Shared<futures::channel::oneshot::Receiver<()>>>,
}

/// "You can attach up to 20 images or files — 3 were left out".
pub fn left_out_note(n: usize) -> String {
    tn!(
        n,
        "You can attach up to {max} images or files \u{2014} {n} was left out",
        "You can attach up to {max} images or files \u{2014} {n} were left out",
        max = CHAT_ATTACH_MAX
    )
}

/// What a paste attaches.
pub(super) enum Copied {
    /// Files copied in a file manager.
    Files(Vec<PathBuf>),
    /// Image data, of any kind.
    Images(Vec<Vec<u8>>),
    /// Text, for the box itself.
    Text,
}

impl Copied {
    pub fn of(item: ClipboardItem) -> Self {
        let mut files = Vec::new();
        let mut images = Vec::new();
        let mut text = Vec::new();
        for entry in item.into_entries() {
            match entry {
                ClipboardEntry::ExternalPaths(p) => files.extend(p.paths().iter().cloned()),
                ClipboardEntry::Image(i) => images.push(i.bytes),
                ClipboardEntry::String(s) => text.push(s.text().clone()),
            }
        }
        if files.is_empty() && images.is_empty() {
            files = copied_images(&text.join("\n"));
        }
        match (files.is_empty(), images.is_empty()) {
            (false, _) => Copied::Files(files),
            (_, false) => Copied::Images(images),
            _ => Copied::Text,
        }
    }
}

pub fn gpui_format(t: ChatImageType) -> ImageFormat {
    match t {
        ChatImageType::Png => ImageFormat::Png,
        ChatImageType::Jpeg => ImageFormat::Jpeg,
        ChatImageType::Gif => ImageFormat::Gif,
        ChatImageType::Webp => ImageFormat::Webp,
    }
}

/// The image as the box shows it.
pub(super) fn shown(img: &ChatImage) -> Option<Arc<Image>> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&img.data)
        .ok()?;
    Some(Arc::new(Image::from_bytes(
        gpui_format(img.media_type),
        bytes,
    )))
}

/// Saved images read back, in order, with their paths; None unless every one is still there.
pub fn load_saved(paths: &[String]) -> Option<Vec<ChatImage>> {
    use base64::Engine as _;
    paths
        .iter()
        .map(|p| {
            let path = Path::new(p);
            let ext = path
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))?;
            let media_type = ChatImageType::from_ext(&ext)?;
            let bytes = std::fs::read(path).ok()?;
            Some(ChatImage {
                media_type,
                data: base64::engine::general_purpose::STANDARD.encode(bytes),
                path: Some(p.clone()),
            })
        })
        .collect()
}

/// The folder the chooser last attached from, by workspace id (`<chats>/attach-dirs.json`).
fn dirs_file(views_dir: &Path) -> PathBuf {
    views_dir.join("attach-dirs.json")
}

pub fn last_dir(views_dir: &Path, workspace: &str) -> Option<PathBuf> {
    let raw = std::fs::read_to_string(dirs_file(views_dir)).ok()?;
    let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&raw).ok()?;
    let dir = PathBuf::from(map.get(workspace)?.as_str()?);
    dir.is_dir().then_some(dir)
}

pub fn remember_dir(views_dir: &Path, workspace: &str, dir: &Path) {
    if workspace.is_empty() {
        return;
    }
    let mut map: serde_json::Map<String, serde_json::Value> =
        std::fs::read_to_string(dirs_file(views_dir))
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
    map.insert(
        workspace.to_string(),
        serde_json::Value::String(dir.to_string_lossy().into_owned()),
    );
    let _ = std::fs::create_dir_all(views_dir);
    let _ = std::fs::write(
        dirs_file(views_dir),
        serde_json::Value::Object(map).to_string(),
    );
}

/// The desktop portal's file chooser opened in `dir` (GPUI's own takes no folder on Linux):
/// Some(picked, None when cancelled), or None when there is no portal to ask.
#[cfg(target_os = "linux")]
async fn portal_pick(dir: Option<PathBuf>) -> Option<Option<Vec<PathBuf>>> {
    use ashpd::desktop::file_chooser::OpenFileRequest;
    let req = OpenFileRequest::default()
        .title(t!("Attach files"))
        .modal(true)
        .multiple(true)
        .directory(false)
        .current_folder::<PathBuf>(dir)
        .ok()?;
    let res = req.send().await.ok()?;
    Some(res.response().ok().map(|files| {
        files
            .uris()
            .iter()
            .filter_map(|u| url::Url::parse(u.as_str()).ok())
            .filter_map(|u| u.to_file_path().ok())
            .collect()
    }))
}

/// Elsewhere GPUI's chooser reopens where the app last picked from.
#[cfg(not(target_os = "linux"))]
async fn portal_pick(_dir: Option<PathBuf>) -> Option<Option<Vec<PathBuf>>> {
    None
}

impl ChatView {
    /// Room left in the message: images, files and ones still being made to fit.
    pub(super) fn attach_room(&self) -> usize {
        CHAT_ATTACH_MAX.saturating_sub(self.images.len() + self.x.files.len() + self.att.pending)
    }

    /// Images are still being made to fit: a send now would leave them out.
    pub(super) fn attaching(&self) -> bool {
        self.att.pending > 0
    }

    /// The paperclip: the system file chooser in the folder last attached from (in this
    /// workspace), then [`Self::attach_paths`].
    pub(super) fn pick_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let views = self.views_dir.clone();
        let ws = self.setup.workspace.clone();
        let dir = last_dir(&views, &ws);
        cx.spawn_in(window, async move |this, cx| {
            let picked = match portal_pick(dir).await {
                Some(picked) => picked,
                None => {
                    let Ok(pick) = this.update(cx, |_, cx| {
                        cx.prompt_for_paths(PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple: true,
                            prompt: None,
                        })
                    }) else {
                        return;
                    };
                    pick.await.ok().and_then(Result::ok).flatten()
                }
            };
            let Some(paths) = picked.filter(|p| !p.is_empty()) else {
                return;
            };
            if let Some(dir) = paths[0].parent() {
                remember_dir(&views, &ws, dir);
            }
            let _ = this.update(cx, |this, cx| this.attach_paths(&paths, cx));
        })
        .detach();
    }

    /// `.chat.filed::after`: while files are dragged over the chat, "Drop to attach" on a veil
    /// 8px in (radius 12, `--bg` at 92%, a 1.5px `--fa` ring, weight 500). It is always there
    /// but clear, and lets the pointer through; only a file drag over it shows it.
    pub(super) fn drop_veil(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        div()
            .id(SharedString::from(format!("drop-veil-{}", self.pane_id)))
            .absolute()
            .top(cpx(8.))
            .left(cpx(8.))
            .right(cpx(8.))
            .bottom(cpx(8.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(crate::tokens::r3())
            .bg(theme.background.opacity(0.92))
            .border(px(1.5))
            .border_color(crate::theme::faint(cx))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.foreground)
            .child(t!("Drop to attach"))
            .opacity(0.)
            .drag_over::<ExternalPaths>(|d, _, _, _| d.opacity(1.))
            .into_any_element()
    }

    /// Picked or dropped files: images go as images (scaled down when large), like a paste;
    /// the rest as paths listed after the message (`withAttachments`). Past the room left, a
    /// note says how many were left out.
    pub(super) fn attach_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let fresh: Vec<PathBuf> = paths
            .iter()
            .filter(|p| {
                !p.as_os_str().is_empty()
                    && !self.x.files.contains(&p.to_string_lossy().into_owned())
            })
            .cloned()
            .collect();
        let room = self.attach_room();
        let take = fresh.len().min(room);
        self.att.left_out = fresh.len() - take;
        if take == 0 {
            return cx.notify();
        }
        self.att.pending += take;
        let tasks: Vec<_> = fresh[..take]
            .iter()
            .map(|p| {
                let p = p.clone();
                cx.background_executor().spawn(async move {
                    let picked = read_picked_into(std::slice::from_ref(&p), 1);
                    let img = picked
                        .images
                        .into_iter()
                        .next()
                        .and_then(|i| shown(&i).map(|s| (i, s)));
                    (img, picked.files)
                })
            })
            .collect();
        cx.spawn(async move |this, cx| {
            let done = futures::future::join_all(tasks).await;
            let _ = this.update(cx, |this, cx| {
                this.att.pending = this.att.pending.saturating_sub(take);
                for (img, files) in done {
                    if let Some(img) = img {
                        this.images.push(img);
                    }
                    for f in files {
                        if !this.x.files.contains(&f) {
                            this.x.files.push(f);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Pasted (or handed-in) images: made to fit off the UI thread, then attached in order.
    pub(super) fn attach_images(&mut self, raw: Vec<Vec<u8>>, cx: &mut Context<Self>) {
        let room = self.attach_room();
        let take = raw.len().min(room);
        self.att.left_out = raw.len() - take;
        if take == 0 {
            return cx.notify();
        }
        self.att.pending += take;
        let tasks: Vec<_> = raw
            .into_iter()
            .take(take)
            .map(|bytes| {
                cx.background_executor()
                    .spawn(async move { to_image(bytes).and_then(|i| shown(&i).map(|s| (i, s))) })
            })
            .collect();
        cx.spawn(async move |this, cx| {
            let done = futures::future::join_all(tasks).await;
            let _ = this.update(cx, |this, cx| {
                this.att.pending = this.att.pending.saturating_sub(take);
                let mut failed = false;
                for img in done {
                    match img {
                        Some(img) => this.images.push(img),
                        None => failed = true,
                    }
                }
                if failed {
                    this.error =
                        Some(t!("That image can't be read, or is too big to send.").into());
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A message's saved images back in the box (a rewind to it): from their files, without
    /// saving them again.
    pub(super) fn reattach_saved(&mut self, item: &str, cx: &mut Context<Self>) {
        let Some(paths) = self.thread.image_paths.get(item).cloned() else {
            return;
        };
        let room = self.attach_room();
        let images: Vec<(ChatImage, Arc<Image>)> = paths
            .iter()
            .filter_map(|p| load_saved(std::slice::from_ref(p))?.pop())
            .filter_map(|i| shown(&i).map(|s| (i, s)))
            .collect();
        self.att.left_out = images.len().saturating_sub(room);
        self.images.extend(images.into_iter().take(room));
        cx.notify();
    }

    /// Opens the viewer on a sent message's images: full size from their saved files when
    /// they are all still there, else the thumbnails shown.
    pub(super) fn open_sent_viewer(
        &mut self,
        id: &str,
        shown_list: Vec<Arc<Image>>,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let full = (!self.x.sent.contains_key(id))
            .then(|| self.thread.image_paths.get(id))
            .flatten()
            .and_then(|p| load_saved(p))
            .and_then(|list| list.iter().map(shown).collect::<Option<Vec<_>>>())
            .filter(|l| l.len() == shown_list.len());
        self.open_viewer(full.unwrap_or(shown_list), i, window, cx)
    }

    /// Under the attachments: how many the last attach left out.
    pub(super) fn left_out_line(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let n = self.att.left_out;
        (n > 0).then(|| {
            div()
                .px_1()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(left_out_note(n))
                .into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;

    #[test]
    fn the_note_counts_what_was_left_out() {
        assert_eq!(
            left_out_note(3),
            "You can attach up to 20 images or files \u{2014} 3 were left out"
        );
        assert!(left_out_note(1).ends_with("1 was left out"));
    }

    #[test]
    fn the_last_folder_is_kept_per_workspace() {
        let dir = std::env::temp_dir().join(format!("wg-attach-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = dir.join("a");
        std::fs::create_dir_all(&a).unwrap();
        assert_eq!(last_dir(&dir, "ws1"), None);
        remember_dir(&dir, "ws1", &a);
        remember_dir(&dir, "ws2", &dir);
        assert_eq!(last_dir(&dir, "ws1"), Some(a.clone()));
        assert_eq!(last_dir(&dir, "ws2"), Some(dir.clone()));
        // A folder that is gone: none.
        std::fs::remove_dir_all(&a).unwrap();
        assert_eq!(last_dir(&dir, "ws1"), None);
        let saved = dir.join("x.png");
        std::fs::write(&saved, b"png").unwrap();
        let s = saved.to_string_lossy().into_owned();
        let back = load_saved(std::slice::from_ref(&s)).unwrap();
        assert_eq!(back[0].path.as_deref(), Some(s.as_str()));
        assert_eq!(back[0].media_type, ChatImageType::Png);
        assert!(load_saved(&[dir.join("gone.png").to_string_lossy().into_owned()]).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
