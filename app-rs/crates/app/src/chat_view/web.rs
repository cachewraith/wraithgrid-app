//! A chat as web access (#194, `shell/web.rs`) reads and drives it: its model, effort and mode
//! in the relay's terms, and what a paired browser may do — send (with images), stop, answer
//! the agent's question or (when this computer allows it) a tool approval, switch model, effort
//! or mode.

use gpui_kit::*;
use wraithgrid_chat::{ApprovalDecision, ChatItem, ChatMode};
use wraithgrid_relay::messages::{WireModel, WireSettings};

use super::ChatView;

fn mode_str(m: ChatMode) -> String {
    serde_json::to_value(m)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "default".into())
}

impl ChatView {
    /// The chat's settings for the web (`wireSettings`).
    pub fn web_settings(&self) -> WireSettings {
        let models: Vec<WireModel> = self
            .thread
            .models
            .iter()
            .map(|m| WireModel {
                value: m.value.clone(),
                label: m.label.clone(),
                description: m.description.clone(),
                efforts: m.efforts.clone(),
            })
            .collect();
        let modes: Option<Vec<String>> = self
            .thread
            .controls
            .as_ref()
            .map(|c| c.modes.iter().map(|m| mode_str(*m)).collect());
        let mode = self.thread.mode.or(self.setup.mode).map(mode_str);
        wraithgrid_relay::wire::wire_settings(
            self.setup.model.as_deref(),
            self.setup.effort.as_deref(),
            mode.as_deref(),
            &models,
            modes.as_deref(),
        )
    }

    /// A message from the web, with its images (media type, bytes) attached as if pasted.
    pub fn web_send(
        &mut self,
        text: &str,
        images: Vec<(String, Vec<u8>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (kind, bytes) in images {
            let format = match kind.as_str() {
                "image/png" => ImageFormat::Png,
                "image/jpeg" => ImageFormat::Jpeg,
                "image/gif" => ImageFormat::Gif,
                "image/webp" => ImageFormat::Webp,
                _ => continue,
            };
            self.attach_image(Image::from_bytes(format, bytes), cx);
        }
        self.send_now(text, window, cx);
    }

    /// Stop (`chat.stop`).
    pub fn web_stop(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = &self.session {
            session.interrupt();
        }
        cx.notify();
    }

    /// A tool approval answered from a paired browser (`chat.approve`), once the window checked
    /// that this computer lets the web answer it; false when it isn't pending any more.
    pub fn web_approve(
        &mut self,
        req: &str,
        decision: ApprovalDecision,
        cx: &mut Context<Self>,
    ) -> bool {
        let done = (self.session.as_ref()).is_some_and(|s| s.approve(req, decision, None));
        cx.notify();
        done
    }

    /// The agent's question `ask` (its tool item) answered, or skipped (None).
    pub fn web_answer(
        &mut self,
        ask: &str,
        answers: Option<Vec<(String, String)>>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let gone = || "That question is no longer waiting.".to_string();
        if !self.thread.busy {
            return Err(gone());
        }
        let (req, questions) = self
            .thread
            .items
            .iter()
            .find_map(|i| match i {
                ChatItem::Tool(t) if t.id == ask => t.approval.as_ref().and_then(|a| {
                    a.decided
                        .is_none()
                        .then(|| a.questions.clone().map(|q| (a.req_id.clone(), q)))
                        .flatten()
                }),
                _ => None,
            })
            .ok_or_else(gone)?;
        let session = self.session.as_ref().ok_or_else(gone)?;
        let done = match answers {
            None => session.approve(&req, ApprovalDecision::Deny, None),
            Some(a) => {
                // Every answer must be to one of the questions asked.
                if a.iter()
                    .any(|(q, _)| !questions.iter().any(|x| &x.question == q))
                {
                    return Err("Those aren't the questions asked.".into());
                }
                session.approve(&req, ApprovalDecision::Allow, Some(a.into_iter().collect()))
            }
        };
        cx.notify();
        done.then_some(()).ok_or_else(gone)
    }

    /// `chat.set`: one of model (None: the CLI's default), effort, mode.
    pub fn web_set(
        &mut self,
        model: Option<Option<String>>,
        effort: Option<Option<String>>,
        mode: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let s = self.web_settings();
        if let Some(m) = mode {
            if !s.modes.contains(&m) {
                return Err("That mode isn't offered here.".into());
            }
            let m: ChatMode = serde_json::from_value(serde_json::Value::from(m))
                .map_err(|_| "Unknown mode.".to_string())?;
            self.choose_mode(m, cx);
            return Ok(());
        }
        if let Some(m) = model {
            match m {
                None => self.choose_model("default".into(), cx),
                Some(v) if s.models.iter().any(|x| x.value == v) => self.choose_model(v, cx),
                Some(_) => return Err("That model isn't offered here.".into()),
            }
            return Ok(());
        }
        if let Some(e) = effort {
            if self.thread.busy {
                return Err("Wait for the answer to finish first.".into());
            }
            let model = s.model.as_deref();
            let efforts = s
                .models
                .iter()
                .find(|m| Some(m.value.as_str()) == model)
                .or(s.models.first())
                .map(|m| m.efforts.clone())
                .unwrap_or_default();
            if e.as_ref().is_some_and(|e| !efforts.contains(e)) {
                return Err("That effort isn't offered for this model.".into());
            }
            self.choose_effort(e, cx);
        }
        Ok(())
    }
}
