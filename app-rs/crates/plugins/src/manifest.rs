//! `wraithgrid-plugin.json`: who a plugin is, what it adds and what it asks for. It is read
//! before any of its code: commands, settings and permissions are known without running it.
//! Fields this version doesn't know are left alone, so a later minor version can add some.

use serde::Deserialize;
use serde_json::Value;
use wraithgrid_themes::{parse_theme_file, ThemeFile};

use crate::permission::{Asks, Wanted};
use crate::text::{is_id, line, version};

pub const FILE: &str = "wraithgrid-plugin.json";
pub const MODULE: &str = "plugin.wasm";
/// The interface this app offers: `major.minor`. A minor version only adds.
pub const API: (u32, u32) = (1, 0);
pub const MANIFEST_MAX: usize = 256 * 1024;
const COMMANDS_MAX: usize = 20;
const FIELDS_MAX: usize = 30;
const THEMES_MAX: usize = 5;
pub const ID_MAX: usize = 40;

/// Things that happen in the window a plugin can be told about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Event {
    TurnFinished,
    ApprovalNeeded,
    ChatOpened,
    ChatClosed,
    ProjectChanged,
}

impl Event {
    pub const ALL: [Event; 5] = [
        Event::TurnFinished,
        Event::ApprovalNeeded,
        Event::ChatOpened,
        Event::ChatClosed,
        Event::ProjectChanged,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Event::TurnFinished => "turn.finished",
            Event::ApprovalNeeded => "approval.needed",
            Event::ChatOpened => "chat.opened",
            Event::ChatClosed => "chat.closed",
            Event::ProjectChanged => "project.changed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelInfo {
    pub title: String,
    pub icon: String,
}

/// One field of the plugin's own settings page.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub id: String,
    pub label: String,
    pub description: String,
    pub kind: FieldKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    Switch {
        default: bool,
    },
    /// Value and words of each option.
    Choice {
        options: Vec<(String, String)>,
        default: String,
    },
    Text {
        default: String,
    },
    Number {
        default: f64,
        min: f64,
        max: f64,
    },
    /// The plugin's own key for its own service: masked, and kept in a file of its own.
    Secret,
}

impl FieldKind {
    pub fn default_value(&self) -> Value {
        match self {
            FieldKind::Switch { default } => Value::Bool(*default),
            FieldKind::Choice { default, .. } | FieldKind::Text { default } => {
                Value::String(default.clone())
            }
            FieldKind::Number { default, .. } => serde_json::json!(default),
            FieldKind::Secret => Value::Null,
        }
    }

    /// The value as this field takes it; None when it doesn't fit.
    pub fn accept(&self, v: &Value) -> Option<Value> {
        match self {
            FieldKind::Switch { .. } => v.as_bool().map(Value::Bool),
            FieldKind::Choice { options, .. } => {
                let s = v.as_str()?;
                options.iter().any(|(o, _)| o == s).then(|| v.clone())
            }
            FieldKind::Text { .. } => {
                let s = v.as_str()?;
                (s.chars().count() <= 2000).then(|| v.clone())
            }
            FieldKind::Number { min, max, .. } => {
                let n = v.as_f64()?;
                (n >= *min && n <= *max).then(|| v.clone())
            }
            FieldKind::Secret => {
                let s = v.as_str()?;
                (s.len() <= 2048 && !s.chars().any(char::is_control)).then(|| v.clone())
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub version: String,
    pub api: (u32, u32),
    pub min_app: Option<String>,
    pub commands: Vec<Command>,
    pub panel: Option<PanelInfo>,
    pub settings: Vec<Field>,
    pub themes: Vec<ThemeFile>,
    pub events: Vec<Event>,
    pub asks: Asks,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Raw {
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    author: String,
    version: String,
    api: String,
    min_app_version: Option<String>,
    #[serde(default)]
    commands: Vec<RawCommand>,
    panel: Option<RawPanel>,
    #[serde(default)]
    settings: Vec<RawField>,
    #[serde(default)]
    themes: Vec<Value>,
    #[serde(default)]
    events: Vec<String>,
    #[serde(default)]
    permissions: Vec<Wanted>,
}

#[derive(Deserialize)]
struct RawCommand {
    id: String,
    title: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
struct RawPanel {
    title: String,
    #[serde(default)]
    icon: String,
}

#[derive(Deserialize)]
struct RawField {
    id: String,
    label: String,
    #[serde(default)]
    description: String,
    kind: String,
    #[serde(default)]
    options: Vec<RawOption>,
    default: Option<Value>,
    min: Option<f64>,
    max: Option<f64>,
}

#[derive(Deserialize)]
struct RawOption {
    value: String,
    label: String,
}

/// A text the app shows: it must be what it looks like, so one that has to be cleaned is
/// refused at the install.
fn shown(what: &str, s: &str, max: usize, needed: bool) -> Result<String, String> {
    if needed && s.trim().is_empty() {
        return Err(format!("{what} is empty."));
    }
    if line(s, max) != s.trim() {
        return Err(format!(
            "{what} is longer than {max} characters, or has characters that can't be shown."
        ));
    }
    Ok(s.trim().to_string())
}

fn once<T>(what: &str, all: &[T], id: impl Fn(&T) -> &str) -> Result<(), String> {
    for (i, a) in all.iter().enumerate() {
        if !is_id(id(a), ID_MAX) {
            return Err(format!(
                "{what} ids are lowercase letters, digits and “-”, {ID_MAX} at most."
            ));
        }
        if all[..i].iter().any(|b| id(b) == id(a)) {
            return Err(format!("Two {what}s have the id “{}”.", id(a)));
        }
    }
    Ok(())
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Manifest, String> {
        let m = Manifest::read(bytes).map_err(|e| format!("{FILE}: {e}"))?;
        Ok(m)
    }

    fn read(bytes: &[u8]) -> Result<Manifest, String> {
        if bytes.len() > MANIFEST_MAX {
            return Err("it is larger than 256 KB.".into());
        }
        let raw: Raw = serde_json::from_slice(bytes).map_err(|e| format!("{e}."))?;
        if !is_id(&raw.id, ID_MAX) {
            return Err(format!(
                "the id must be lowercase letters, digits and “-”, {ID_MAX} at most."
            ));
        }
        if version(&raw.version).is_none() {
            return Err("the version must be like 1.2.3.".into());
        }
        let api = raw
            .api
            .split_once('.')
            .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
            .ok_or("api must be like \"1.0\".")?;
        if (raw.min_app_version.as_deref()).is_some_and(|v| version(v).is_none()) {
            return Err("minAppVersion must be like 2.20.0.".into());
        }
        if raw.commands.len() > COMMANDS_MAX {
            return Err(format!("a plugin has {COMMANDS_MAX} commands at most."));
        }
        if raw.settings.len() > FIELDS_MAX {
            return Err(format!("a plugin has {FIELDS_MAX} settings at most."));
        }
        if raw.themes.len() > THEMES_MAX {
            return Err(format!("a plugin has {THEMES_MAX} themes at most."));
        }
        once("command", &raw.commands, |c| &c.id)?;
        once("setting", &raw.settings, |f| &f.id)?;
        let commands = raw
            .commands
            .iter()
            .map(|c| {
                Ok(Command {
                    id: c.id.clone(),
                    title: shown("A command's title", &c.title, 60, true)?,
                    description: shown("A command's description", &c.description, 160, false)?,
                })
            })
            .collect::<Result<_, String>>()?;
        let panel = raw
            .panel
            .map(|p| {
                Ok::<_, String>(PanelInfo {
                    title: shown("The panel's title", &p.title, 40, true)?,
                    icon: shown("The panel's icon", &p.icon, 40, false)?,
                })
            })
            .transpose()?;
        let mut events = Vec::new();
        for e in &raw.events {
            let known = Event::ALL.into_iter().find(|k| k.name() == e);
            let Some(k) = known else {
                return Err(format!(
                    "this version of Wraithgrid has no event “{}”.",
                    line(e, 40)
                ));
            };
            if !events.contains(&k) {
                events.push(k);
            }
        }
        let themes = (raw.themes.iter())
            .map(|t| {
                let t = parse_theme_file(t).map_err(|e| format!("a theme: {e}"))?;
                crate::themes::readable(&t)?;
                Ok(t)
            })
            .collect::<Result<_, String>>()?;
        Ok(Manifest {
            name: shown("The name", &raw.name, 40, true)?,
            description: shown("The description", &raw.description, 300, false)?,
            author: shown("The author", &raw.author, 60, true)?,
            id: raw.id,
            version: raw.version,
            api,
            min_app: raw.min_app_version,
            commands,
            panel,
            settings: raw.settings.iter().map(field).collect::<Result<_, _>>()?,
            themes,
            events,
            asks: Asks::parse(&raw.permissions)?,
        })
    }

    /// Why this app can't run it, if it can't.
    pub fn too_new_for(&self, app: &str) -> Option<String> {
        let (major, minor) = self.api;
        if major != API.0 || minor > API.1 {
            return Some(match &self.min_app {
                Some(v) => format!("Needs Wraithgrid {v}."),
                None if major < API.0 => "Made for an older Wraithgrid.".into(),
                None => "Needs a newer Wraithgrid.".into(),
            });
        }
        let need = self.min_app.as_deref().and_then(version)?;
        (version(app)? < need)
            .then(|| format!("Needs Wraithgrid {}.", self.min_app.as_ref().unwrap()))
    }

    pub fn field(&self, id: &str) -> Option<&Field> {
        self.settings.iter().find(|f| f.id == id)
    }
}

fn field(f: &RawField) -> Result<Field, String> {
    let bad = || format!("the default of the setting “{}” doesn't fit it.", f.id);
    let d = f.default.as_ref();
    let kind = match f.kind.as_str() {
        "switch" => FieldKind::Switch {
            default: d.map_or(Some(false), Value::as_bool).ok_or_else(bad)?,
        },
        "choice" => {
            if !(2..=20).contains(&f.options.len()) {
                return Err(format!("the setting “{}” needs 2 to 20 options.", f.id));
            }
            let options = f
                .options
                .iter()
                .map(|o| {
                    Ok((
                        shown("An option's value", &o.value, 60, false)?,
                        shown("An option's label", &o.label, 60, true)?,
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let default = match d {
                Some(v) => v.as_str().ok_or_else(bad)?.to_string(),
                None => options[0].0.clone(),
            };
            if !options.iter().any(|(v, _)| *v == default) {
                return Err(bad());
            }
            FieldKind::Choice { options, default }
        }
        "text" => FieldKind::Text {
            default: d
                .map_or(Some(""), Value::as_str)
                .filter(|s| s.chars().count() <= 2000)
                .ok_or_else(bad)?
                .to_string(),
        },
        "number" => {
            let (min, max) = (f.min.unwrap_or(-1e9), f.max.unwrap_or(1e9));
            let default = d.map_or(Some(min.max(0.).min(max)), Value::as_f64);
            let default = default.filter(|n| n.is_finite() && min <= max && *n >= min && *n <= max);
            FieldKind::Number {
                default: default.ok_or_else(bad)?,
                min,
                max,
            }
        }
        "secret" if d.is_none() => FieldKind::Secret,
        "secret" => return Err(bad()),
        other => {
            return Err(format!(
                "this version of Wraithgrid has no setting of the kind “{}”.",
                line(other, 40)
            ))
        }
    };
    Ok(Field {
        id: f.id.clone(),
        label: shown("A setting's label", &f.label, 80, true)?,
        description: shown("A setting's description", &f.description, 300, false)?,
        kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn base() -> Value {
        json!({ "id": "notes", "name": "Notes", "author": "Someone", "version": "1.0.0", "api": "1.0" })
    }

    fn with(key: &str, v: Value) -> Result<Manifest, String> {
        let mut m = base();
        m[key] = v;
        Manifest::parse(m.to_string().as_bytes())
    }

    #[test]
    fn a_small_manifest_is_enough() {
        let m = with("somethingNew", json!({ "x": 1 })).unwrap();
        assert!(m.asks.is_empty() && m.commands.is_empty() && m.panel.is_none());
        assert_eq!(m.too_new_for("2.19.0"), None);
    }

    #[test]
    fn what_is_wrong_is_said() {
        for (key, v, said) in [
            ("id", json!("../x"), "id must be"),
            ("version", json!("1"), "like 1.2.3"),
            ("name", json!("Wraith\u{202e}grid"), "can't be shown"),
            ("name", json!(""), "empty"),
            ("events", json!(["account.changed"]), "no event"),
            (
                "permissions",
                json!([{ "kind": "run.commands" }]),
                "doesn't know the permission",
            ),
            (
                "permissions",
                json!([{ "kind": "net", "hosts": ["*.com"] }]),
                "not a host",
            ),
            ("permissions", json!([{ "kind": "net" }]), "names no host"),
            (
                "commands",
                json!([{ "id": "a", "title": "A" }, { "id": "a", "title": "B" }]),
                "Two commands",
            ),
            (
                "settings",
                json!([{ "id": "k", "label": "K", "kind": "secret", "default": "x" }]),
                "doesn't fit",
            ),
            (
                "settings",
                json!([{ "id": "k", "label": "K", "kind": "number", "min": 1, "max": 5, "default": 9 }]),
                "doesn't fit",
            ),
        ] {
            let e = with(key, v).unwrap_err();
            assert!(e.contains(said), "{key}: {e}");
        }
    }

    #[test]
    fn a_plugin_for_a_later_app_says_so() {
        let mut m = with("api", json!("1.7")).unwrap();
        assert_eq!(
            m.too_new_for("2.19.0").as_deref(),
            Some("Needs a newer Wraithgrid.")
        );
        m.min_app = Some("2.30.0".into());
        assert_eq!(
            m.too_new_for("2.19.0").as_deref(),
            Some("Needs Wraithgrid 2.30.0.")
        );
        m.api = API;
        assert!(m.too_new_for("2.29.9").is_some() && m.too_new_for("2.30.0").is_none());
        m.api = (2, 0);
        assert!(m.too_new_for("9.0.0").is_some());
    }

    #[test]
    fn settings_take_only_what_fits() {
        let k = FieldKind::Number {
            default: 2.,
            min: 1.,
            max: 5.,
        };
        assert!(k.accept(&json!(3)).is_some() && k.accept(&json!(6)).is_none());
        let k = FieldKind::Choice {
            options: vec![("a".into(), "A".into())],
            default: "a".into(),
        };
        assert!(k.accept(&json!("a")).is_some() && k.accept(&json!("b")).is_none());
        assert!(FieldKind::Secret.accept(&json!("a\nb")).is_none());
    }
}
