//! Agent tools (#281) at the window: a call the host relayed from a pane's process is checked
//! (its key, its project, the project's switch) and done in that project's preview. Another kind
//! of tool (#289) is one more arm in [`Shell::agent_tool`]; another named request, one more in
//! [`Shell::listen_for_asks`].

use futures::StreamExt as _;
use gpui_kit::*;
use wraithgrid_core::agent_tools::team::TEAM_ASK;
use wraithgrid_core::agent_tools::{
    access, computer, key, preview, ToolCall, ToolReply, ASK_NAME, META_SET,
};
use wraithgrid_core::config::Pane;
use wraithgrid_core::types::PaneView;

use super::Shell;
use crate::preview_view::PreviewView;

/// Why computer use (#289) is not on for a pane.
fn computer_off(view: PaneView) -> String {
    if let Err(e) = wraithgrid_computer::support::here() {
        return e.into();
    }
    if view != PaneView::Chat {
        return "Computer use works only in a Wraithgrid chat, where the user sees each action."
            .into();
    }
    "The user has not turned computer use on, or this project runs on another computer. They can \
     turn it on in Settings, Agent CLIs, Computer use."
        .into()
}

/// The window a tool call is for: the one with the page it drives, else with the chat it comes
/// from.
fn window_for(lead: &super::Lead, body: &serde_json::Value, cx: &mut AsyncApp) -> super::Lead {
    let (Some(shell), Some(call)) = (lead.upgrade(), ToolCall::parse(body)) else {
        return lead.clone();
    };
    let page = cx.update(|cx| {
        let caller = access::caller(shell.read(cx).config(), &call.pane)?;
        let page = access::preview_pane(&caller).filter(|_| call.set == "preview");
        Some(page.unwrap_or(caller.pane).id.clone())
    });
    page.map_or(lead.clone(), |p| lead.clone().holding(&p))
}

impl Shell {
    /// Answers the named requests other processes make of the window, each on its own.
    pub(super) fn listen_for_asks(&mut self, cx: &mut Context<Self>) {
        let mut rx = self.router.asks();
        let host = self.host.clone();
        let this = self.lead();
        cx.spawn(async move |_, cx| {
            while let Some(ask) = rx.next().await {
                let host = host.clone();
                if ask.name == TEAM_ASK {
                    let reply = super::coordinator::answer(&this, &ask.body, cx).await;
                    host.ask_reply(ask.id, reply);
                    continue;
                }
                if ask.name != ASK_NAME {
                    let error = "This Wraithgrid does not know that request.";
                    host.ask_reply(ask.id, ToolReply::fail(error).to_value());
                    continue;
                }
                let task = window_for(&this, &ask.body, cx)
                    .update_in(cx, |this, window, cx| {
                        this.agent_tool(&ask.body, window, cx)
                    })
                    .unwrap_or_else(|_| Err("The Wraithgrid window is closed.".into()));
                match task {
                    Ok(task) => cx
                        .spawn(async move |_| host.ask_reply(ask.id, task.await.to_value()))
                        .detach(),
                    Err(e) => host.ask_reply(ask.id, ToolReply::fail(e).to_value()),
                }
            }
        })
        .detach();
    }

    fn agent_tool(
        &mut self,
        body: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Task<ToolReply>, String> {
        let call = ToolCall::parse(body).ok_or("Not a tool call.")?;
        if !crate::agent_tools::secret().is_some_and(|s| key::fits(s, &call.pane, &call.key)) {
            return Err("Refused: this call does not come from a Wraithgrid pane.".into());
        }
        let caller = access::caller(self.config(), &call.pane)
            .ok_or("Refused: this pane is closed in Wraithgrid.")?;
        let mut on = access::sets_on(caller.project);
        if crate::agent_tools::computer_on(self.config(), caller.project, caller.pane) {
            on.push(computer::SET.id);
        }
        if call.set == META_SET {
            return Ok(Task::ready(ToolReply::ok(on.join("\n"))));
        }
        if call.set == computer::SET.id && !on.contains(&computer::SET.id) {
            return Err(computer_off(caller.pane.view));
        }
        if !on.contains(&call.set.as_str()) {
            return Err(format!(
                "The user has not let this project's agents use the {}. They can turn it on: open \
                 the project's Preview, then Agent.",
                call.set.chars().take(40).collect::<String>()
            ));
        }
        match call.set.as_str() {
            "preview" => {
                let action = preview::parse(&call.tool, &call.args)?;
                let pane = access::preview_pane(&caller).cloned();
                let pane = match (pane, &action) {
                    (Some(p), _) => p,
                    (None, preview::Action::Open(_)) => {
                        let (ws, cwd) = (
                            caller.project.id.clone(),
                            caller
                                .project
                                .project_folder()
                                .unwrap_or_else(|| caller.pane.cwd.clone()),
                        );
                        self.add_preview_quietly(ws, cwd, cx)
                            .ok_or("The preview could not be opened.")?
                    }
                    _ => return Err("No page is open in the preview yet. Open one first.".into()),
                };
                let new = !self.previews.contains_key(&pane.id);
                let view: Entity<PreviewView> = self.preview(&pane, window, cx);
                if new {
                    // Until the window's next draw says otherwise: its project may not be shown.
                    view.update(cx, |v, cx| v.set_visible(false, cx));
                    cx.notify();
                }
                Ok(view.update(cx, |v, cx| v.agent_call(action, window, cx)))
            }
            "computer" => {
                let action = computer::parse(&call.tool, &call.args)?;
                let pane = caller.pane.clone();
                self.computer_call(&pane, action, cx)
            }
            _ => Err("This Wraithgrid does not have that tool.".into()),
        }
    }

    /// The project's preview pane, made without taking the user from what they do.
    fn add_preview_quietly(
        &mut self,
        ws: String,
        cwd: String,
        cx: &mut Context<Self>,
    ) -> Option<Pane> {
        let (focused, zoomed, slot) = (
            self.focused.clone(),
            self.zoomed.clone(),
            self.pending_slot.take(),
        );
        let id = self.add_preview(ws, cwd, cx);
        (self.focused, self.zoomed, self.pending_slot) = (focused, zoomed, slot);
        let c = self.config();
        let mut panes = c.workspaces.iter().flat_map(|w| &w.panes);
        panes.find(|p| p.id == id).cloned()
    }

    /// The preview's Agent switch, for its whole project.
    pub(super) fn set_preview_agent(&mut self, pane_id: &str, on: bool, cx: &mut Context<Self>) {
        let mut ids = vec![];
        self.update(cx, |c| {
            let ws = c.workspaces.iter_mut();
            if let Some(w) = ws
                .into_iter()
                .find(|w| w.panes.iter().any(|p| p.id == pane_id))
            {
                w.preview.agent = on;
                ids = w.panes.iter().map(|p| p.id.clone()).collect();
            }
        });
        for v in ids.iter().filter_map(|id| self.previews.get(id)) {
            v.clone().update(cx, |v, cx| v.set_agent(on, cx));
        }
    }
}
