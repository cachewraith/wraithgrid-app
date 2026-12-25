//! Settings → Git and worktrees → Drafts by an agent (#275): who writes commit messages and pull
//! request texts, with which model, and a note on the style.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use wraithgrid_core::draft::ACCOUNT_PREF;
use wraithgrid_i18n::t;

use super::pages::Hand;
use super::{set_row, z, Field, SettingsView};

impl SettingsView {
    pub(super) fn draft_row(
        &mut self,
        h: Hand,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match h {
            Hand::DraftAccount => {
                // Only accounts whose CLI can answer without its tools.
                let mut values = vec![String::new()];
                let mut labels = vec![t!("The chat\u{2019}s account").to_string()];
                for a in &self.config.accounts {
                    if wraithgrid_chat::one_off::supports(a.cli.as_str()) {
                        values.push(a.id.clone());
                        labels.push(format!("{} ({})", a.name, a.cli.spec().label));
                    }
                }
                let saved = self.pref(ACCOUNT_PREF);
                let saved = saved.as_str().unwrap_or("").to_string();
                if !values.contains(&saved) {
                    values.push(saved.clone());
                    labels.push(t!("An account that is gone").into());
                }
                let at = values.iter().position(|v| *v == saved);
                let pick = self.select(
                    "pick-draft-account",
                    t!("Written by"),
                    labels,
                    at,
                    true,
                    move |this, i, window, cx| {
                        if this.pref(ACCOUNT_PREF) == values[i].as_str() {
                            return;
                        }
                        this.set_pref(ACCOUNT_PREF, Value::from(values[i].clone()), cx);
                        // The last account's model isn't this one's.
                        this.set_field(Field::DraftModel, String::new(), window, cx);
                    },
                    window,
                    cx,
                );
                set_row(
                    t!("Written by"),
                    Some(t!("Write message and Write with agent in the Changes panel. Claude and Codex accounts.").into()),
                    false,
                    false,
                    pick,
                    cx,
                )
            }
            Hand::DraftModel => {
                // A model's name is one CLI's own, and the chat's account can be any.
                let own = self.pref(ACCOUNT_PREF).as_str().unwrap_or("").is_empty();
                let desc = if own {
                    t!("A small, fast one. Choose an account above to pick another.")
                } else {
                    t!("Empty: a small, fast one.")
                };
                set_row(
                    t!("Draft model"),
                    Some(desc.into()),
                    false,
                    false,
                    div().when(!own, |d| {
                        d.w(z(220.))
                            .child(self.field_row(Field::DraftModel, None, cx))
                    }),
                    cx,
                )
            }
            _ => set_row(
                t!("Style note"),
                Some(t!("How drafts should read.").into()),
                false,
                false,
                div()
                    .w(z(320.))
                    .child(self.field_row(Field::DraftStyle, None, cx)),
                cx,
            ),
        }
    }
}
