//! A proposed plan (claude's ExitPlanMode) as a card rather than a tool line (`PlanCard.tsx`,
//! `lib/chat-plan.ts`): its markdown in a hairline box, folded to its first lines when long,
//! with Copy and Save; approving it is the approval bar over the box (Approve / Keep planning).

use crate::tokens::cpx;
use gpui_kit::component::text::TextView;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_chat::present::{tool_state, ToolState};
use wraithgrid_chat::{ToolItem, ToolPreview};
use wraithgrid_i18n::t;

use super::cards::CardHost as _;
use super::ChatView;
use crate::a11y::A11y as _;

/// Lines of a plan shown before "Show full plan"; a plan only a little longer shows whole.
pub const PLAN_LINES: usize = 12;
const PLAN_FOLD_AT: usize = PLAN_LINES + 4;

pub fn is_plan_tool(name: &str) -> bool {
    super::steps::is_plan_tool(name)
}

/// The `"plan"` string of tool input JSON, even when the JSON was clipped (older views kept
/// the input as JSON, cut at 4000 characters).
fn plan_from_json(text: &str) -> Option<String> {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(text) {
        return v.get("plan")?.as_str().map(String::from);
    }
    let at = text.find("\"plan\"")?;
    let rest = text[at + 6..].trim_start().strip_prefix(':')?.trim_start();
    let body = rest.strip_prefix('"')?;
    // Up to the closing quote, or the end of what is there.
    let mut end = body.len();
    let mut escaped = false;
    for (i, c) in body.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => {
                end = i;
                break;
            }
            _ => {}
        }
    }
    let mut s = &body[..end];
    // The clip note, and an escape cut in half.
    if let Some(i) = s.rfind("\n… (") {
        s = &s[..i];
    }
    for _ in 0..6 {
        if let Ok(v) = serde_json::from_str::<String>(&format!("\"{s}\"")) {
            return Some(v);
        }
        s = &s[..s.char_indices().last()?.0];
    }
    None
}

/// The plan's markdown when the step is a proposed plan; None for any other tool.
pub fn plan_of(t: &ToolItem) -> Option<String> {
    if !is_plan_tool(&t.name) {
        return None;
    }
    let text = match &t.preview {
        Some(ToolPreview::Code { text }) => text.as_str(),
        _ => "",
    };
    // The adapters send the markdown itself; views saved before sent the input as JSON.
    let plan = if text.trim_start().starts_with('{') {
        plan_from_json(text).unwrap_or_else(|| text.to_string())
    } else {
        text.to_string()
    };
    if !plan.trim().is_empty() {
        Some(plan)
    } else if !t.subtitle.trim().is_empty() {
        Some(t.subtitle.clone())
    } else {
        None
    }
}

/// Long enough to fold to its first lines.
pub fn plan_is_long(plan: &str) -> bool {
    plan.split('\n').count() > PLAN_FOLD_AT || plan.chars().count() > PLAN_FOLD_AT * 100
}

/// `plan-<chat title>.md`; `plan.md` when the title leaves nothing.
pub fn plan_file_name(title: &str) -> String {
    let slug = wraithgrid_core::paths::slugify(title).replace('_', "-");
    let mut out = String::new();
    for c in slug.chars() {
        if !(c == '-' && out.ends_with('-')) {
            out.push(c);
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "plan.md".into()
    } else {
        format!("plan-{out}.md")
    }
}

/// What the card says beside its title, by the step's state.
fn plan_said(s: ToolState) -> &'static str {
    match s {
        ToolState::Waiting => t!("Waiting for approval"),
        ToolState::Denied => t!("Kept planning"),
        ToolState::Done => t!("Approved"),
        ToolState::Error => t!("Not approved"),
        _ => "",
    }
}

impl ChatView {
    /// The chat's title for the plan's file name: its first message's first words.
    pub(super) fn plan_title(&self) -> String {
        self.thread
            .items
            .iter()
            .find_map(|i| match i {
                wraithgrid_chat::ChatItem::User { text, .. } => Some(
                    wraithgrid_chat::compose::split_quotes(text)
                        .1
                        .split_whitespace()
                        .take(6)
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Save: the system's save dialog, then the plan written there.
    pub(super) fn save_plan(&mut self, plan: String, cx: &mut Context<Self>) {
        let name = plan_file_name(&self.plan_title());
        let dir = self.setup.cwd.clone();
        let pick = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = pick.await else {
                return;
            };
            if let Err(e) = std::fs::write(&path, plan) {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some(t!("Could not save the plan: {e}", e = e));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The plan card (`cplan`): "Proposed plan", its state, Copy and Save; the plan's markdown,
    /// folded to its first lines when long, with "Show full plan".
    pub(super) fn plan_card(
        &mut self,
        ix: usize,
        t: &ToolItem,
        plan: &str,
        live: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("plan:{}", t.id);
        let state = self.markdown(&id, plan, cx);
        self.mark_markdown(ix, 0, &id, &state, cx);
        let theme = cx.theme().clone();
        let st = tool_state(t, live);
        let said = plan_said(st);
        let long = plan_is_long(plan);
        let key = format!("planopen:{}", t.id);
        let open = self.x.cards.opened.contains(&key);
        let copied = self.x.cards.copied.as_deref() == Some(id.as_str());
        let (copy_text, save_text, copy_key) = (plan.to_string(), plan.to_string(), id.clone());
        let fa = crate::theme::faint(cx);
        // `.md-copy`: a 24px icon button, radius 6, `--fa`; hover `--hover`.
        let small = |eid: String, label: &'static str| {
            div()
                .id(SharedString::from(eid))
                .a11y_button(label)
                .size(cpx(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(crate::tokens::r2())
                .cursor_pointer()
                .child(crate::motion::glow(
                    None,
                    theme.secondary,
                    crate::tokens::r2(),
                ))
        };
        let head = div()
            .h(cpx(30.))
            .pl(cpx(12.))
            .pr(cpx(6.))
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            // `.cplan-h`: 11.5px `--fa`; the title `--mu` at 500.
            .text_size(cpx(12.))
            .text_color(fa)
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.muted_foreground)
                    .child(t!("Proposed plan")),
            )
            .when(!said.is_empty(), |d| {
                d.child(
                    div()
                        .when(st == ToolState::Waiting, |d| d.text_color(theme.warning))
                        .child(said),
                )
            })
            .child(div().flex_1())
            .child(
                small(format!("plan-copy-{}", t.id), t!("Copy plan"))
                    .tooltip(|window, cx| crate::tooltip::tip(t!("Copy plan")).build(window, cx))
                    // `.md-copy.done`: `IconCheck` in `--ok`, popping in.
                    .child(if copied {
                        crate::motion::pop_in(
                            super::ic::ic("Check", 14., theme.success),
                            SharedString::from(format!("plan-copied-{}", t.id)),
                            300,
                        )
                    } else {
                        super::ic::ic("Copy", 14., fa)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                        this.flash_copied(copy_key.clone(), cx);
                    })),
            )
            .child(
                // Markdown as before, or PDF or Word (#204).
                self.plan_save_button(
                    &t.id,
                    &save_text,
                    small(format!("plan-save-{}", t.id), t!("Save plan"))
                        .tooltip(|window, cx| {
                            crate::tooltip::tip(t!("Save as PDF, Word or .md")).build(window, cx)
                        })
                        .child(super::ic::ic("Import", 14., fa)),
                    cx,
                ),
            );
        let width = self.md_width(&format!("plan:{}", t.id));
        let w = width.get();
        let body = div()
            .relative()
            .pt(cpx(10.))
            .px(cpx(14.))
            .pb(cpx(4.))
            .child(
                div()
                    .relative()
                    .child(
                        super::ic::md(TextView::new(&state), plan, cx)
                            .selectable(true)
                            .code_block_actions(move |block, _, cx| {
                                super::transcript::code_copy(
                                    block.code(),
                                    block.lang(),
                                    None,
                                    w,
                                    cx,
                                )
                            }),
                    )
                    .child(super::transcript::measure_width(width)),
            )
            .when(long && !open, |d| {
                // About its first PLAN_LINES lines; the cut fades out rather than showing half.
                d.max_h(cpx(PLAN_LINES as f32 * super::prefs::chat_size(cx) * 1.6))
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(cpx(44.))
                            .bg(linear_gradient(
                                180.,
                                linear_color_stop(theme.background.opacity(0.), 0.),
                                linear_color_stop(theme.background, 1.),
                            )),
                    )
            });
        div()
            .id(SharedString::from(format!("cplan-{}", t.id)))
            .role(Role::Group)
            .aria_label(t!("Proposed plan"))
            .mt_1()
            .mb_3()
            .rounded(crate::tokens::r3())
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .text_size(cpx(super::prefs::chat_size(cx)))
            .line_height(relative(1.65))
            .flex()
            .flex_col()
            .child(head)
            .child(body)
            .when(long, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("plan-more-{}", t.id)))
                        .role(Role::Button)
                        .aria_expanded(open)
                        .px(cpx(14.))
                        .py(cpx(6.))
                        .border_t_1()
                        .border_color(theme.border)
                        .text_size(cpx(12.))
                        .text_color(theme.muted_foreground)
                        .cursor_pointer()
                        .hover(|d| d.text_color(theme.foreground))
                        .child(if open {
                            t!("Show less")
                        } else {
                            t!("Show full plan")
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_opened(&key, cx);
                            this.list.remeasure_items(ix..ix + 1);
                        })),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // `gpui_kit::*` has a `test` of its own.
    use core::prelude::v1::test;
    use wraithgrid_chat::ToolKind;

    fn exit_plan(preview: &str) -> ToolItem {
        ToolItem {
            id: "p".into(),
            name: "ExitPlanMode".into(),
            tool_kind: ToolKind::Other,
            subtitle: "Plan".into(),
            preview: Some(ToolPreview::Code {
                text: preview.into(),
            }),
            output: None,
            is_error: false,
            approval: None,
            result: None,
            at: None,
            end_at: None,
        }
    }

    #[test]
    fn a_plan_is_its_markdown() {
        assert_eq!(
            plan_of(&exit_plan("# Do it\n1. a")).as_deref(),
            Some("# Do it\n1. a")
        );
        assert_eq!(
            plan_of(&exit_plan(r###"{"plan":"## Fix\n- one"}"###)).as_deref(),
            Some("## Fix\n- one")
        );
        // Clipped JSON from an older view: what is there.
        assert_eq!(
            plan_of(&exit_plan(
                "{\"plan\":\"## Fix\\n- on\n… (300 more characters)"
            ))
            .as_deref(),
            Some("## Fix\n- on")
        );
        assert_eq!(plan_of(&exit_plan("")).as_deref(), Some("Plan"));
        let mut other = exit_plan("x");
        other.name = "Bash".into();
        assert!(plan_of(&other).is_none());
        assert!(is_plan_tool("exit plan mode") || is_plan_tool("ExitPlanMode"));
    }

    #[test]
    fn long_plans_fold_and_files_are_named() {
        // Lines as split: sixteen fit, seventeen fold.
        assert!(!plan_is_long(&"line\n".repeat(15)));
        assert!(plan_is_long(&"line\n".repeat(16)));
        assert_eq!(
            plan_file_name("Fix the N+1 in orders"),
            "plan-fix-the-n-1-in-orders.md"
        );
        assert_eq!(plan_file_name("  "), "plan.md");
    }
}
