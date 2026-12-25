//! The settings screen's pages (`settings/pages.tsx`, #174): groups of pages in the left nav,
//! each page sections of rows. A row is an option of `prefs` (a switch, a pick or a stepper,
//! drawn the same way for every option) or one written by hand (`Hand`). Search looks at every
//! row's title, its extra words and its page's name.

// i18n: tables

use super::icons::PageIcon;
use wraithgrid_i18n::{lang, mark, tr, Lang};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PageId {
    Profile,
    General,
    Appearance,
    Notifications,
    Keyboard,
    Accounts,
    Chat,
    Limits,
    Mcp,
    Mods,
    Plugins,
    Clis,
    Terminal,
    Git,
    Web,
    Integrations,
    Bots,
    Machines,
    Data,
    About,
}

impl PageId {
    /// The id the Tauri app saves and links with (`SettingsPageId`).
    pub fn as_str(self) -> &'static str {
        match self {
            PageId::Profile => "profile",
            PageId::General => "general",
            PageId::Appearance => "appearance",
            PageId::Notifications => "notifications",
            PageId::Keyboard => "keyboard",
            PageId::Accounts => "accounts",
            PageId::Chat => "chat",
            PageId::Limits => "limits",
            PageId::Mcp => "mcp",
            PageId::Mods => "mods",
            PageId::Plugins => "plugins",
            PageId::Clis => "clis",
            PageId::Terminal => "terminal",
            PageId::Git => "git",
            PageId::Web => "web",
            PageId::Integrations => "integrations",
            PageId::Bots => "bots",
            PageId::Machines => "machines",
            PageId::Data => "data",
            PageId::About => "about",
        }
    }

    pub fn parse(s: &str) -> Option<PageId> {
        PAGES.iter().map(|p| p.id).find(|id| id.as_str() == s)
    }
}

/// Rows written by hand: anything more than one `prefs` option.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Hand {
    Integrations,
    Bots,
    Web,
    Profile,
    Close,
    Folder,
    Pinned,
    Zoom,
    Notify,
    Sound,
    Volume,
    Contrast,
    Quiet,
    Model,
    Effort,
    Mode,
    AutoSwitch,
    SwitchAt,
    UsageLink,
    Gpu,
    BranchPrefix,
    WorktreeFolder,
    DraftAccount,
    DraftModel,
    DraftStyle,
    Feedback,
    Updates,
    WhatsNew,
    Theme,
    Accent,
    Palette,
    Font,
    ClaudeBinary,
    CliPaths,
    CliArgs,
    Shared,
    Shell,
    Machines,
    Cli,
    Computer,
    Keymap,
    Location,
    Export,
    Import,
    Reset,
    SystemDetails,
    Snooze,
    ReadVoice,
    Language,
}

/// How a stepper shows its number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Show {
    Seconds,
    /// 115 → "1.15".
    Hundredths,
}

impl Show {
    pub fn text(self, n: i64) -> String {
        match self {
            Show::Seconds => format!("{n} s"),
            Show::Hundredths => format!("{:.2}", n as f64 / 100.0),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Row {
    /// A yes/no option of `prefs`.
    Switch(&'static str),
    /// One of an option's values; the labels in the order of its values (`PREFS`), the value
    /// itself where a label is missing.
    Pick(&'static str, &'static [&'static str]),
    /// A number stepped `by` at a time.
    Step(&'static str, i64, Show),
    Hand(Hand),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Item {
    pub title: &'static str,
    pub desc: Option<&'static str>,
    /// More words search finds it by.
    pub words: &'static str,
    pub row: Row,
    /// Does nothing while notifications are off: drawn dimmed.
    pub needs_notify: bool,
}

impl Item {
    const fn new(title: &'static str, desc: Option<&'static str>, row: Row) -> Item {
        Item {
            title,
            desc,
            words: "",
            row,
            needs_notify: false,
        }
    }

    const fn notify(mut self) -> Item {
        self.needs_notify = true;
        self
    }

    /// Everything search reads for this row (`found`).
    pub fn search_text(&self, page: &Page) -> String {
        let mut text = format!("{} {} {}", self.title, self.words, page.label);
        match self.row {
            Row::Switch(_) | Row::Step(..) => {
                text.push(' ');
                text.push_str(self.desc.unwrap_or(""));
            }
            Row::Pick(_, labels) => {
                text.push(' ');
                text.push_str(self.desc.unwrap_or(""));
                for l in labels {
                    text.push(' ');
                    text.push_str(l);
                }
            }
            Row::Hand(_) => {}
        }
        // The English words still find it, and so do the ones shown.
        if lang() != Lang::En {
            let labels = match self.row {
                Row::Pick(_, labels) => labels,
                _ => &[],
            };
            let shown = [self.title, page.label, self.desc.unwrap_or("")];
            for word in shown.into_iter().chain(labels.iter().copied()) {
                text.push(' ');
                // Khmer's line breaks are no letters anyone types.
                text.push_str(&tr(word).replace('\u{200b}', ""));
            }
        }
        text.to_lowercase()
    }
}

const fn sw(key: &'static str, title: &'static str, desc: Option<&'static str>) -> Item {
    Item::new(title, desc, Row::Switch(key))
}

const fn pick(
    key: &'static str,
    title: &'static str,
    labels: &'static [&'static str],
    desc: Option<&'static str>,
) -> Item {
    Item::new(title, desc, Row::Pick(key, labels))
}

const fn step(
    key: &'static str,
    title: &'static str,
    by: i64,
    show: Show,
    desc: Option<&'static str>,
) -> Item {
    Item::new(title, desc, Row::Step(key, by, show))
}

const fn hand(title: &'static str, h: Hand, words: &'static str) -> Item {
    Item {
        title,
        desc: None,
        words,
        row: Row::Hand(h),
        needs_notify: false,
    }
}

pub(crate) struct Section {
    pub title: Option<&'static str>,
    pub items: &'static [Item],
}

pub(crate) struct Page {
    pub id: PageId,
    pub group: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
    pub icon: PageIcon,
    /// Only with a Wraithgrid account signed in.
    pub cloud: bool,
    /// A screen of its own (Accounts, MCP servers, Mods), drawn in the panel beside the nav.
    pub view: bool,
    pub sections: &'static [Section],
}

const MAC: bool = cfg!(target_os = "macos");
const QUIT_TITLE: &str = if MAC {
    "Quit with ⌘Q"
} else {
    "Quit with Ctrl+Q"
};
const QUIT_DESC: &str = if MAC {
    "Asks about running agents as closing the window does."
} else {
    "Asks about running agents as closing the window does. A terminal keeps Ctrl+Q."
};
const SEND_WITH: &[&str] = if MAC {
    &["Enter", "⌘Enter", "Enter, ⌘Enter past one line"]
} else {
    &["Enter", "Ctrl+Enter", "Enter, Ctrl+Enter past one line"]
};

const fn sec(title: Option<&'static str>, items: &'static [Item]) -> Section {
    Section { title, items }
}

#[rustfmt::skip]
pub(crate) const PAGES: &[Page] = &[
    Page {
        id: PageId::Profile, group: "", label: "Profile", icon: PageIcon::User, cloud: true, view: false,
        desc: "Your Wraithgrid sign-in on this computer.",
        sections: &[sec(None, &[
            hand("Profile", Hand::Profile, "photo name password plan sign out email devices computers"),
        ])],
    },
    Page {
        id: PageId::General, group: "App", label: "General", icon: PageIcon::Settings, cloud: false, view: false,
        desc: "Starting, quitting, the sidebar and folders.",
        sections: &[
            sec(None, &[
                hand(super::language::TITLE, Hand::Language, "language locale translation english khmer portuguese indonesian vietnamese spanish french german japanese korean chinese ខ្មែរ português bahasa tiếng việt español français deutsch 日本語 한국어 中文"),
            ]),
            sec(Some("Starting"), &[
                sw("openAtLogin", "Open at login", Some("Starts Wraithgrid when you sign in.")),
                sw("startInTray", "Start in the tray", Some("The tray icon opens the window. Where there is no tray, the window opens.")),
            ]),
            sec(Some("While agents run"), &[
                hand("When the window closes", Hand::Close, "quit keep agents running tray"),
                sw("confirmCloseRunning", "Confirm before closing a running chat", None),
                sw("keepAwake", "Keep the computer awake while agents work", Some("The screen may still turn off.")),
                sw("inAppToasts", "Notes in the window", Some("A small note in the corner when another chat finishes, needs approval or nears its limit.")),
            ]),
            sec(Some("Quitting and deleting"), &[
                pick("quitKey", QUIT_TITLE, &["At once", "Hold it a moment", "Press it twice"], Some(QUIT_DESC)),
                sw("confirmDeleteChat", "Confirm before deleting a chat", Some("A deleted chat cannot be reopened.")),
            ]),
            sec(Some("Sidebar"), &[
                pick("projectOrder", "Project order", &["Manual", "Recent activity", "Created"], Some("Projects can be dragged in Manual only.")),
                pick("chatOrder", "Chat order", &["Recent activity", "Created"], Some("The chats under each project.")),
                sw("workingSection", "Working section", Some("Every chat that works or waits for approval, at the top.")),
                pick("usageShows", "Usage shows", &["Used", "Left"], Some("The limit bars and numbers here and in the top bar.")),
            ]),
            sec(Some("Time"), &[
                pick("clock", "Clock", &["System", "12-hour", "24-hour"], Some("Every time shown.")),
            ]),
            sec(Some("Folders"), &[
                hand("Default working directory", Hand::Folder, "folder cwd"),
                hand("Pinned folders", Hand::Pinned, ""),
            ]),
            sec(Some("Background activity"), &[
                pick("activity", "Background activity", &["Balanced", "Performance", "Battery saver"], Some("How often git and usage are checked. Battery saver checks less, and not while the window is hidden.")),
            ]),
        ],
    },
    Page {
        id: PageId::Appearance, group: "App", label: "Appearance", icon: PageIcon::Sun, cloud: false, view: false,
        desc: "Color, size and motion.",
        sections: &[
            sec(None, &[
                hand("Theme", Hand::Theme, "color dark light import community customize os system"),
                hand("Accent color", Hand::Accent, ""),
            ]),
            sec(Some("Interface"), &[
                hand("Interface size", Hand::Zoom, "zoom"),
                pick("uiFont", "Interface font", &["From theme", "Geist", "System", "Inter", "IBM Plex Sans", "Noto Sans"], None),
                pick("uiDensity", "Density", &["From theme", "Compact", "Comfortable", "Spacious"], None),
                pick("uiCorners", "Corners", &["From theme", "Small", "Medium", "Large"], None),
                pick("paneStyle", "Panes", &["One sheet", "Separate cards"], None),
                pick("uiMotion", "Animations", &["From theme", "On", "Faster", "Off"], None),
                pick("chatLayout", "Chat layout", &["From theme", "Centered lane", "Classic"], None),
                hand("Contrast", Hand::Contrast, "muted faint lines text"),
                sw("fontSmoothing", "Smooth text", Some("Off: the system draws text its own way.")),
                sw("translucentMenus", "Translucent menus", Some("Can be slow on some graphics.")),
            ]),
            sec(Some("Chats"), &[
                pick("chatWidth", "Chat width", &["Comfortable", "Wide", "Full width"], None),
                pick("effortDisplay", "Effort in the message box", &["Name", "Bars"], Some("Bars as a narrow message box shows them.")),
                pick("codeFont", "Code font", &["From theme", "JetBrains Mono", "System", "IBM Plex Mono", "Fira Code", "Cascadia Code"], Some("Code, commands and diffs.")),
                pick("codeTextSize", "Code text size", &["From theme", "11 px", "12 px", "13 px", "14 px", "15 px"], Some("Code blocks, commands and diffs.")),
            ]),
            sec(Some("Around the chats"), &[
                sw("showUsageCard", "Usage in the status line", None),
                sw("showChatCounts", "Chat counts on projects", None),
                sw("statusLine", "Status line", Some("Limits, branch and running agents along the bottom.")),
            ]),
        ],
    },
    Page {
        id: PageId::Notifications, group: "App", label: "Notifications", icon: PageIcon::Bell, cloud: false, view: false,
        desc: "When Wraithgrid may interrupt you.",
        sections: &[
            sec(None, &[hand("Show notifications", Hand::Notify, "")]),
            sec(Some("Notify me when"), &[
                sw("notifyFinished", "A chat finishes", None).notify(),
                sw("notifyApproval", "A chat needs approval", None).notify(),
                sw("notifyLimit", "An account nears its limit", None).notify(),
                sw("notifyLogin", "An account needs a login", None).notify(),
            ]),
            sec(Some("Delivery"), &[
                hand("Sound", Hand::Sound, "chime warm"),
                hand("Volume", Hand::Volume, "sound loud quiet"),
                sw("notifyBackgroundOnly", "Only when the window is in the background", Some("For the popups. The sound still plays for a chat that isn't in view.")).notify(),
                hand("Quiet hours", Hand::Quiet, "night do not disturb"),
            ]),
        ],
    },
    Page {
        id: PageId::Keyboard, group: "App", label: "Keyboard", icon: PageIcon::Keyboard, cloud: false, view: false,
        desc: "The key of every command, and where it works.",
        sections: &[sec(None, &[
            hand("Keyboard shortcuts", Hand::Keymap, "keys binding chord keymap focus F6 when terminal"),
        ])],
    },
    Page {
        id: PageId::Plugins, group: "App", label: "Plugins", icon: PageIcon::Plug, cloud: false, view: true,
        desc: "Plugins add commands and panels to Wraithgrid.",
        sections: &[],
    },
    Page {
        id: PageId::Accounts, group: "Agents", label: "Accounts", icon: PageIcon::Users, cloud: false, view: true,
        desc: "Agent CLI accounts on this computer.",
        sections: &[],
    },
    Page {
        id: PageId::Chat, group: "Agents", label: "Chat", icon: PageIcon::Chat, cloud: false, view: false,
        desc: "What new chats start with and how they read.",
        sections: &[
            sec(Some("New chats"), &[
                hand("Model", Hand::Model, ""),
                hand("Effort", Hand::Effort, "thinking"),
                hand("Mode", Hand::Mode, "permission approval plan"),
                sw("projectMemory", "Use project memory in new chats", Some("Chats start with the notes saved for their folder on the project page. Kept on this computer; sent only to the chat's own CLI.")),
            ]),
            sec(Some("Message box"), &[
                pick("sendWith", "Send with", SEND_WITH, Some("The other one starts a new line.")),
                pick("whileWorking", "Message sent while it works", &["Joins the turn", "Waits for the turn to end"], Some("claude and codex can take it into the turn. Others always wait.")),
                pick("voiceLanguage", "Voice typing language", &["Detect", "English", "Khmer", "French", "German", "Spanish", "Japanese", "Chinese"], Some("A chosen one is faster and steadier than detecting it.")),
                sw("slashSkills", "Skills in the / menu", Some("Off: Wraithgrid and built-in commands only. Typing $ still lists codex skills.")),
            ]),
            sec(Some("Conversation"), &[
                pick("chatTextSize", "Text size", &["From theme", "13 px", "14 px", "15 px", "16 px", "17 px"], None),
                pick("thinkingView", "Thinking", &["Collapsed", "Hidden", mark!("state", "Open")], None),
                pick("toolView", "Tool calls", &["Collapsed", mark!("state", "Open")], None),
                pick("chatToolCalls", "Tool calls shown", &["All", "Hide successful", "Zen", "Hide all"], Some("Zen keeps only the answers, questions, failures and the files changed. Hide all keeps a line per run.")),
                sw("wrapCode", "Wrap long code lines", None),
                sw("showTimes", "Show message times", Some("For messages from now on.")),
            ]),
            sec(Some("Accessibility"), &[
                pick("announce", "Screen readers hear", &["The state", "The state and answers", "Everything"], Some("Working, done and approvals; then each answer's start; then each step.")),
                sw("titleStatus", "Chat state in the window title", Some("Working or Approval, for the chat in focus.")),
            ]),
            sec(Some("Settle and snooze"), &[
                hand("Snooze menu", Hand::Snooze, "snooze presets later remind"),
                pick("autoSettleDays", "Settle idle chats", &["Never", "After a day", "After 3 days", "After a week", "After 2 weeks", "After 30 days"], Some("Chats with no turn for that long. Never pinned ones, or ones working or waiting for you.")),
            ]),
            sec(Some("Voice and read aloud"), &[
                sw("voiceTranslate", "Translate voice typing to English", Some("Speak any language; English goes into the box.")),
                sw("voiceFillers", "Remove filler words", Some("Um, uh, erm and ah are left out of what goes into the box.")),
                pick("voiceUnload", "Free the speech model when idle", &["Never", "After 2 minutes", "After 5 minutes", "After 15 minutes", "After an hour"], Some("Frees its memory. Loading it again takes a second or two.")),
                pick("readSpeed", "Read aloud speed", &["0.8×", "Normal", "1.25×", "1.5×"], None),
                hand("Read aloud voice", Hand::ReadVoice, "speech speak tts"),
            ]),
        ],
    },
    Page {
        id: PageId::Limits, group: "Agents", label: "Usage and limits", icon: PageIcon::Gauge, cloud: false, view: false,
        desc: "What happens when an account reaches its limit.",
        sections: &[
            sec(None, &[hand("Limits and spend", Hand::UsageLink, "cost tokens usage")]),
            sec(Some("At the limit"), &[
                hand("Switch account", Hand::AutoSwitch, "auto"),
                hand("Counts as reached at", Hand::SwitchAt, "percent threshold"),
                pick("switchOrder", "Switch order", &["Order in Accounts", "Most room left"], None),
                pick("atLimitNoAccount", "When no account has room", &["Stop", "Carry on at the reset", "Snooze until the reset"], Some("Carry on sends \"Continue.\" to a turn the limit cut off, once the limit resets while Wraithgrid is open.")),
                pick("warnAt", "Warn me at", &["Off", "70%", "80%", "90%"], Some("One notification.")).notify(),
            ]),
        ],
    },
    Page {
        id: PageId::Mcp, group: "Agents", label: "MCP servers", icon: PageIcon::Server, cloud: false, view: true,
        desc: "Tools your agents can call.",
        sections: &[],
    },
    Page {
        id: PageId::Mods, group: "Agents", label: "Claude mods", icon: PageIcon::Mods, cloud: false, view: true,
        desc: "Mods change claude's own screen, in every claude account. claude calls them plugins.",
        sections: &[],
    },
    Page {
        id: PageId::Clis, group: "Agents", label: "Agent CLIs", icon: PageIcon::Tool, cloud: false, view: false,
        desc: "Where each CLI is found, and what accounts share.",
        sections: &[
            sec(None, &[
                hand("claude binary", Hand::ClaudeBinary, "path override"),
                hand("Other agent CLIs", Hand::CliPaths, "codex gemini agy opencode cursor copilot qwen path"),
                sw("cursorChat", "Open Cursor accounts as chats", Some("Off, they open in a terminal. Cursor's chat view is new and not yet tried with a real account.")),
                hand("Extra arguments for chats", Hand::CliArgs, "flags options launch args claude codex agy qwen"),
                hand("Shared instructions and skills", Hand::Shared, "CLAUDE.md AGENTS.md brain"),
            ]),
            sec(Some("Experimental"), &[
                hand("Computer use", Hand::Computer, "desktop apps screen mouse keyboard control window x11 wayland"),
            ]),
            sec(Some("MCP servers"), &[
                pick("mcpAddTo", "Add a server to", &["Accounts you pick", "All accounts"], Some("What the Add MCP server dialog starts with.")),
                step("mcpTimeout", "Wait for the server list", 5, Show::Seconds, Some("How long a CLI may take to list and check its MCP servers.")),
            ]),
            sec(Some("Claude mods"), &[
                sw("modsAutoUpdate", "Update mods automatically", Some("Once a day, in the background. Running chats keep the version they started with.")),
            ]),
        ],
    },
    Page {
        id: PageId::Terminal, group: "Workspace", label: "Terminal", icon: PageIcon::Terminal, cloud: false, view: false,
        desc: "Colors, text and behavior of terminals.",
        sections: &[
            sec(None, &[
                hand("Terminal colors", Hand::Palette, "palette dracula nord solarized"),
                hand("Terminal font", Hand::Font, "size mono"),
            ]),
            sec(Some("Text and cursor"), &[
                step("termLineHeight", "Line height", 5, Show::Hundredths, None),
                pick("termCursor", "Cursor", &["Block", "Bar", "Underline"], None),
                sw("termBlink", "Blinking cursor", None),
            ]),
            sec(Some("Behavior"), &[
                hand("Shell for plain panes", Hand::Shell, "bash zsh fish powershell"),
                pick("termScrollback", "Scrollback", &["1,000 lines", "5,000 lines", "20,000 lines", "50,000 lines"], Some("For terminals opened from now on.")),
                sw("termCopyOnSelect", "Copy on select", None),
                pick("termBell", "Bell", &["Off", "Visual", "Sound"], None),
                hand("Draw with the GPU", Hand::Gpu, "webgl"),
            ]),
        ],
    },
    Page {
        id: PageId::Git, group: "Workspace", label: "Git and worktrees", icon: PageIcon::Branch, cloud: false, view: false,
        desc: "Branches, worktree chats and the Changes panel.",
        sections: &[
            sec(Some("Worktrees"), &[
                hand("Branch name prefix", Hand::BranchPrefix, ""),
                hand("Worktree folder", Hand::WorktreeFolder, "path location where"),
                pick("worktreeOnDelete", "When the last chat on a worktree closes", &["Ask", "Keep the folder", "Remove the folder"], Some("The branch and its commits stay. Uncommitted work is never removed without asking.")),
                pick("newChatWhere", "New chats start", &["In the project folder", "On a new branch"], Some("What \"Work on a new branch\" in New chat starts as.")),
                sw("worktreeFromRemote", "Branch from the remote", Some("New branches start from origin's default branch, fetched first. Offline, from this folder's commit.")),
                pick("worktreeSubmodules", "Submodules", &["Leave out", "Check out, nested ones too", "Check out, top level only"], Some("In new worktrees.")),
                pick("worktreeCleanupDays", "Remove idle worktrees", &["Never", "After 7 days", "After 30 days", "After 90 days"], Some("Only ones Wraithgrid made, with every chat closed or settled, nothing uncommitted and no commit that is only there. The branch stays.")),
            ]),
            sec(Some("Changes panel"), &[
                pick("diffLayout", "Diff layout", &["Unified", "Split"], None),
                pick("diffColors", "Diff colors", &["Green and red", "Blue and orange"], Some("Blue and orange stay apart for red–green color blindness.")),
                sw("diffCollapsed", "Files start collapsed", None),
                sw("openChangesAfterTurn", "Open after a turn that edits files", Some("Shows the chat's Last turn, for the chat you are in.")),
                sw("diffIgnoreWhitespace", "Ignore whitespace changes", None),
                sw("confirmPush", "Confirm before push", None),
            ]),
            sec(Some("Drafts by an agent"), &[
                hand("Written by", Hand::DraftAccount, "commit message pull request agent write draft account"),
                hand("Draft model", Hand::DraftModel, "commit message pull request agent write"),
                hand("Style note", Hand::DraftStyle, "commit message pull request conventional commits language"),
            ]),
        ],
    },
    Page {
        id: PageId::Web, group: "Connections", label: "Web access", icon: PageIcon::Globe, cloud: true, view: false,
        desc: "Use this computer's projects from a browser.",
        sections: &[sec(None, &[
            hand("Web access", Hand::Web, "browser pair relay remote phone"),
            pick("unpairIdleDays", "Unpair browsers not seen for", &["Never", "30 days", "90 days"], Some("Counted from when this computer last saw the browser.")),
        ])],
    },
    Page {
        id: PageId::Integrations, group: "Connections", label: "Integrations", icon: PageIcon::List, cloud: false, view: false,
        desc: "Issue trackers for the Tasks list in the Changes panel.",
        sections: &[sec(None, &[
            hand("Issue trackers", Hand::Integrations, "linear jira atlassian issues tasks tickets token api key"),
        ])],
    },
    Page {
        id: PageId::Bots, group: "Connections", label: "Bots", icon: PageIcon::Chat, cloud: false, view: false,
        desc: "Reach your agents from Telegram or Slack.",
        sections: &[sec(None, &[
            hand("Messengers", Hand::Bots, "telegram slack bot token messenger phone message allow list"),
        ])],
    },
    Page {
        id: PageId::Machines, group: "Connections", label: "Machines and CLI", icon: PageIcon::Monitor, cloud: false, view: false,
        desc: "Other computers over SSH, and the wraithgrid command.",
        sections: &[sec(None, &[
            hand("Machines", Hand::Machines, "ssh remote"),
            hand("Command line", Hand::Cli, "wraithgrid command"),
        ])],
    },
    Page {
        id: PageId::Data, group: "System", label: "Data and storage", icon: PageIcon::Data, cloud: false, view: false,
        desc: "Where settings live, a copy of them, what is kept and what is sent.",
        sections: &[
            sec(None, &[
                hand("Settings file", Hand::Location, "config.json path"),
                hand("Export settings", Hand::Export, "back up backup"),
                hand("Import settings", Hand::Import, "restore backup"),
                hand("Reset all settings", Hand::Reset, "defaults"),
            ]),
            sec(Some("Kept on this computer"), &[
                pick("usageKeepDays", "Keep usage for", &["Always", "30 days", "90 days", "One year"], None),
                pick("checkpointKeepDays", "Keep rewind checkpoints for", &["Always", "7 days", "30 days"], Some("The newest 50 of each chat at most. Older messages can no longer rewind files.")),
            ]),
            sec(Some("Sent to Wraithgrid"), &[
                sw("shareUsageStats", "Share usage statistics", Some("Sends hours used and feature counts to Wraithgrid. Never prompts, code, file paths or terminal output.")),
            ]),
        ],
    },
    Page {
        id: PageId::About, group: "System", label: "Updates and about", icon: PageIcon::Info, cloud: false, view: false,
        desc: "Versions, and how to reach us.",
        sections: &[sec(None, &[
            hand("Updates", Hand::Updates, "version release"),
            pick("channel", "Update channel", &["Stable", "Beta"], Some("Beta also offers versions still being tried out.")),
            sw("backgroundDownload", "Download updates in the background", Some("Installed when you restart.")),
            pick("updateAlerts", "Update alerts", &["Bar and notification", "Bar only", "Off"], Some("When a new version or a note from Wraithgrid arrives while the app is open. Off leaves the status bar item only.")),
            hand("Send feedback", Hand::Feedback, "bug idea report attach"),
            hand("System details", Hand::SystemDetails, "report problem copy"),
            hand("What's new", Hand::WhatsNew, "release notes changelog"),
        ])],
    },
];

/// The pages this window shows: the account's own ones only while signed in.
pub(crate) fn pages(signed_in: bool) -> Vec<&'static Page> {
    PAGES.iter().filter(|p| signed_in || !p.cloud).collect()
}

pub(crate) fn page(id: PageId) -> &'static Page {
    PAGES
        .iter()
        .find(|p| p.id == id)
        .expect("every page id has a page")
}

/// A search's hits: per page, its matching rows in place (`Results`), and pages of their own
/// (Accounts, Mods) whose name or line match.
pub(crate) fn search(query: &str, pages: &[&'static Page]) -> Vec<(&'static Page, Vec<Item>)> {
    // The Khmer keyboard types a zero-width space between words.
    let q = query.trim().to_lowercase().replace('\u{200b}', "");
    pages
        .iter()
        .filter_map(|page| {
            let items: Vec<Item> = page
                .sections
                .iter()
                .flat_map(|s| s.items.iter())
                .filter(|it| it.search_text(page).contains(&q))
                .copied()
                .collect();
            let own = page.view
                && [page.label, page.desc, tr(page.label), tr(page.desc)]
                    .join(" ")
                    .replace('\u{200b}', "")
                    .to_lowercase()
                    .contains(&q);
            (!items.is_empty() || own).then_some((*page, items))
        })
        .collect()
}

/// The next page for an arrow key in the nav (`step`): wraps around; Home and End.
pub(crate) fn step_page(pages: &[&'static Page], at: PageId, key: &str) -> Option<PageId> {
    let i = pages.iter().position(|p| p.id == at).unwrap_or(0);
    let n = pages.len();
    let to = match key {
        "down" | "right" => (i + 1) % n,
        "up" | "left" => (i + n - 1) % n,
        "home" => 0,
        "end" => n - 1,
        _ => return None,
    };
    Some(pages[to].id)
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute (through `gpui_kit::*`); these are plain tests.
    use core::prelude::v1::test;
    use wraithgrid_core::prefs::{Pref, PREFS};

    #[test]
    fn every_pref_row_names_a_real_option_of_its_kind() {
        for page in PAGES {
            for item in page.sections.iter().flat_map(|s| s.items) {
                let spec = |k: &str| PREFS.iter().find(|(key, _)| *key == k).map(|(_, p)| *p);
                match item.row {
                    Row::Switch(k) => assert!(matches!(spec(k), Some(Pref::Bool(_))), "{k}"),
                    Row::Pick(k, labels) => {
                        let n = match spec(k) {
                            Some(Pref::One(of)) => of.len(),
                            Some(Pref::Num(_, of)) => of.len(),
                            other => panic!("{k}: {other:?}"),
                        };
                        assert!(labels.len() <= n, "{k}: more labels than values");
                    }
                    Row::Step(k, by, _) => {
                        assert!(matches!(spec(k), Some(Pref::Int(..))), "{k}");
                        assert!(by > 0);
                    }
                    Row::Hand(_) => {}
                }
            }
        }
    }

    /// Every text of a const table is drawn with `tr`, which the scan of the source can't see:
    /// here the General page and the page list (#287). Phase 2 takes the `filter` out.
    #[test]
    fn the_general_page_is_listed_for_translation() {
        let mut texts = vec![];
        for p in PAGES {
            texts.extend([p.label, p.group]);
        }
        for p in PAGES.iter().filter(|p| p.id == PageId::General) {
            texts.push(p.desc);
            for s in p.sections {
                texts.extend(s.title);
                for i in s.items {
                    texts.push(i.title);
                    texts.extend(i.desc);
                    if let Row::Pick(_, labels) = i.row {
                        texts.extend(labels);
                    }
                }
            }
        }
        // Both systems' wordings, whichever this one is.
        texts.extend(["Quit with ⌘Q", "Quit with Ctrl+Q"]);
        texts.retain(|t| !t.is_empty() && !wraithgrid_i18n::has(t));
        assert!(texts.is_empty(), "in no en.json: {texts:?}");
    }

    #[test]
    fn search_finds_a_row_in_the_language_shown_and_in_english() {
        use wraithgrid_i18n::with;
        let all = pages(false);
        let found = |q: &str| {
            search(q, &all)
                .iter()
                .any(|(_, i)| i.iter().any(|i| i.title == "Clock"))
        };
        with(Lang::Id, || {
            assert!(found("clock"));
            assert!(found(&tr("Clock").to_lowercase()));
        });
        with(Lang::Km, || {
            let typed = tr("Clock").replace('\u{200b}', "");
            assert!(found(&typed));
            // As the Khmer keyboard types it.
            let (a, b) = typed.split_at(typed.char_indices().nth(4).unwrap().0);
            assert!(found(&format!("{a}\u{200b}{b}")));
        });
        // A page of its own (Accounts) by the name the list gives it.
        with(Lang::De, || {
            let hits = search("konten", &all);
            assert!(hits.iter().any(|(p, _)| p.id == PageId::Accounts));
        });
        with(Lang::Es, || {
            assert_eq!(tr(mark!("state", "Open")), "Abierto")
        });
        assert_eq!(tr(mark!("state", "Open")), "Open");
    }

    #[test]
    fn page_ids_round_trip_and_cloud_pages_hide_signed_out() {
        for p in PAGES {
            assert_eq!(PageId::parse(p.id.as_str()), Some(p.id));
        }
        assert!(pages(false).iter().all(|p| !p.cloud));
        assert_eq!(pages(true).len(), PAGES.len());
        assert_eq!(PageId::parse("nope"), None);
    }

    #[test]
    fn search_finds_rows_by_title_words_labels_and_page() {
        let all = pages(true);
        let ids = |q: &str| -> Vec<(PageId, Vec<&str>)> {
            search(q, &all)
                .into_iter()
                .map(|(p, items)| (p.id, items.iter().map(|i| i.title).collect()))
                .collect()
        };
        // A pick's labels: "24-hour" is only a label of Clock.
        assert_eq!(ids("24-hour"), vec![(PageId::General, vec!["Clock"])]);
        // Extra words of a hand row.
        assert!(ids("CHIME")
            .iter()
            .any(|(p, t)| *p == PageId::Notifications && t.contains(&"Sound")));
        // A page of its own by its line.
        assert!(ids("agent cli accounts")
            .iter()
            .any(|(p, t)| *p == PageId::Accounts && t.is_empty()));
        // The page's name finds all its rows.
        let git = ids("git and worktrees");
        assert_eq!(git.len(), 1);
        assert_eq!(git[0].1.len(), 16);
        assert!(ids("zzzz-nothing").is_empty());
        // Signed out, the profile is not searched.
        assert!(search("password", &pages(false))
            .iter()
            .all(|(p, _)| p.id != PageId::Profile));
    }

    #[test]
    fn arrows_wrap_around_the_nav() {
        let all = pages(false);
        assert_eq!(
            step_page(&all, PageId::General, "down"),
            Some(PageId::Appearance)
        );
        assert_eq!(step_page(&all, PageId::General, "up"), Some(PageId::About));
        assert_eq!(
            step_page(&all, PageId::About, "right"),
            Some(PageId::General)
        );
        assert_eq!(step_page(&all, PageId::Chat, "home"), Some(PageId::General));
        assert_eq!(step_page(&all, PageId::Chat, "end"), Some(PageId::About));
        assert_eq!(step_page(&all, PageId::Chat, "x"), None);
    }

    #[test]
    fn steppers_show_their_unit() {
        assert_eq!(Show::Seconds.text(60), "60 s");
        assert_eq!(Show::Hundredths.text(115), "1.15");
    }
}
