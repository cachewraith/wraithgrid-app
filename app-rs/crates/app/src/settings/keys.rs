//! Settings → Keyboard (`KeymapRows.tsx`): every command of the keymap in groups, with its
//! own search. A row's keys are a button that records the next chord (Esc cancels, Backspace
//! leaves it without a key), a `when` pick, and Reset when it differs from the default. The
//! rules are the core keymap's (`binding_problem`).

use gpui_kit::component::input::Input;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::logic::{
    fixed_rows, matches, setting_for, shortcut_group, when_label, SHORTCUT_GROUPS, SHORTCUT_ORDER,
    WHENS,
};
use super::{faint, fill, ghost_button, hair, z, PickSize, SettingsView};
use crate::keymap::{entries, MAC};
use wraithgrid_core::shortcuts::{
    binding_from_press, binding_hint, binding_keys, binding_problem, default_entry,
    label as shortcut_label, Entry, Press,
};
use wraithgrid_core::types::ShortcutId;

impl SettingsView {
    pub(super) fn keymap(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let saved = self.config.settings.shortcuts.clone();
        let map = entries(&saved);
        let q = self.key_search.read(cx).value().trim().to_string();
        let hit = |texts: &[&str]| q.is_empty() || matches(&q, &texts.join(" "));
        let fixed = fixed_rows(MAC);
        let (fill, hair, fa) = (fill(cx), hair(cx), faint(cx));
        let mut groups: Vec<AnyElement> = vec![];
        for group in SHORTCUT_GROUPS {
            let ids: Vec<(ShortcutId, Entry)> = SHORTCUT_ORDER
                .iter()
                .filter(|id| shortcut_group(**id) == *group)
                .filter_map(|id| map.iter().find(|(i, _)| i == id).cloned())
                .filter(|(id, e)| {
                    let keys = e
                        .chord
                        .as_ref()
                        .map(|c| binding_hint(c, MAC))
                        .unwrap_or_default();
                    hit(&[shortcut_label(*id), group, &keys, when_label(e.when)])
                })
                .collect();
            let fixed: Vec<_> = fixed
                .iter()
                .filter(|(label, g, keys)| g == group && hit(&[label, g, &keys.join(" ")]))
                .collect();
            if ids.is_empty() && fixed.is_empty() {
                continue;
            }
            let mut rows: Vec<AnyElement> = vec![];
            for (id, entry) in ids {
                let id_s = id.as_str();
                let label = shortcut_label(id);
                let rec = self.recording == Some(id);
                let changed = saved.iter().any(|(s, _)| *s == id);
                let error = self
                    .shortcut_error
                    .as_ref()
                    .filter(|(e, _)| *e == id)
                    .map(|(_, m)| m.clone());
                let keys: AnyElement = if rec {
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Press the new keys…")
                        .into_any_element()
                } else if let Some(c) = &entry.chord {
                    crate::shortcuts_sheet::key_caps(&binding_keys(c, MAC), cx).into_any_element()
                } else {
                    div()
                        .text_size(z(12.))
                        .text_color(fa)
                        .child("None")
                        .into_any_element()
                };
                let hint_text = entry
                    .chord
                    .as_ref()
                    .map(|c| binding_hint(c, MAC))
                    .unwrap_or_else(|| "None".into());
                let chord = entry.chord.clone();
                // `.km-row .ui-select`: the column's width, 28px, 12.5px.
                let when_pick = self.select_sized(
                    format!("when-{id_s}"),
                    format!("Where {label} works"),
                    WHENS.iter().map(|w| when_label(*w).to_string()).collect(),
                    WHENS.iter().position(|w| *w == entry.when),
                    true,
                    PickSize::Fill { h: 28., text: 12.5 },
                    move |this, i, _, cx| {
                        let e = Entry {
                            chord: chord.clone(),
                            when: WHENS[i],
                        };
                        this.put_key(id, e, cx)
                    },
                    window,
                    cx,
                );
                rows.push(
                    div()
                        .border_t_1()
                        .border_color(hair)
                        .py(z(4.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .min_h(z(34.))
                                .flex()
                                .items_center()
                                .gap(z(12.))
                                .text_size(z(13.))
                                .child(div().flex_1().min_w(px(0.)).truncate().child(label))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("keys-{id_s}")))
                                        .role(Role::Button)
                                        .aria_label(format!(
                                            "Change shortcut: {label} ({})",
                                            if rec { "recording".to_string() } else { hint_text }
                                        ))
                                        .min_h(z(28.))
                                        .px(z(4.))
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .rounded(crate::tokens::r2())
                                        .cursor_pointer()
                                        .when(rec, |d| d.bg(fill))
                                        .child(crate::motion::glow(None, fill, crate::tokens::r2()))
                                        .tooltip(|window, cx| {
                                            crate::tooltip::tip(
                                                "Click, then press the new keys. Esc cancels, Backspace leaves it without a key.",
                                            )
                                            .build(window, cx)
                                        })
                                        .child(keys)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.shortcut_error = None;
                                            this.recording = if rec { None } else { Some(id) };
                                            window.focus(&this.focus, cx);
                                            cx.notify();
                                        })),
                                )
                                .child(div().w(z(150.)).flex_none().child(when_pick))
                                .child(
                                    div().w(z(64.)).flex().justify_end().when(changed, |d| {
                                        d.child(
                                            ghost_button(
                                                SharedString::from(format!("key-reset-{id_s}")),
                                                "Reset",
                                                cx,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.reset_key(id, cx)
                                            })),
                                        )
                                    }),
                                ),
                        )
                        .when_some(error, |d, e| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("key-err-{id_s}")))
                                    .role(Role::Alert)
                                    .aria_label(e.clone())
                                    .pb(z(4.))
                                    .text_xs()
                                    .text_color(theme.danger)
                                    .child(e),
                            )
                        })
                        .into_any_element(),
                );
            }
            for (label, _, keys) in fixed {
                rows.push(
                    div()
                        .border_t_1()
                        .border_color(hair)
                        .min_h(z(42.))
                        .py(z(4.))
                        .flex()
                        .items_center()
                        .gap(z(12.))
                        .text_size(z(13.))
                        .child(div().flex_1().min_w(px(0.)).truncate().child(*label))
                        .child(
                            div()
                                .px(z(4.))
                                .child(crate::shortcuts_sheet::key_caps(keys, cx)),
                        )
                        .child(
                            div()
                                .w(z(150.))
                                .px(z(10.))
                                .text_size(z(12.))
                                .text_color(theme.muted_foreground)
                                .child("Fixed"),
                        )
                        .child(div().w(z(64.)))
                        .into_any_element(),
                );
            }
            groups.push(
                div()
                    .id(SharedString::from(format!("km-{group}")))
                    .role(Role::Group)
                    .aria_label(*group)
                    .when(!groups.is_empty(), |d| d.mt(z(14.)))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .py(z(6.))
                            .text_size(z(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fa)
                            .child(*group),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }
        let changed = !saved.is_empty();
        let modname = if MAC { "⌘" } else { "Ctrl" };
        div()
            .py(z(16.))
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(z(6.))
                    .child(crate::page::soft(Input::new(&self.key_search).aria_label("Search shortcuts"), cx)),
            )
            .when(groups.is_empty(), |d| {
                d.child(
                    div()
                        .py(z(8.))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(format!("No command matches “{q}”.")),
                )
            })
            .children(groups)
            .child(
                div()
                    .mt(z(14.))
                    .pt(z(12.))
                    .border_t_1()
                    .border_color(hair)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(z(12.))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{modname} with Shift or Alt works everywhere; a plain {modname} chord only away from terminals. Function keys work alone."
                            )),
                    )
                    .child(
                        ghost_button("keys-reset-all", "Reset all", cx)
                            .when(!changed, |d| d.opacity(0.45))
                            .when(changed, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| this.reset_all_keys(cx)))
                            }),
                    ),
            )
            .into_any_element()
    }

    /// While recording, the next chord is the key; it never reaches the app or a pane.
    pub(super) fn record(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.recording else {
            return;
        };
        let k = &e.keystroke;
        let m = k.modifiers;
        let plain = !m.control && !m.platform && !m.alt && !m.shift;
        match k.key.as_str() {
            "tab" | "escape" => {
                self.recording = None;
                return cx.notify();
            }
            "backspace" if plain => {
                self.recording = None;
                let when = self.entry(id).when;
                self.put_key(id, Entry { chord: None, when }, cx);
                return cx.notify();
            }
            _ => {}
        }
        let press = Press {
            key: &k.key,
            ctrl: m.control,
            shift: m.shift,
            alt: m.alt,
            meta: m.platform,
        };
        let Some(b) = binding_from_press(press, MAC) else {
            return;
        };
        self.recording = None;
        let when = self.entry(id).when;
        self.put_key(
            id,
            Entry {
                chord: Some(b),
                when,
            },
            cx,
        );
        cx.notify();
    }

    fn entry(&self, id: ShortcutId) -> Entry {
        entries(&self.config.settings.shortcuts)
            .into_iter()
            .find(|(i, _)| *i == id)
            .map_or_else(|| default_entry(id), |(_, e)| e)
    }

    /// Saves `entry` for `id` when the rules allow it; else says why on its row (`put`).
    fn put_key(&mut self, id: ShortcutId, entry: Entry, cx: &mut Context<Self>) {
        let all = entries(&self.config.settings.shortcuts);
        let problem = entry
            .chord
            .as_ref()
            .and_then(|c| binding_problem(c, id, entry.when, &all, MAC));
        self.shortcut_error = problem.clone().map(|p| (id, p));
        if problem.is_some() {
            return cx.notify();
        }
        let value = setting_for(id, &entry, MAC);
        self.update(cx, move |s| {
            s.shortcuts.retain(|(i, _)| *i != id);
            if let Some(v) = value.clone() {
                s.shortcuts.push((id, v));
            }
        });
    }

    /// Back to the default, unless its keys went to another command meanwhile.
    fn reset_key(&mut self, id: ShortcutId, cx: &mut Context<Self>) {
        let d = default_entry(id);
        let all = entries(&self.config.settings.shortcuts);
        let problem = d
            .chord
            .as_ref()
            .and_then(|c| binding_problem(c, id, d.when, &all, MAC));
        if let Some(p) = problem {
            self.shortcut_error = Some((id, format!("{p} Change that one first.")));
            return cx.notify();
        }
        self.shortcut_error = None;
        self.update(cx, move |s| s.shortcuts.retain(|(i, _)| *i != id));
    }

    fn reset_all_keys(&mut self, cx: &mut Context<Self>) {
        self.shortcut_error = None;
        self.recording = None;
        self.update(cx, |s| s.shortcuts.clear());
    }
}
