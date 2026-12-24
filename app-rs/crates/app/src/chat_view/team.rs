//! A chat as a team's board sees it (#282, `shell/coordinator.rs`).

use wraithgrid_chat::said::said;
use wraithgrid_chat::ChatStatus;
use wraithgrid_team::Now;

use super::ChatView;

impl ChatView {
    pub fn team_now(&self) -> Now {
        match self.status() {
            ChatStatus::Approval => {
                Now::NeedsYou(self.cli_waiting().unwrap_or_else(|| "a question".into()))
            }
            // Its own background task reports back with another turn.
            ChatStatus::Running | ChatStatus::Background => Now::Working,
            ChatStatus::Idle => {
                if let Some(why) = self.exit.as_ref().and_then(|e| e.message.clone()) {
                    return Now::Failed(why);
                }
                if let Some(why) = self.cli_problem() {
                    return Now::Failed(why);
                }
                // agy went on without them; Allow and retry, or Dismiss.
                match self.thread.denied.is_empty() {
                    true => Now::Idle,
                    false => {
                        let names = self.thread.denied.iter().map(|d| d.name.as_str());
                        let names: Vec<&str> = names.collect();
                        Now::NeedsYou(format!("permission for {}", names.join(", ")))
                    }
                }
            }
        }
    }

    /// What its agent said last, in its last turn.
    pub fn team_answer(&self) -> String {
        let last = said(self.items(), 20, false);
        last.into_iter()
            .rev()
            .take_while(|m| m.role != "user" && m.role != "handoff")
            .find(|m| m.role == "assistant")
            .map(|m| m.text)
            .unwrap_or_default()
    }
}
