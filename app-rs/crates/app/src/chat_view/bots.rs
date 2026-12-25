//! A chat as a messenger's bot drives it (#288, `shell/bots.rs`): sent to as the command line
//! sends (`outside_send`), with pictures and files; the rest is what web access uses.

use std::path::PathBuf;
use std::sync::Arc;
use wraithgrid_i18n::t;

use gpui_kit::*;
use wraithgrid_bots::Refused;
use wraithgrid_chat::attach::read_picked;
use wraithgrid_chat::ChatImage;

use super::ChatView;

/// What goes with a message, read from its files.
pub struct Attached {
    images: Vec<(ChatImage, Arc<Image>)>,
    files: Vec<String>,
}

impl Attached {
    /// Blocks: pictures are made to fit. One that can't be goes as a file.
    pub fn read(paths: &[PathBuf]) -> Attached {
        let picked = read_picked(paths);
        let images = (picked.images.into_iter())
            .filter_map(|i| super::attachments::shown(&i).map(|s| (i, s)))
            .collect();
        Attached {
            images,
            files: picked.files,
        }
    }
}

impl ChatView {
    /// Sends a message and gives its item id. It is never queued here: the bot keeps it on disk
    /// until the chat takes it.
    pub fn bot_send(
        &mut self,
        text: &str,
        with: Attached,
        cx: &mut Context<Self>,
    ) -> Result<String, Refused> {
        match self.outside_send(text, with.images, with.files, false, cx) {
            Ok(Some(id)) => {
                // On disk before the bot forgets it: closed right now, the chat still has it.
                self.save();
                Ok(id)
            }
            Ok(None) if self.thread.busy => Err(Refused::Busy),
            Ok(None) => Err(Refused::No(
                t!("Not sent: another message waits in this chat. Send or cancel that one in Wraithgrid first.")
                    .into(),
            )),
            Err(e) => Err(Refused::No(e)),
        }
    }

    /// What the chat last said went wrong, if that is the last thing in it.
    pub fn last_notice(&self) -> Option<String> {
        match self.items().last()? {
            wraithgrid_chat::ChatItem::Notice { text, .. } => Some(text.clone()),
            _ => None,
        }
    }
}
