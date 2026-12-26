//! A session's model, effort and mode. Agents tell them in one of two ways (`configOptions`,
//! or the older `modes` and `models`); both become [`Pick`]s here. What the user wants is kept
//! beside what the agent has, and [`Settings::next`] gives the one request that brings them
//! closer.

use std::collections::{HashMap, HashSet};
use wraithgrid_i18n::t;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::json::{get, objects, s};
use crate::types::{is_valid_model, ChatEvent, ChatMode, ChatModel, NoticeLevel, CHAT_EFFORTS};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
enum Kind {
    Model,
    Effort,
    /// Copilot's own "approve everything".
    AllowAll,
    Mode,
}

/// The order they are set in: a model brings its own efforts, and the mode is last because the
/// other two decide what it may do.
const ORDER: [Kind; 4] = [Kind::Model, Kind::Effort, Kind::AllowAll, Kind::Mode];

/// How it is set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum Via {
    /// `session/set_config_option` with this id.
    Option(String),
    /// `session/set_model`, `session/set_mode`.
    Method,
}

/// One setting as the agent has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Pick {
    via: Via,
    current: String,
    /// Value, name, description.
    options: Vec<(String, String, String)>,
}

impl Pick {
    fn offers(&self, value: &str) -> bool {
        self.options.iter().any(|(v, ..)| v == value)
    }
}

/// A request that sets something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    kind: Kind,
    value: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Settings {
    picks: HashMap<Kind, Pick>,
    model: Option<String>,
    effort: Option<String>,
    mode: ChatModeOrDefault,
    /// The model the conversation opened with: what "Default" goes back to.
    first_model: Option<String>,
    /// Efforts by model, as told while it was the one in use.
    efforts: HashMap<String, Vec<String>>,
    /// Tried already, so a refusal isn't asked again and again.
    tried: HashSet<Kind>,
    waiting: bool,
    /// The CLI, for notices.
    #[serde(skip)]
    label: &'static str,
    /// The session is open: until then the agent tells how it starts, not what changed.
    opened: bool,
    notices: Vec<ChatEvent>,
}

/// [`ChatMode`] has no default of its own.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct ChatModeOrDefault(ChatMode);

impl Default for ChatModeOrDefault {
    fn default() -> Self {
        ChatModeOrDefault(ChatMode::Default)
    }
}

/// The model entry that means "leave it to the CLI".
const DEFAULT_MODEL: &str = "default";
/// opencode's effort that means "the model's own".
const DEFAULT_EFFORT: &str = "default";

/// An agent's mode by its plain name: Copilot's are URLs ending in `#plan`.
fn mode_name(id: &str) -> String {
    let name = id.rsplit(['#', '/']).next().unwrap_or(id);
    name.to_ascii_lowercase()
}

impl Settings {
    pub fn wanted(
        label: &'static str,
        model: Option<String>,
        effort: Option<String>,
        mode: Option<ChatMode>,
    ) -> Self {
        Settings {
            label,
            model: model.filter(|m| m != DEFAULT_MODEL),
            effort,
            mode: ChatModeOrDefault(match mode {
                Some(
                    m @ (ChatMode::AcceptEdits | ChatMode::Plan | ChatMode::BypassPermissions),
                ) => m,
                // Modes these CLIs don't have: the careful one.
                _ => ChatMode::Default,
            }),
            ..Settings::default()
        }
    }

    /// After reading them back: the name isn't saved.
    pub fn of_cli(&mut self, label: &'static str) {
        self.label = label;
    }

    pub fn mode(&self) -> ChatMode {
        self.mode.0
    }

    pub fn waiting(&self) -> bool {
        self.waiting
    }

    pub fn take_notices(&mut self) -> Vec<ChatEvent> {
        std::mem::take(&mut self.notices)
    }

    pub fn want_model(&mut self, model: &str) {
        self.model = if model == DEFAULT_MODEL {
            self.first_model.clone()
        } else {
            Some(model.into())
        };
        self.tried.clear();
    }

    pub fn want_mode(&mut self, mode: ChatMode) {
        self.mode = ChatModeOrDefault(mode);
        self.tried.clear();
    }

    /// The model in use, or about to be.
    pub fn model(&self) -> Option<String> {
        let pick = self.picks.get(&Kind::Model)?;
        let model = self.model.as_ref().filter(|m| pick.offers(m));
        Some(model.unwrap_or(&pick.current).clone()).filter(|m| !m.is_empty())
    }

    /// The answer to `session/new`, or to `session/load` (`resumed`): then it goes on as the
    /// conversation last had it, a model and an effort of the user's included.
    pub fn opened(&mut self, r: &Value, resumed: bool) {
        self.read(r);
        self.opened = true;
        if self.mode() == ChatMode::Plan && self.plan().is_none() {
            self.mode = ChatModeOrDefault(ChatMode::Default);
        }
        // What the CLI itself would choose isn't known where the user's choice is in force.
        if !(resumed && self.model.is_some()) {
            self.first_model = self.picks.get(&Kind::Model).map(|p| p.current.clone());
        }
        let own = |p: &Pick| p.offers(DEFAULT_EFFORT);
        if resumed && self.effort.is_none() && self.picks.get(&Kind::Effort).is_some_and(own) {
            self.effort = Some(DEFAULT_EFFORT.into());
        }
    }

    fn read(&mut self, r: &Value) {
        for (kind, key, list, id) in [
            (Kind::Model, "models", "availableModels", "modelId"),
            (Kind::Mode, "modes", "availableModes", "id"),
        ] {
            let m = get(r, key);
            if m.is_object() {
                let current = match kind {
                    Kind::Model => s(m, "currentModelId"),
                    _ => s(m, "currentModeId"),
                };
                self.picks.insert(
                    kind,
                    Pick {
                        via: Via::Method,
                        current: current.into(),
                        options: options_of(objects(m, list), id),
                    },
                );
            }
        }
        let options = objects(r, "configOptions");
        if !options.is_empty() {
            // Told as a whole: a model without efforts has none here.
            self.picks.remove(&Kind::Effort);
        }
        for o in options {
            let kind = match (s(o, "category"), s(o, "id")) {
                ("model", _) => Kind::Model,
                ("thought_level", _) => Kind::Effort,
                ("mode", _) => Kind::Mode,
                (_, "allow_all") => Kind::AllowAll,
                _ => continue,
            };
            // They may come in groups.
            let options: Vec<&Value> = objects(o, "options")
                .into_iter()
                .flat_map(|x| match get(x, "options") {
                    Value::Array(_) => objects(x, "options"),
                    _ => vec![x],
                })
                .collect();
            // An on/off switch for thinking is told as a thought level too.
            if kind == Kind::Effort
                && !options
                    .iter()
                    .any(|x| CHAT_EFFORTS.contains(&s(x, "value")))
            {
                continue;
            }
            self.picks.insert(
                kind,
                Pick {
                    via: Via::Option(s(o, "id").into()),
                    current: s(o, "currentValue").into(),
                    options: options_of(options, "value"),
                },
            );
        }
        if let Some(model) = self.picks.get(&Kind::Model).map(|p| p.current.clone()) {
            let efforts = self.picks.get(&Kind::Effort).map(|p| {
                CHAT_EFFORTS
                    .into_iter()
                    .filter(|e| p.offers(e))
                    .map(String::from)
                    .collect()
            });
            self.efforts.insert(model, efforts.unwrap_or_default());
        }
    }

    /// The agent changed something itself, or by a command of the user's (`/plan`): the mode
    /// the chat is in now, when that changed.
    pub fn told(&mut self, u: &Value) -> Option<ChatEvent> {
        let before = self.permissions();
        if get(u, "currentModeId").is_string() {
            if let Some(p) = self.picks.get_mut(&Kind::Mode) {
                p.current = s(u, "currentModeId").into();
            }
        }
        self.read(u);
        let now = self.permissions();
        if now == before || self.waiting || !self.opened {
            return None;
        }
        let mode = if now.1 {
            ChatMode::BypassPermissions
        } else {
            match now.0.as_str() {
                "plan" => ChatMode::Plan,
                "autopilot" | "yolo" => ChatMode::BypassPermissions,
                "autoedit" => ChatMode::AcceptEdits,
                // Out of one of those; "Accept edits" and "Full access" are ours, not its.
                _ if before.1 || self.mode() == ChatMode::Plan => ChatMode::Default,
                _ => return None,
            }
        };
        if mode == self.mode() {
            return None;
        }
        self.want_mode(mode);
        // It is there already: nothing to ask for.
        self.tried.extend([Kind::Mode, Kind::AllowAll]);
        Some(ChatEvent::Mode { mode })
    }

    /// The agent's own mode, and whether it approves everything.
    fn permissions(&self) -> (String, bool) {
        let current = |k| self.picks.get(&k).map_or("", |p| p.current.as_str());
        (
            mode_name(current(Kind::Mode)),
            current(Kind::AllowAll) == "on",
        )
    }

    fn plan(&self) -> Option<&str> {
        let pick = self.picks.get(&Kind::Mode)?;
        let mut ids = pick.options.iter().map(|(v, ..)| v.as_str());
        ids.find(|v| mode_name(v) == "plan")
    }

    pub fn modes(&self) -> Vec<ChatMode> {
        let mut modes = vec![ChatMode::Default, ChatMode::AcceptEdits];
        if self.plan().is_some() {
            modes.push(ChatMode::Plan);
        }
        modes.push(ChatMode::BypassPermissions);
        modes
    }

    /// The models for the picker, "Default" first.
    pub fn models(&self) -> Vec<ChatModel> {
        let Some(pick) = self.picks.get(&Kind::Model) else {
            return Vec::new();
        };
        let efforts = |v: &str| self.efforts.get(v).cloned().unwrap_or_default();
        let mut out: Vec<ChatModel> = pick
            .options
            .iter()
            .filter(|(v, ..)| is_valid_model(v))
            .map(|(value, label, description)| ChatModel {
                value: value.clone(),
                label: label.clone(),
                description: if description == label {
                    ""
                } else {
                    description
                }
                .into(),
                efforts: efforts(value),
                auto_mode: false,
            })
            .collect();
        let Some(first) = self.first_model.as_deref() else {
            return out;
        };
        if out.is_empty() || pick.offers(DEFAULT_MODEL) {
            return out;
        }
        let name = pick.options.iter().find(|(v, ..)| v == first);
        out.insert(
            0,
            ChatModel {
                value: DEFAULT_MODEL.into(),
                label: "Default".into(),
                description: name.map_or("", |(_, n, _)| n).into(),
                efforts: efforts(first),
                auto_mode: false,
            },
        );
        out
    }

    /// What `kind` should be, when that differs from what it is.
    fn target(&mut self, kind: Kind) -> Option<String> {
        let pick = self.picks.get(&kind)?;
        let want = match kind {
            Kind::Model => {
                let want = self.model.clone()?;
                if !pick.offers(&want) {
                    self.model = None;
                    self.notices.push(ChatEvent::Notice {
                        level: NoticeLevel::Info,
                        text: t!(
                            "{cli} has no model {want}; using its own choice.",
                            cli = self.label,
                            want = want
                        ),
                    });
                    return None;
                }
                want
            }
            Kind::Effort => self.effort.clone()?,
            // With it on nothing is asked, whatever the chat's mode says.
            Kind::AllowAll if self.mode() == ChatMode::BypassPermissions => return None,
            Kind::AllowAll => "off".into(),
            Kind::Mode if self.mode() == ChatMode::Plan => self.plan()?.into(),
            Kind::Mode => {
                let eager = ["plan", "ask", "autoedit", "yolo", "autopilot"];
                if !eager.contains(&mode_name(&pick.current).as_str()) {
                    return None;
                }
                let mut plain = ["default", "agent", "build"].into_iter();
                plain.find_map(|n| {
                    let mut ids = pick.options.iter().map(|(v, ..)| v);
                    ids.find(|v| mode_name(v) == n).cloned()
                })?
            }
        };
        (want != pick.current && pick.offers(&want)).then_some(want)
    }

    /// The next request, less its session id. Each setting is tried once until the user
    /// changes something.
    pub fn next(&mut self) -> Option<(Change, &'static str, Value)> {
        for kind in ORDER {
            if self.tried.contains(&kind) {
                continue;
            }
            let Some(value) = self.target(kind) else {
                continue;
            };
            self.tried.insert(kind);
            self.waiting = true;
            let (method, params) = match (&self.picks.get(&kind)?.via, kind) {
                (Via::Option(id), _) => (
                    "session/set_config_option",
                    json!({ "configId": id, "value": value }),
                ),
                (_, Kind::Model) => ("session/set_model", json!({ "modelId": value })),
                _ => ("session/set_mode", json!({ "modeId": value })),
            };
            return Some((Change { kind, value }, method, params));
        }
        None
    }

    /// The answer to [`Settings::next`]'s request; `failed` is why it was refused.
    pub fn answered(
        &mut self,
        change: Change,
        r: &Value,
        failed: Option<String>,
    ) -> Vec<ChatEvent> {
        self.waiting = false;
        let Some(why) = failed else {
            if let Some(p) = self.picks.get_mut(&change.kind) {
                p.current = change.value;
            }
            // Its word on all of them, where it gives it.
            self.read(r);
            return Vec::new();
        };
        let what = match change.kind {
            Kind::Model => "model",
            Kind::Effort => "effort",
            _ => "mode",
        };
        let mut out = vec![ChatEvent::Notice {
            level: NoticeLevel::Error,
            text: t!("Couldn't change {what}: {why}", what = what, why = why),
        }];
        match change.kind {
            Kind::Model => self.model = None,
            Kind::Effort => self.effort = None,
            Kind::Mode | Kind::AllowAll => {
                // What is in force, not what was asked for.
                let (name, all) = self.permissions();
                let mode = match name.as_str() {
                    _ if all => ChatMode::BypassPermissions,
                    "plan" => ChatMode::Plan,
                    "autopilot" | "yolo" => ChatMode::BypassPermissions,
                    "autoedit" => ChatMode::AcceptEdits,
                    _ if self.mode() == ChatMode::Plan => ChatMode::Default,
                    _ => self.mode(),
                };
                self.mode = ChatModeOrDefault(mode);
                out.push(ChatEvent::Mode { mode });
            }
        }
        out
    }
}

fn options_of(list: Vec<&Value>, id: &str) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    for o in list {
        let (value, name) = (s(o, id), s(o, "name"));
        if !value.is_empty() && !out.iter().any(|(v, ..)| v == value) {
            let name = if name.is_empty() { value } else { name };
            out.push((value.into(), name.into(), s(o, "description").into()));
        }
    }
    out
}
