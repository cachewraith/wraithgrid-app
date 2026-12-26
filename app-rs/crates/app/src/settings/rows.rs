//! The rows written by hand (`pages.tsx`, `DataRows.tsx`, `ExtraRows.tsx`): settings outside
//! `prefs`, and options that need more than a switch or a pick.

use crate::switch::Switch;
use gpui_kit::component::slider::Slider;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

use super::logic;
use super::pages::Hand;
use super::{
    ghost_button, hint, hint_owned, mode_hint, mode_label, row, set_row, small_button, stepper_el,
    switch, z, Field, SettingsEvent, SettingsLink, SettingsView,
};
use crate::a11y::A11y as _;
use wraithgrid_core::paths::{config_file_path, contract_home, current_user_data_dir, home_dir};
use wraithgrid_core::types::*;
use wraithgrid_i18n::{mark, t, tr};

const PINS_MAX: usize = 20;
const BACKUP_MAX: u64 = 256 * 1024;

impl SettingsView {
    /// Asks the speech command for its voices once, the first time Read aloud voice shows.
    fn list_voices(&mut self, cx: &mut Context<Self>) {
        if self.voices.is_some() || self.voices_task.is_some() {
            return;
        }
        let list =
            cx.background_spawn(async { crate::speech::list_voices(crate::speech::Os::current()) });
        self.voices_task = Some(cx.spawn(async move |this, cx| {
            let voices = list.await;
            let _ = this.update(cx, |this, cx| {
                this.voices = Some(voices);
                cx.notify();
            });
        }));
    }

    pub(super) fn hand_row(
        &mut self,
        h: Hand,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = self.config.settings.clone();
        let notify = s.notify_panes;
        let mac = cfg!(target_os = "macos");
        let mod_key = if mac { "⌘" } else { "Ctrl+" };
        match h {
            Hand::Profile => self.profile_rows(window, cx),
            Hand::Theme => self.theme_row(crate::theme::system_dark(window), cx),
            Hand::Accent => self.accent_row(window, cx),
            Hand::Palette => self.palette_row(window, cx),
            Hand::Font => self.font_row(window, cx),
            Hand::ClaudeBinary => self.claude_row(cx),
            Hand::CliPaths => self.cli_paths_row(cx),
            Hand::CliArgs => self.cli_args_row(cx),
            Hand::Shared => self.shared_row(cx),
            Hand::Shell => self.shell_row(cx),
            Hand::Keymap => self.keymap(window, cx),
            Hand::Language => self.language_row(window, cx),
            Hand::Close => {
                const CLOSE: [(CloseMode, &str); 3] = [
                    (CloseMode::Ask, mark!("Ask each time")),
                    (CloseMode::Keep, mark!("Keep agents running")),
                    (CloseMode::Stop, mark!("Stop agents and quit")),
                ];
                let pick = self.select(
                    "pick-close",
                    t!("When the window closes"),
                    CLOSE.iter().map(|(_, l)| tr(l).to_string()).collect(),
                    CLOSE.iter().position(|(m, _)| *m == s.on_window_close),
                    true,
                    |this, i, _, cx| {
                        let m = CLOSE[i].0;
                        this.update(cx, move |s| s.on_window_close = m)
                    },
                    window,
                    cx,
                );
                set_row(
                    t!("When the window closes"),
                    Some(t!("Kept agents go on using CPU and your plan. The tray icon brings them back.").into()),
                    false,
                    false,
                    pick,
                    cx,
                )
            }
            Hand::Folder => set_row(
                t!("Default working directory"),
                Some(t!("Where the folder picker opens.").into()),
                false,
                false,
                div()
                    .w(z(320.))
                    .child(self.field_row(Field::DefaultCwd, Some(true), cx)),
                cx,
            ),
            Hand::Pinned => self.pinned_row(cx),
            Hand::Zoom => {
                let zoom = s.ui_zoom;
                let min = zoom <= UI_ZOOM_STEPS[0] + 1e-6;
                let max = zoom >= UI_ZOOM_STEPS[UI_ZOOM_STEPS.len() - 1] - 1e-6;
                set_row(
                    t!("Interface size"),
                    Some(t!("{mod_key}+ and {mod_key}- change it anywhere.", mod_key = mod_key).into()),
                    false,
                    false,
                    stepper_el(
                        "zoom",
                        t!("Interface size"),
                        format!("{}%", (zoom * 100.0).round()),
                        min,
                        max,
                        |this, d, cx| {
                            this.update(cx, move |s| s.ui_zoom = step_zoom(s.ui_zoom, d as i8))
                        },
                        cx,
                    ),
                    cx,
                )
            }
            Hand::Notify => set_row(
                t!("Show notifications"),
                Some(t!("Desktop notifications for chats you aren't looking at. Click one to open it.").into()),
                false,
                false,
                Switch::new("notify-panes")
                    .color(crate::theme::accent(cx))
                    .checked(notify)
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        let v = *v;
                        this.update(cx, move |s| s.notify_panes = v)
                    })),
                cx,
            ),
            Hand::Sound => {
                const SOUNDS: [(&str, &str); 4] =
                    [("warm", mark!("Warm")), ("soft", mark!("Soft")), ("chime", mark!("Chime")), ("none", mark!("None"))];
                let now = self.pref("notifySound");
                let pick = self.select(
                    "pick-sound",
                    t!("Sound"),
                    SOUNDS.iter().map(|(_, l)| tr(l).to_string()).collect(),
                    SOUNDS.iter().position(|(v, _)| now == *v),
                    notify,
                    |this, i, _, cx| {
                        this.set_pref("notifySound", Value::from(SOUNDS[i].0), cx);
                        // A pick plays what it sounds like (`SoundRow`).
                        let v = this.volume.read(cx).value().start().round() as i64;
                        crate::sounds::play(SOUNDS[i].0, crate::sounds::SoundEvent::Done, v);
                    },
                    window,
                    cx,
                );
                set_row(t!("Sound"), None, !notify, false, pick, cx)
            }
            Hand::Volume => {
                let off = !notify || self.pref("notifySound") == "none";
                let v = self.volume.read(cx).value().start().round() as i64;
                set_row(
                    t!("Volume"),
                    None,
                    off,
                    false,
                    self.slider_el(self.volume.clone(), t!("Volume"), v, off),
                    cx,
                )
            }
            Hand::Contrast => {
                let v = self.contrast.read(cx).value().start().round() as i64;
                set_row(
                    t!("Contrast"),
                    Some(t!("Faint text and lines: 100% is the theme's own.").into()),
                    false,
                    false,
                    self.slider_el(self.contrast.clone(), t!("Contrast"), v, false),
                    cx,
                )
            }
            Hand::Quiet => {
                let on = self.pref("quietHours") == "on";
                let time = |field: Field, this: &Self| {
                    div()
                        .w(z(104.))
                        .child(crate::page::soft(super::field_input(&this.input(field), field), cx))
                };
                let errors: Vec<String> = [Field::QuietFrom, Field::QuietTo]
                    .iter()
                    .filter_map(|f| self.error(*f))
                    .collect();
                let control = div()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .when(on, |d| {
                        d.child(time(Field::QuietFrom, self))
                            .child(time(Field::QuietTo, self))
                    })
                    .child(
                        Switch::new("quiet-hours")
                            .color(crate::theme::accent(cx))
                            .checked(on)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                let v = if *v { "on" } else { "off" };
                                this.set_pref("quietHours", Value::from(v), cx)
                            })),
                    );
                let desc = errors
                    .first()
                    .cloned()
                    .unwrap_or_else(|| t!("Approvals still come through.").into());
                set_row(t!("Quiet hours"), Some(desc.into()), !notify, false, control, cx)
            }
            Hand::Model => {
                // The default account's own list once one of its chats started (else the
                // first account's); a model typed in the Tauri app, or set by hand, stays.
                let account = s
                    .default_account_id
                    .clone()
                    .or_else(|| self.config.accounts.first().map(|a| a.id.clone()));
                let reported = account.and_then(|id| {
                    cx.try_global::<super::AccountModels>()
                        .and_then(|m| m.0.get(&id).cloned())
                });
                let options = logic::model_options(reported.as_deref(), s.chat_model.as_deref());
                let (values, labels): (Vec<Option<String>>, Vec<String>) =
                    options.into_iter().unzip();
                let at = values.iter().position(|v| *v == s.chat_model);
                let pick = self.select(
                    "pick-model",
                    t!("Model"),
                    labels,
                    at,
                    true,
                    move |this, i, window, cx| {
                        let v = values[i].clone().unwrap_or_default();
                        this.set_field(Field::ChatModel, v, window, cx)
                    },
                    window,
                    cx,
                );
                set_row(
                    t!("Model"),
                    Some(t!("Each chat can switch from its message box.").into()),
                    false,
                    false,
                    pick,
                    cx,
                )
            }
            Hand::Effort => {
                let values: Vec<Option<ChatEffort>> = std::iter::once(None)
                    .chain(ChatEffort::ALL.iter().map(|e| Some(*e)))
                    .collect();
                let labels = values
                    .iter()
                    .map(|e| e.map_or(t!("Default"), super::effort_label).to_string())
                    .collect();
                let at = values.iter().position(|e| *e == s.chat_effort);
                let pick = self.select(
                    "pick-effort",
                    t!("Effort"),
                    labels,
                    at,
                    true,
                    move |this, i, _, cx| {
                        let e = values[i];
                        this.update(cx, move |s| s.chat_effort = e)
                    },
                    window,
                    cx,
                );
                set_row(
                    t!("Effort"),
                    Some(t!("Higher is slower and uses more of your plan.").into()),
                    false,
                    false,
                    pick,
                    cx,
                )
            }
            Hand::Mode => {
                const MODES: [ChatMode; 5] = [
                    ChatMode::Default,
                    ChatMode::AcceptEdits,
                    ChatMode::Plan,
                    ChatMode::Auto,
                    ChatMode::DontAsk,
                ];
                let mode = s.chat_mode.unwrap_or(ChatMode::Default);
                let pick = self.select(
                    "pick-mode",
                    t!("Mode"),
                    MODES.iter().map(|m| mode_label(*m).to_string()).collect(),
                    MODES.iter().position(|m| *m == mode),
                    true,
                    |this, i, _, cx| {
                        let m = MODES[i];
                        this.update(cx, move |s| {
                            s.chat_mode = (m != ChatMode::Default).then_some(m)
                        })
                    },
                    window,
                    cx,
                );
                set_row(
                    t!("Mode"),
                    Some(t!("{hint}. Full access is only offered per chat.", hint = mode_hint(mode)).into()),
                    false,
                    false,
                    pick,
                    cx,
                )
            }
            Hand::AutoSwitch => {
                const SWITCH: [(AutoSwitchMode, &str); 3] = [
                    (AutoSwitchMode::Ask, mark!("Ask first")),
                    (AutoSwitchMode::Auto, mark!("Automatically")),
                    (AutoSwitchMode::Off, mark!("Off")),
                ];
                let pick = self.select(
                    "pick-autoswitch",
                    t!("Switch account"),
                    SWITCH.iter().map(|(_, l)| tr(l).to_string()).collect(),
                    SWITCH.iter().position(|(m, _)| *m == s.auto_switch_mode),
                    true,
                    |this, i, _, cx| {
                        let m = SWITCH[i].0;
                        this.update(cx, move |s| s.auto_switch_mode = m)
                    },
                    window,
                    cx,
                );
                set_row(
                    t!("Switch account"),
                    Some(t!("The chat carries on, with the whole conversation, as the next account of the same CLI with room.").into()),
                    false,
                    false,
                    pick,
                    cx,
                )
            }
            Hand::SwitchAt => {
                let off = s.auto_switch_mode == AutoSwitchMode::Off;
                let mut at: Vec<i64> = vec![80, 90, 95, 100, s.auto_switch_at];
                at.sort_unstable();
                at.dedup();
                let pick = self.select(
                    "pick-switchat",
                    t!("Counts as reached at"),
                    at.iter().map(|p| format!("{p}%")).collect(),
                    at.iter().position(|p| *p == s.auto_switch_at),
                    !off,
                    move |this, i, _, cx| {
                        let p = at[i];
                        this.update(cx, move |s| s.auto_switch_at = p)
                    },
                    window,
                    cx,
                );
                set_row(t!("Counts as reached at"), None, off, false, pick, cx)
            }
            Hand::UsageLink => set_row(
                t!("Limits and spend"),
                Some(t!("Every account's windows, and what chats used.").into()),
                false,
                false,
                small_button("open-usage", t!("Open usage"), true, cx).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.flush(cx);
                        cx.emit(SettingsEvent::Open(SettingsLink::Usage))
                    },
                )),
                cx,
            ),
            Hand::Gpu => set_row(
                t!("Draw with the GPU"),
                Some(t!("Keeps mods that animate all the time smooth.").into()),
                false,
                false,
                Switch::new("gpu-terminal")
                    .color(crate::theme::accent(cx))
                    .checked(s.gpu_terminal)
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        let v = *v;
                        this.update(cx, move |s| s.gpu_terminal = v)
                    })),
                cx,
            ),
            Hand::BranchPrefix => set_row(
                t!("Branch name prefix"),
                Some(t!("Put before the branch of a new worktree, like feat/.").into()),
                false,
                false,
                div().w(z(220.)).child(self.field_row(Field::BranchPrefix, None, cx)),
                cx,
            ),
            Hand::DraftAccount | Hand::DraftModel | Hand::DraftStyle => {
                self.draft_row(h, window, cx)
            }
            Hand::WorktreeFolder => set_row(
                t!("Worktree folder"),
                Some(t!("Where new worktrees are made. The ones there now stay.").into()),
                false,
                false,
                div()
                    .w(z(320.))
                    .child(self.field_row(Field::WorktreeFolder, Some(true), cx)),
                cx,
            ),
            Hand::Snooze => {
                let text = self.input(Field::Snooze).read(cx).value().to_string();
                let ignored = logic::snooze_ignored(&text);
                let desc = if ignored.is_empty() {
                    t!("Comma-separated: 30m, 2h, 18:00, tomorrow 09:00, mon 09:00. Up to {snooze_presets_max}.", snooze_presets_max = logic::SNOOZE_PRESETS_MAX)
                } else {
                    t!("Left out: {ignored}", ignored = ignored.join(", "))
                };
                let default = logic::pref_default_text("snoozePresets");
                let control = div()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .child(div().w(z(300.)).child(self.field_row(Field::Snooze, None, cx)))
                    .when(text != default, |d| {
                        d.child(small_button("snooze-reset", t!("Reset"), true, cx).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.set_field(Field::Snooze, default.into(), window, cx)
                            }),
                        ))
                    });
                set_row(t!("Snooze menu"), Some(desc.into()), false, false, control, cx)
            }
            Hand::ReadVoice => {
                self.list_voices(cx);
                let saved = self.pref("readVoice").as_str().unwrap_or("").to_string();
                let voices = self.voices.clone().unwrap_or_default();
                // `ReadVoiceRow`: Default, the speech command's voices, and one chosen on
                // another computer (or not listed) as "(not here)".
                let mut values = vec![String::new()];
                let mut labels = vec![t!("Default").to_string()];
                for v in &voices {
                    values.push(v.value.clone());
                    labels.push(v.label.clone());
                }
                if !saved.is_empty() && !values.contains(&saved) {
                    values.push(saved.clone());
                    labels.push(if self.voices.is_some() {
                        t!("{saved} (not here)", saved = saved)
                    } else {
                        saved.clone()
                    });
                }
                let at = values.iter().position(|v| *v == saved);
                let pick = self.select(
                    "pick-readvoice",
                    t!("Read aloud voice"),
                    labels,
                    at,
                    true,
                    move |this, i, _, cx| {
                        if let Some(v) = values.get(i) {
                            this.set_pref("readVoice", Value::from(v.clone()), cx)
                        }
                    },
                    window,
                    cx,
                );
                let desc = match &self.voices {
                    None => Some(t!("Looking for the computer's voices…").into()),
                    Some(v) if v.is_empty() => Some(
                        t!("No voices to pick here: the computer's speech command reads aloud in its own.")
                            .into(),
                    ),
                    Some(_) => None,
                };
                set_row(t!("Read aloud voice"), desc, false, false, pick, cx)
            }
            Hand::Feedback => set_row(
                t!("Send feedback"),
                Some(t!("Report a bug or share an idea, with files.").into()),
                false,
                false,
                small_button("send-feedback", t!("Send feedback"), true, cx).on_click(cx.listener(
                    |_, _, _, cx| cx.emit(SettingsEvent::Open(SettingsLink::Feedback)),
                )),
                cx,
            ),
            Hand::Updates => match self.about.clone() {
                Some(about) => div()
                    .py(z(16.))
                    .child(about.update(cx, |a, cx| a.updates_element(cx)))
                    .into_any_element(),
                None => div().into_any_element(),
            },
            Hand::WhatsNew => match self.about.clone() {
                Some(about) => div()
                    .py(z(16.))
                    .child(about.update(cx, |a, cx| a.whats_new_element(cx)))
                    .into_any_element(),
                None => div().into_any_element(),
            },
            Hand::SystemDetails => set_row(
                t!("System details"),
                Some(t!("For a report you write yourself.").into()),
                false,
                false,
                small_button(
                    "copy-details",
                    if self.copied { t!("Copied") } else { t!("Copy details") },
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(system_details()));
                    this.copied = true;
                    cx.notify();
                })),
                cx,
            ),
            Hand::Location => {
                let path = config_file_path(&current_user_data_dir())
                    .to_string_lossy()
                    .into_owned();
                let home = home_dir().to_string_lossy().into_owned();
                set_row(
                    t!("Settings file"),
                    Some(contract_home(&path, &home).into()),
                    false,
                    false,
                    div(),
                    cx,
                )
            }
            Hand::Export => set_row(
                t!("Export settings"),
                Some(
                    self.export_note
                        .clone()
                        .unwrap_or_else(|| t!("Looks, options, shortcuts and saved prompts. Never logins.").into())
                        .into(),
                ),
                false,
                false,
                small_button("export-settings", t!("Export…"), true, cx)
                    .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                cx,
            ),
            Hand::Import => set_row(
                t!("Import settings"),
                Some(
                    self.import_note
                        .clone()
                        .unwrap_or_else(|| t!("From a file Export made.").into())
                        .into(),
                ),
                false,
                false,
                small_button("import-settings", t!("Import…"), true, cx)
                    .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
                cx,
            ),
            Hand::Reset => {
                let asking = self.reset_asking;
                let theme = cx.theme().clone();
                let control = if asking {
                    div()
                        .flex()
                        .gap(z(8.))
                        .child(ghost_button("reset-cancel", t!("Cancel"), cx).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.reset_asking = false;
                                cx.notify();
                            },
                        )))
                        .child(
                            small_button("reset-confirm", t!("Reset settings"), true, cx)
                                .bg(theme.danger.opacity(0.14))
                                .text_color(theme.danger)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reset_asking = false;
                                    this.patch(cx, |c| {
                                        c.settings = logic::reset_settings(&c.settings)
                                    });
                                    this.reload_fields(window, cx);
                                })),
                        )
                } else {
                    div().child(small_button("reset-ask", t!("Reset…"), true, cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.reset_asking = true;
                            cx.notify();
                        }),
                    ))
                };
                set_row(
                    t!("Reset all settings"),
                    Some(
                        if asking {
                            t!("Looks, options and shortcuts go back to their defaults.")
                        } else {
                            t!("Accounts, projects, chats and paths are kept.")
                        }
                        .into(),
                    ),
                    false,
                    false,
                    control,
                    cx,
                )
            }
            Hand::Cli => row(
                t!("Command line"),
                t!("Lets the wraithgrid command, and agents in your panes, list panes and chats, read them, send them messages, wait for them and open new ones. Allowing a tool stays with you, in the window. Only your user can connect; nothing listens on the network."),
                cx,
            )
            .child(switch(
                "cli",
                t!("Allow wraithgrid commands"),
                s.cli_access,
                |s, v| s.cli_access = v,
                cx,
            ))
            .child(hint_owned(
                format!("wraithgrid list, read <pane or chat>, send <pane or chat> <text>, wait <pane or chat> --until idle, new, new --chat <text>, split <pane>, stop. {}", t!("Run wraithgrid help for details.")),
                cx,
            ))
            .into_any_element(),
            Hand::Computer => {
                let here = wraithgrid_computer::support::here();
                row(
                    t!("Computer use"),
                    t!("Agents in chats can ask to see and control another app on this computer: read its window, click, type and scroll. You allow each app by name, for one chat; access ends with the chat or a switch of account. Password managers, system settings, permission prompts, terminals, browsers and Wraithgrid itself are never allowed. A sign shows on the screen meanwhile, moving the mouse or typing interrupts it, and Ctrl+Alt+Esc stops it."),
                    cx,
                )
                .when(here.is_ok() || s.computer_use, |d| {
                    d.child(switch(
                        "computer-use",
                        t!("Let agents ask to use other apps"),
                        s.computer_use,
                        |s, v| s.computer_use = v,
                        cx,
                    ))
                })
                .child(match here {
                    Ok(()) => hint(
                        t!("Works with apps that describe their elements (AT-SPI), as GTK apps do. Chats started from now on have it."),
                        cx,
                    ),
                    Err(why) => hint(why, cx),
                })
                .into_any_element()
            }
            Hand::Web => self.web_row(window, cx),
            Hand::Integrations => row(
                t!("Issue trackers"),
                t!("GitHub issues need nothing here: they are read through gh. Linear and Jira need a token you make there. It goes to your system keyring, or where there is none, to a file only your user account can read. It is sent only to that tracker, never to Wraithgrid's server, and is left out of exported settings."),
                cx,
            )
            .child(self.integrations.clone())
            .into_any_element(),
            Hand::Bots => {
                self.bots.update(cx, |b, _| b.sync(&self.config));
                row(
                    t!("Messengers"),
                    t!("Write to a bot of your own, and a chat here works on it and answers there. Each conversation is one chat in the sidebar; when it is done, fails or waits for you, the bot says so, also when you went on with the chat here. This works while Wraithgrid runs, in the tray too. Messages, answers and files pass through the messenger's servers, where the company can read them: they are not end-to-end encrypted."),
                    cx,
                )
                .child(self.bots.clone())
                .into_any_element()
            }
            Hand::Machines => row(
                t!("Machines"),
                t!("Run a workspace's panes on another computer over ssh: right-click the workspace, then Run on. Its agents keep running there when you disconnect or quit. The other computer needs Wraithgrid installed (wraithgrid on PATH) and ssh with a key or agent."),
                cx,
            )
            .child(self.machines.clone())
            .into_any_element(),
        }
    }

    /// A range (`input type=range`) and its value.
    pub(super) fn slider_el(
        &self,
        state: Entity<gpui_kit::component::slider::SliderState>,
        label: &'static str,
        value: i64,
        off: bool,
    ) -> Div {
        div()
            .flex()
            .items_center()
            .gap(z(10.))
            .child(
                div()
                    .w(z(160.))
                    .child(Slider::new(&state).disabled(off).accessibility_label(label)),
            )
            .child(div().w(z(40.)).text_size(z(13.)).child(format!("{value}%")))
    }

    pub(super) fn pinned_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let pins = self.config.settings.pinned_folders.clone();
        let list = pins.iter().enumerate().map(|(i, p)| {
            let gone = p.clone();
            div()
                .min_h(z(30.))
                .flex()
                .items_center()
                .gap(z(8.))
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .font_family(crate::terminal::mono(cx))
                        .text_size(z(13.))
                        .child(p.clone()),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("unpin-{i}")))
                        .a11y_button(t!("Unpin {path}", path = p))
                        .size(z(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(crate::tokens::r2())
                        .cursor_pointer()
                        .child(crate::motion::glow(
                            None,
                            theme.foreground.opacity(0.06),
                            z(6.),
                        ))
                        .children(crate::icons::named("Close", z(13.), theme.muted_foreground))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let gone = gone.clone();
                            this.update(cx, move |s| s.pinned_folders.retain(|x| *x != gone))
                        })),
                )
        });
        let full = pins.len() >= PINS_MAX;
        set_row(
            t!("Pinned folders"),
            Some(t!("Shown first in the New chat folder picker.").into()),
            false,
            true,
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(z(6.))
                .children(list)
                .child(div().child(
                    small_button("pin-folder", t!("Pin a folder…"), !full, cx).when(!full, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| this.pin_folder(window, cx)))
                    }),
                )),
            cx,
        )
    }

    pub(super) fn pin_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let home = home_dir().to_string_lossy().into_owned();
            let dir = contract_home(&path.to_string_lossy(), &home);
            let _ = this.update(cx, |this, cx| {
                this.update(cx, move |s| {
                    if !s.pinned_folders.contains(&dir) && s.pinned_folders.len() < PINS_MAX {
                        s.pinned_folders.push(dir.clone());
                    }
                })
            });
        })
        .detach();
    }

    // ---- Data and storage ------------------------------------------------------------------

    pub(super) fn export(&mut self, cx: &mut Context<Self>) {
        let text = logic::export_settings(&self.config.settings);
        let pick = cx.prompt_for_new_path(&home_dir(), Some("wraithgrid-settings.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = pick.await else {
                return;
            };
            let note = match std::fs::write(&path, text) {
                Ok(()) => t!("Saved.").to_string(),
                Err(e) => t!("Could not save it: {e}", e = e),
            };
            let _ = this.update(cx, |this, cx| {
                this.export_note = Some(note);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let text = match std::fs::metadata(&path) {
                Ok(m) if m.len() > BACKUP_MAX => {
                    Err(t!("That file is too large to be a settings backup.").to_string())
                }
                _ => {
                    std::fs::read_to_string(&path).map_err(|e| t!("Could not read it: {e}", e = e))
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let result =
                    text.and_then(|t| logic::import_settings(&t, &this.config.settings).map(|_| t));
                match result {
                    Ok(t) => {
                        this.patch(cx, move |c| {
                            if let Ok(next) = logic::import_settings(&t, &c.settings) {
                                c.settings = next;
                            }
                        });
                        this.reload_fields(window, cx);
                        this.import_note = Some(t!("Imported.").into());
                    }
                    Err(e) => this.import_note = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// What "Copy details" puts on the clipboard.
fn system_details() -> String {
    format!(
        "Wraithgrid {}\n{} {}",
        crate::runtime::APP_VERSION,
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}
