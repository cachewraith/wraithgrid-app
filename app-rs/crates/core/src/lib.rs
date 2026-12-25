//! Wraithgrid's core: everything the app does that isn't drawing (#166, ADR 0005). Ported
//! from the Electron main process and `src/shared`, so both apps read the same files and
//! talk to the same background pane host.

pub mod accounts;
pub mod add_account;
pub mod agent_cli;
pub mod agent_tools;
pub mod args;
pub mod chat_list;
pub mod chats;
pub mod cli;
pub mod cli_install;
pub mod config;
pub mod deep_link;
pub mod draft;
pub mod event_job;
pub mod focus_cycle;
pub mod folders;
pub mod git_url;
pub mod host;
pub mod ids;
pub mod layout;
pub mod live;
pub mod login;
pub mod memory;
pub mod pane_env;
pub mod paths;
pub mod photo;
pub mod platform;
pub mod prefs;
pub mod preview;
pub mod procfs;
pub mod release_notes;
pub mod saved;
pub mod shortcuts;
pub mod spawn;
pub mod store;
pub mod task_link;
pub mod types;
pub mod ui_fonts;
pub mod update;
pub mod update_mac;
pub mod window_buttons;
pub mod windows;
