//! The message box's rules that aren't drawing, so they can be tested: where a pop-up anchored to
//! the box opens (#260), the model picker's family tabs (2.16 `lib/model-groups.ts`), whether a
//! message sent while a turn runs waits for its end (`lib/chat-queue.ts`), and the folder and
//! branch the box shows at its width (`parts.css` `.cc-folder`).

use crate::thread::{ChatItem, ItemLevel};
use crate::types::ChatModel;

// --- Pop-ups over or under the box (#260) ---

/// The least height a pop-up is given when it has to be cut down: about three rows.
pub const POPUP_MIN_H: f32 = 120.;

/// Where a pop-up anchored to the message box opens, and how tall it may grow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupPlace {
    /// Under the box (a drop-down) instead of over it.
    pub below: bool,
    /// Its height cap; the list scrolls past it.
    pub max_h: f32,
}

/// Picks a side for a pop-up that needs about `want` px and is never taller than `most`, given
/// the room over and under the box inside the pane (already less the gap and margin). Over the
/// box while `want` fits there (a running chat, the box at the bottom); else on the side with
/// more room. Either way it is capped to that side's room (at least [`POPUP_MIN_H`]) and to
/// `most`; the list scrolls past it. Unknown room (0 / 0, before the first layout) keeps it
/// over the box at `most`.
pub fn place_popup(above: f32, below: f32, want: f32, most: f32) -> PopupPlace {
    let (above, below) = (above.max(0.), below.max(0.));
    if above == 0. && below == 0. {
        return PopupPlace {
            below: false,
            max_h: most,
        };
    }
    let down = above < want.min(most) && below > above;
    let room = if down { below } else { above };
    PopupPlace {
        below: down,
        max_h: most.min(room.max(POPUP_MIN_H)),
    }
}

// --- Model family tabs (#160) ---

/// Fewer models than this stay one list.
pub const MODEL_TABS_MIN: usize = 9;
const FAMILIES_MAX: usize = 6;

/// A tab of the model picker: "Latest", a family ("Opus"), or "Other".
#[derive(Debug, Clone, PartialEq)]
pub struct ModelTab {
    pub id: String,
    pub label: String,
    pub models: Vec<ChatModel>,
}

/// `Opus` of `Opus 5.5`; None for the CLI's default entry or a one-word label.
pub fn model_family(m: &ChatModel) -> Option<String> {
    if m.value == "default" {
        return None;
    }
    let mut words = m.label.split_whitespace();
    let first = words.next()?;
    words.next().map(|_| first.to_string())
}

/// Latest (the default entry, then each family's first model: the CLI lists newest first), then
/// one tab per family in the CLI's order, then Other; None when the list should stay flat.
pub fn model_tabs(models: &[ChatModel]) -> Option<Vec<ModelTab>> {
    if models.len() < MODEL_TABS_MIN {
        return None;
    }
    let mut families: Vec<(String, Vec<ChatModel>)> = Vec::new();
    let mut other = Vec::new();
    for m in models {
        match model_family(m) {
            Some(f) => match families.iter_mut().find(|(n, _)| *n == f) {
                Some((_, list)) => list.push(m.clone()),
                None => families.push((f, vec![m.clone()])),
            },
            None if m.value != "default" => other.push(m.clone()),
            None => {}
        }
    }
    if families.len() < 2 || families.len() > FAMILIES_MAX {
        return None;
    }
    let latest: Vec<ChatModel> = models
        .iter()
        .find(|m| m.value == "default")
        .cloned()
        .into_iter()
        .chain(families.iter().map(|(_, list)| list[0].clone()))
        .collect();
    let mut tabs = vec![ModelTab {
        id: "latest".into(),
        label: "Latest".into(),
        models: latest,
    }];
    tabs.extend(families.into_iter().map(|(f, list)| ModelTab {
        id: f.clone(),
        label: f,
        models: list,
    }));
    if !other.is_empty() {
        tabs.push(ModelTab {
            id: "other".into(),
            label: "Other".into(),
            models: other,
        });
    }
    Some(tabs)
}

/// The tab to open on: the first that has the chosen model (Latest when it's there).
pub fn tab_of(tabs: &[ModelTab], value: &str) -> String {
    tabs.iter()
        .find(|t| t.models.iter().any(|m| m.value == value))
        .or(tabs.first())
        .map(|t| t.id.clone())
        .unwrap_or_default()
}

// --- Message sent while it works (`whileWorking`) ---

/// Messages a chat keeps waiting; more go to the CLI straight away.
pub const QUEUE_MAX: usize = 20;

/// CLIs that take a message into a running turn: claude reads it before its next step, codex
/// steers the turn. Others would start another turn after it, so their messages wait.
const STEERS: [&str; 2] = ["claude", "codex"];

/// Whether a message sent now waits for the running turn to end (`mode`: `steer` or `queue`).
pub fn waits_its_turn(mode: &str, cli: &str, busy: bool, waiting: usize) -> bool {
    if !busy || waiting >= QUEUE_MAX {
        return false;
    }
    mode == "queue" || !joins_turn(cli)
}

/// Whether a message sent while `cli` works joins the running turn; for the others Send now has
/// to wait: a Stop would lose the message.
pub fn joins_turn(cli: &str) -> bool {
    STEERS.contains(&cli)
}

/// A turn that failed (a limit, a crash) leaves the waiting messages to the user: sending on
/// would fail too.
pub fn turn_failed(items: &[ChatItem]) -> bool {
    for it in items.iter().rev() {
        match it {
            ChatItem::Turn { error, .. } => return error.is_some(),
            ChatItem::User { .. } => return false,
            // Refused before it was a turn (codex's `turn/start`): only an error says so.
            ChatItem::Notice {
                level: ItemLevel::Error,
                ..
            } => return true,
            _ => {}
        }
    }
    false
}

// --- Folder and branch under the box (`.cc-folder`) ---

/// What the box's row shows of (folder, branch) at the box's width: both; only the branch at
/// 760px or less (when there is one); neither at 640px or less. Unknown width (0) shows both.
pub fn folder_parts(box_w: f32, has_branch: bool) -> (bool, bool) {
    if box_w > 0. && box_w <= 640. {
        return (false, false);
    }
    let narrow = box_w > 0. && box_w <= 760.;
    (!(narrow && has_branch), has_branch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(value: &str, label: &str) -> ChatModel {
        ChatModel {
            value: value.into(),
            label: label.into(),
            description: String::new(),
            efforts: vec![],
            auto_mode: false,
        }
    }

    #[test]
    fn a_popup_opens_over_the_box_while_it_fits() {
        // A running chat: the box at the bottom, lots of room above.
        assert_eq!(
            place_popup(600., 10., 300., 340.),
            PopupPlace {
                below: false,
                max_h: 340.
            }
        );
        // Exactly enough; a short list in a short room still opens upwards.
        assert!(!place_popup(340., 900., 340., 340.).below);
        assert_eq!(
            place_popup(150., 900., 120., 340.),
            PopupPlace {
                below: false,
                max_h: 150.
            }
        );
    }

    #[test]
    fn a_popup_drops_down_when_there_is_more_room_under_the_box() {
        // A new chat: the box near the top of the pane (#260).
        let p = place_popup(90., 500., 300., 340.);
        assert!(p.below);
        assert_eq!(p.max_h, 340.);
        // Less room under than it may take: capped to it.
        let p = place_popup(90., 200., 300., 340.);
        assert!(p.below);
        assert_eq!(p.max_h, 200.);
    }

    #[test]
    fn a_popup_is_cut_to_the_room_over_the_box_when_that_side_is_bigger() {
        let p = place_popup(250., 100., 300., 340.);
        assert!(!p.below);
        assert_eq!(p.max_h, 250.);
        // Never under about three rows, nor over its own cap.
        assert_eq!(place_popup(60., 40., 300., 340.).max_h, POPUP_MIN_H);
        assert_eq!(place_popup(60., 40., 300., 90.).max_h, 90.);
    }

    #[test]
    fn a_popup_before_the_first_layout_stays_over_the_box() {
        assert_eq!(
            place_popup(0., 0., 200., 300.),
            PopupPlace {
                below: false,
                max_h: 300.
            }
        );
        assert!(!place_popup(-5., 0., 100., 300.).below);
    }

    #[test]
    fn a_short_model_list_stays_flat() {
        let few: Vec<ChatModel> = (0..8).map(|i| m(&format!("o{i}"), "Opus 5")).collect();
        assert!(model_tabs(&few).is_none());
        // One family only: flat too.
        let one: Vec<ChatModel> = (0..10).map(|i| m(&format!("o{i}"), "Opus 5")).collect();
        assert!(model_tabs(&one).is_none());
    }

    #[test]
    fn a_long_model_list_splits_into_latest_and_families() {
        let mut list = vec![m("default", "Default (recommended)")];
        list.extend((0..4).map(|i| m(&format!("opus-{i}"), &format!("Opus 5.{i}"))));
        list.extend((0..3).map(|i| m(&format!("sonnet-{i}"), &format!("Sonnet 5.{i}"))));
        list.push(m("haiku", "Haiku 5"));
        list.push(m("custom", "custom"));
        let tabs = model_tabs(&list).expect("tabs");
        let ids: Vec<&str> = tabs.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["latest", "Opus", "Sonnet", "Haiku", "other"]);
        let latest: Vec<&str> = tabs[0].models.iter().map(|m| m.value.as_str()).collect();
        assert_eq!(latest, ["default", "opus-0", "sonnet-0", "haiku"]);
        assert_eq!(tabs[1].models.len(), 4);
        assert_eq!(tab_of(&tabs, "opus-2"), "Opus");
        assert_eq!(tab_of(&tabs, "opus-0"), "latest");
        assert_eq!(tab_of(&tabs, "gone"), "latest");
    }

    #[test]
    fn too_many_families_stay_flat() {
        let list: Vec<ChatModel> = (0..9)
            .map(|i| m(&format!("v{i}"), &format!("Fam{i} 1")))
            .collect();
        assert!(model_tabs(&list).is_none());
    }

    #[test]
    fn a_message_waits_only_where_it_cannot_join_the_turn() {
        assert!(!waits_its_turn("steer", "claude", true, 0));
        assert!(!waits_its_turn("steer", "codex", true, 0));
        assert!(waits_its_turn("steer", "agy", true, 0));
        assert!(waits_its_turn("queue", "claude", true, 3));
        // Idle: it goes now. A full queue: straight to the CLI.
        assert!(!waits_its_turn("queue", "claude", false, 0));
        assert!(!waits_its_turn("queue", "claude", true, QUEUE_MAX));
    }

    #[test]
    fn a_failed_turn_holds_the_queue() {
        let user = ChatItem::User {
            id: "u".into(),
            text: "hi".into(),
            images: 0,
            thumbs: None,
            at: None,
        };
        let turn = |error: Option<&str>| ChatItem::Turn {
            id: "t".into(),
            cost_usd: None,
            duration_ms: None,
            error: error.map(str::to_string),
        };
        assert!(!turn_failed(&[]));
        assert!(turn_failed(&[user.clone(), turn(Some("limit"))]));
        assert!(!turn_failed(&[user.clone(), turn(None)]));
        assert!(!turn_failed(&[turn(Some("old")), user.clone()]));
        let notice = |level| ChatItem::Notice {
            id: "n".into(),
            level,
            text: "refused".into(),
        };
        assert!(turn_failed(&[user.clone(), notice(ItemLevel::Error)]));
        assert!(!turn_failed(&[user.clone(), notice(ItemLevel::Info)]));
        // A turn that went on past an error and ended well didn't fail.
        assert!(!turn_failed(&[user, notice(ItemLevel::Error), turn(None)]));
    }

    #[test]
    fn folder_and_branch_hide_as_the_box_narrows() {
        assert_eq!(folder_parts(900., true), (true, true));
        assert_eq!(folder_parts(700., true), (false, true));
        assert_eq!(folder_parts(700., false), (true, false));
        assert_eq!(folder_parts(600., true), (false, false));
        assert_eq!(folder_parts(0., true), (true, true));
    }
}
