//! What a drafted commit message needs from the window (#275): the account that writes it, as a
//! process to start, and its use of the plan counted. The chat itself is not touched.

use gpui_kit::*;
use wraithgrid_chat::{one_off, ChatLaunch, TurnUsage};
use wraithgrid_core::draft::draft_writer;
use wraithgrid_core::pane_env::{build_pane_env, Os, PaneEnvInput};
use wraithgrid_core::paths::{current_user_data_dir, home_dir, resolve_user_path};
use wraithgrid_i18n::t;
use wraithgrid_usage::store::PaneOwner;

use super::Shell;

/// One draft's writer, ready to start off the UI thread.
pub(crate) struct DraftJob {
    pub cli: String,
    /// The account's name, to show.
    pub who: String,
    pub account: String,
    pub launch: ChatLaunch,
    pub model: Option<String>,
    pub style: String,
}

impl Shell {
    /// The writer for the chat the Changes panel follows, or why there is none.
    pub(crate) fn draft_job(&self, pane: &str) -> Result<DraftJob, String> {
        let config = self.config();
        let w = draft_writer(config, pane, |c| one_off::supports(c.as_str()))?;
        let home = home_dir();
        let mut env = build_pane_env(PaneEnvInput {
            base: &crate::runtime::spawn_env_now(),
            shell: false,
            cli: w.account.cli,
            config_dir: Some(&w.account.config_dir),
            home: &home,
            mod_dirs: &[],
            os: Os::current(),
        });
        crate::runtime::keep_cli_paths(config);
        let program = crate::runtime::chat_program(w.account.cli, &mut env)?;
        // A folder of the app's own: nothing of the project's (its settings, hooks, MCP
        // servers) is read, and the CLI doesn't list the draft under the project.
        let mut launch = ChatLaunch::new(program, current_user_data_dir().join("drafts"));
        launch.env = env;
        launch.config_dir = Some(resolve_user_path(&w.account.config_dir, &home));
        Ok(DraftJob {
            cli: w.account.cli.as_str().into(),
            who: w.account.name.clone(),
            account: w.account.id.clone(),
            launch,
            model: w.model,
            style: w.style,
        })
    }

    /// Counts a draft for the account that wrote it, apart from any chat.
    pub(crate) fn record_draft(&mut self, account: String, u: &TurnUsage, cx: &mut Context<Self>) {
        let owner = PaneOwner {
            account_id: Some(account),
            workspace_id: None,
            title: t!("Commit and pull request drafts").into(),
        };
        let usage = wraithgrid_usage::model::TurnUsage {
            model: u.model.clone(),
            cost_usd: u.cost_usd,
            input: u.input,
            output: u.output,
            cache_read: u.cache_read,
            cache_write: u.cache_write,
        };
        self.usage.lock().unwrap().add_turn("drafts", owner, &usage);
        self.usage_changed(cx);
    }
}
