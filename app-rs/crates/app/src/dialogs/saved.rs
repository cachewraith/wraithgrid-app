//! Saved prompts and commands (#279): the list with its form, the ask for the values a saved
//! text needs, and their rows in the palette. The rules are in `wraithgrid_core::saved`; the
//! window saves, sends and types (`shell/saved.rs`).

use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
use wraithgrid_core::saved::{
    command_input, fill_prompt, placeholders, SavedItem, SavedKind, ShellKind,
};
use wraithgrid_i18n::t;

use crate::chat_view::saved::{kind_icon, kind_label};
use crate::page::{self, pal, z, Btn};

// ---- The list and its form -----------------------------------------------------------------

pub enum SavedEvent {
    Save(SavedItem),
    Remove(String),
    Close,
}

struct Form {
    id: String,
    new: bool,
    kind: SavedKind,
    project: Option<String>,
    send: bool,
    name: Entity<InputState>,
    text: Entity<TextareaState>,
    _subs: Vec<Subscription>,
}

pub struct SavedDialog {
    items: Vec<SavedItem>,
    /// Every project here: id and name.
    projects: Vec<(String, String)>,
    form: Option<Form>,
    /// Opened to save one text: saving or leaving the form closes the dialog.
    only_form: bool,
    open_pick: Option<&'static str>,
    focus: ModalFocus,
}

impl EventEmitter<SavedEvent> for SavedDialog {}

/// What a list row says a saved item is for.
fn scope_label(project: Option<&str>, projects: &[(String, String)]) -> String {
    match project {
        None => t!("All projects").into(),
        Some(id) => projects
            .iter()
            .find(|(p, _)| p == id)
            .map_or(t!("A project that isn't here").into(), |(_, n)| n.clone()),
    }
}

/// What the form's item can't be saved for, besides the item's own rules.
fn problem(item: &SavedItem) -> Option<String> {
    let one_line = item.kind == SavedKind::Prompt || item.send;
    if let Err(e) = item.clean() {
        return Some(e);
    }
    (!one_line && item.text.trim().contains('\n')).then(|| {
        t!("A terminal runs each line it gets. Make it one line, or turn on Run at once.").into()
    })
}

impl SavedDialog {
    pub fn new(
        config: &Config,
        first: Option<SavedItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = SavedDialog {
            items: config.settings.saved_prompts.clone(),
            projects: config
                .workspaces
                .iter()
                .map(|w| (w.id.clone(), w.name.clone()))
                .collect(),
            only_form: first.is_some(),
            form: None,
            open_pick: None,
            focus: if first.is_some() {
                ModalFocus::child_first()
            } else {
                ModalFocus::new()
            },
        };
        if let Some(item) = first {
            this.edit(item, true, window, cx);
        }
        this
    }

    pub fn set_items(&mut self, items: Vec<SavedItem>, cx: &mut Context<Self>) {
        self.items = items;
        cx.notify();
    }

    fn edit(&mut self, i: SavedItem, new: bool, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("Review this branch"))
                .default_value(i.name.clone())
        });
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 10));
        if !i.text.is_empty() {
            text.update(cx, |t, cx| t.set_value(i.text.clone(), window, cx));
        }
        let subs = vec![
            cx.observe(&text, |_, _, cx| cx.notify()),
            cx.subscribe(&name, |this, _, e: &InputEvent, cx| match e {
                InputEvent::PressEnter { .. } => this.save(cx),
                _ => cx.notify(),
            }),
        ];
        name.update(cx, |n, cx| n.focus(window, cx));
        self.form = Some(Form {
            id: i.id,
            new,
            kind: i.kind,
            project: i.project,
            send: i.send,
            name,
            text,
            _subs: subs,
        });
        cx.notify();
    }

    fn draft(&self, cx: &App) -> Option<SavedItem> {
        let f = self.form.as_ref()?;
        Some(SavedItem {
            id: f.id.clone(),
            name: f.name.read(cx).value().to_string(),
            kind: f.kind,
            text: f.text.read(cx).value().to_string(),
            project: f.project.clone(),
            send: f.send,
        })
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.draft(cx).filter(|i| problem(i).is_none()) else {
            return;
        };
        if let Ok(item) = item.clean() {
            cx.emit(SavedEvent::Save(item));
            self.leave_form(cx);
        }
    }

    fn leave_form(&mut self, cx: &mut Context<Self>) {
        self.form = None;
        self.open_pick = None;
        if self.only_form {
            cx.emit(SavedEvent::Close);
        }
        cx.notify();
    }

    fn list_view(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = pal(cx);
        let hover = cx.theme().secondary;
        let mut out: Vec<AnyElement> = vec![];
        if self.items.is_empty() {
            out.push(
                div()
                    .py(z(10.))
                    .text_size(z(13.))
                    .text_color(p.mu)
                    .child(t!(
                        "Keep a prompt or a command here and use it from the / menu, the palette \
                         or the button by the message box."
                    ))
                    .into_any_element(),
            );
        }
        for i in &self.items {
            let item = i.clone();
            out.push(
                div()
                    .id(SharedString::from(format!("saved-row-{}", i.id)))
                    .a11y_button(t!(
                        "Edit {name}, {kind}",
                        name = i.name,
                        kind = kind_label(i.kind)
                    ))
                    .flex_none()
                    .h(z(44.))
                    .px(z(10.))
                    .flex()
                    .items_center()
                    .gap(z(10.))
                    .border_b_1()
                    .border_color(p.hair)
                    .cursor_pointer()
                    .child(crate::motion::glow(None, hover, px(0.)))
                    .children(crate::icons::named(kind_icon(i.kind), z(14.), p.mu))
                    .child(
                        div()
                            .flex_none()
                            .max_w(z(200.))
                            .truncate()
                            .text_size(z(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(i.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .text_size(z(12.))
                            .text_color(p.mu)
                            .when(i.kind == SavedKind::Command, |d| {
                                d.font_family(crate::fonts::mono()).text_size(z(12.))
                            })
                            .child(i.first_line().to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .max_w(z(150.))
                            .truncate()
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(scope_label(i.project.as_deref(), &self.projects)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.edit(item.clone(), false, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        let add = |id: &'static str, label: &'static str, kind: SavedKind| {
            div()
                .id(id)
                .a11y_button(label)
                .h(z(40.))
                .px(z(10.))
                .flex()
                .items_center()
                .gap(z(8.))
                .cursor_pointer()
                .text_size(z(13.))
                .text_color(p.fa)
                .hover(move |s| s.text_color(p.tx))
                .children(crate::icons::named("Plus", z(14.), p.fa))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit(new_item(kind, String::new()), true, window, cx)
                }))
        };
        out.push(
            div()
                .flex_none()
                .flex()
                .child(add("saved-add-prompt", t!("New prompt"), SavedKind::Prompt))
                .child(add(
                    "saved-add-command",
                    t!("New command"),
                    SavedKind::Command,
                ))
                .into_any_element(),
        );
        out
    }

    fn form_view(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.form.as_ref()?;
        let p = pal(cx);
        let command = f.kind == SavedKind::Command;
        let wrong = self.draft(cx).and_then(|i| problem(&i));
        // Nothing typed yet is no error to show; Save just waits.
        let blank =
            f.name.read(cx).value().trim().is_empty() || f.text.read(cx).value().trim().is_empty();
        let ok = wrong.is_none();
        let kind = crate::select::select(
            "saved-kind",
            t!("Kind"),
            vec![t!("Prompt").into(), t!("Command").into()],
            Some(command as usize),
            self.open_pick == Some("kind"),
            |this: &mut Self, open, _| this.open_pick = open.then_some("kind"),
            |this, i, _| {
                if let Some(f) = &mut this.form {
                    f.kind = [SavedKind::Prompt, SavedKind::Command][i];
                }
            },
            window,
            cx,
        );
        let mut scopes: Vec<Option<String>> = std::iter::once(None)
            .chain(self.projects.iter().map(|(id, _)| Some(id.clone())))
            .collect();
        if !scopes.contains(&f.project) {
            scopes.push(f.project.clone());
        }
        let labels = scopes
            .iter()
            .map(|s| scope_label(s.as_deref(), &self.projects))
            .collect();
        let at = scopes.iter().position(|s| *s == f.project);
        let scope = crate::select::select(
            "saved-scope",
            t!("For"),
            labels,
            at,
            self.open_pick == Some("scope"),
            |this: &mut Self, open, _| this.open_pick = open.then_some("scope"),
            move |this, i, _| {
                if let Some(f) = &mut this.form {
                    f.project = scopes.get(i).cloned().flatten();
                }
            },
            window,
            cx,
        );
        let half = |label: &str, field: AnyElement, cx: &App| {
            page::labeled(label, None, div().relative().child(field), cx).flex_1()
        };
        let (title, explain) = if command {
            (
                t!("Run at once"),
                t!("Off: it is typed in the terminal and you press Enter."),
            )
        } else {
            (
                t!("Send at once"),
                t!("Off: it is put in the message box and you press Send."),
            )
        };
        let id = f.id.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .gap(z(14.))
                .child(page::labeled(
                    t!("Name"),
                    None,
                    page::field(&f.name, false, false, cx),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .gap(z(16.))
                        .child(half(t!("Kind"), kind, cx))
                        .child(half(t!("For"), scope, cx)),
                )
                .child(
                    page::labeled(
                        if command { t!("Command") } else { t!("Prompt") },
                        None,
                        div()
                            .min_h(z(76.))
                            .px(z(10.))
                            .py(z(8.))
                            .rounded(crate::tokens::r2())
                            .bg(p.fill)
                            .line_height(relative(1.5))
                            .text_size(z(if command { 12.5 } else { 13.5 }))
                            .when(command, |d| d.font_family(crate::fonts::mono()))
                            .child(Textarea::new(&f.text).appearance(false)),
                        cx,
                    )
                    .child(div().text_size(z(12.)).text_color(p.fa).child(
                        t!("{branch}, {file} and {selection} are filled in when there is one. Any other {name} is asked for. {kept} stays as written.", branch = "{{branch}}", file = "{{file}}", selection = "{{selection}}", name = "{{name}}", kept = "\\{{name}}"),
                    )),
                )
                .child(
                    toggle_row("saved-send", title, explain.into(), f.send, cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            if let Some(f) = &mut this.form {
                                f.send = !f.send;
                            }
                            cx.notify();
                        }),
                    ),
                )
                .when_some(wrong.filter(|_| !blank), |d, e| {
                    d.child(error_line("saved-wrong", e, cx))
                })
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .when(!f.new, |d| {
                            d.child(
                                page::btn(
                                    "saved-delete",
                                    t!("Delete"),
                                    None,
                                    Btn::Ghost,
                                    false,
                                    true,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.emit(SavedEvent::Remove(id.clone()));
                                        this.leave_form(cx);
                                    },
                                )),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            page::btn("saved-cancel", t!("Cancel"), None, Btn::Ghost, false, true, cx)
                                .on_click(cx.listener(|this, _, _, cx| this.leave_form(cx))),
                        )
                        .child(
                            page::btn("saved-save", t!("Save"), None, Btn::Primary, false, ok, cx)
                                .when(ok, |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                                }),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// An item to fill in, for every project, inserted only.
pub(crate) fn new_item(kind: SavedKind, text: String) -> SavedItem {
    SavedItem {
        id: wraithgrid_core::ids::new_id("s"),
        name: String::new(),
        kind,
        text,
        project: None,
        send: false,
    }
}

impl Render for SavedDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let form = self.form_view(window, cx);
        let title = match &self.form {
            None => t!("Saved prompts and commands"),
            Some(f) => match (f.new, f.kind) {
                (true, SavedKind::Prompt) => t!("New saved prompt"),
                (true, SavedKind::Command) => t!("New saved command"),
                (false, SavedKind::Prompt) => t!("Edit saved prompt"),
                (false, SavedKind::Command) => t!("Edit saved command"),
            },
        };
        let editing = form.is_some();
        let body = frame("saved-dialog", title, 620., window, cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key != "escape" {
                    return;
                }
                cx.stop_propagation();
                if this.open_pick.take().is_some() {
                    cx.notify();
                } else if this.form.is_some() {
                    this.leave_form(cx);
                } else {
                    cx.emit(SavedEvent::Close);
                }
            }))
            .child(header(
                title,
                cx.listener(|_, _, _, cx| cx.emit(SavedEvent::Close)),
                cx,
            ))
            .map(|d| match form {
                Some(form) => d.child(form),
                None => d.child(div().flex().flex_col().children(self.list_view(cx))),
            })
            .into_any_element();
        // A click beside the form must not lose what was written in it.
        if editing {
            hold_backdrop(body, window)
        } else {
            body
        }
    }
}

// ---- The values a saved text needs ---------------------------------------------------------

/// A saved item about to be used: what is known of its placeholders, and the shell it is typed
/// into when it is a command.
#[derive(Clone, Debug)]
pub struct Fill {
    pub item: SavedItem,
    pub known: Vec<(String, String)>,
    pub shell: ShellKind,
}

impl Fill {
    /// The text to put in the box or type, with these values.
    fn text(&self, value: &dyn Fn(&str) -> Option<String>) -> Result<String, String> {
        match self.item.kind {
            SavedKind::Command => command_input(&self.item.text, value, self.shell, self.item.send),
            SavedKind::Prompt => match placeholders(&self.item.text)
                .into_iter()
                .find(|n| value(n).is_none())
            {
                Some(n) => Err(t!(
                    "{name} has no value yet.",
                    name = format!("{{{{{n}}}}}")
                )),
                None => Ok(fill_prompt(&self.item.text, value)),
            },
        }
    }

    fn known(&self, name: &str) -> Option<String> {
        let (_, v) = self.known.iter().find(|(n, _)| n == name)?;
        Some(v.clone())
    }

    /// The text when nothing has to be asked; else why not.
    pub fn ready(&self) -> Result<String, String> {
        self.text(&|n| self.known(n))
    }

    /// The values to ask for. A prompt's known ones go in as they are (a selection has many
    /// lines); a command's are shown too, as one line each, since they may be what is refused.
    pub fn fields(&self) -> Vec<(String, String)> {
        placeholders(&self.item.text)
            .into_iter()
            .filter_map(|n| match (self.known(&n), self.item.kind) {
                (Some(_), SavedKind::Prompt) => None,
                (v, _) => {
                    // Only what a terminal can't take changes: a file's own spaces stay.
                    let v = v.unwrap_or_default();
                    let lines: Vec<&str> = v
                        .split(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
                        .filter(|l| !l.is_empty())
                        .collect();
                    Some((n, lines.join(" ")))
                }
            })
            .collect()
    }
}

pub enum FillEvent {
    /// The finished text.
    Go(String),
    Cancel,
}

pub struct SavedFill {
    fill: Fill,
    fields: Vec<(String, Entity<InputState>)>,
    focus: ModalFocus,
    _subs: Vec<Subscription>,
}

impl EventEmitter<FillEvent> for SavedFill {}

impl SavedFill {
    pub fn new(fill: Fill, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subs = vec![];
        let fields: Vec<(String, Entity<InputState>)> = fill
            .fields()
            .into_iter()
            .map(|(name, v)| {
                let input = cx.new(|cx| InputState::new(window, cx).default_value(v));
                subs.push(
                    cx.subscribe(&input, |this: &mut Self, _, e: &InputEvent, cx| match e {
                        InputEvent::PressEnter { .. } => this.go(cx),
                        _ => cx.notify(),
                    }),
                );
                (name, input)
            })
            .collect();
        // The first one still empty.
        let first = fields
            .iter()
            .find(|(_, i)| i.read(cx).value().is_empty())
            .or(fields.first())
            .map(|(_, i)| i.clone());
        if let Some(first) = first {
            first.update(cx, |i, cx| i.focus(window, cx));
        }
        SavedFill {
            fill,
            fields,
            focus: ModalFocus::child_first(),
            _subs: subs,
        }
    }

    fn text(&self, cx: &App) -> Result<String, String> {
        let command = self.fill.item.kind == SavedKind::Command;
        self.fill.text(&|n| {
            match self.fields.iter().find(|(f, _)| f == n) {
                // A prompt may go without a value; a command would run with a hole in it.
                Some((_, i)) => Some(i.read(cx).value().to_string())
                    .filter(|v| !command || !v.trim().is_empty()),
                None => self.fill.known(n),
            }
        })
    }

    fn go(&mut self, cx: &mut Context<Self>) {
        if let Ok(text) = self.text(cx) {
            cx.emit(FillEvent::Go(text));
        }
    }
}

impl Render for SavedFill {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.keep(window, cx);
        let p = pal(cx);
        let text = self.text(cx);
        let item = &self.fill.item;
        let command = item.kind == SavedKind::Command;
        let waiting = command
            && self
                .fields
                .iter()
                .any(|(_, i)| i.read(cx).value().trim().is_empty());
        let label = match (command, item.send) {
            (true, true) => t!("Run"),
            (false, true) => t!("Send"),
            (_, false) => t!("Insert"),
        };
        let ok = text.is_ok();
        let title = item.name.clone();
        frame("saved-fill", title.clone(), 480., window, cx)
            .track_focus(&focus)
            .on_key_down(cx.listener(|_, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    cx.emit(FillEvent::Cancel);
                }
            }))
            .child(header(
                title,
                cx.listener(|_, _, _, cx| cx.emit(FillEvent::Cancel)),
                cx,
            ))
            .children(
                self.fields.iter().map(|(name, i)| {
                    page::labeled(name, None, page::field(i, false, false, cx), cx)
                }),
            )
            .when(command, |d| {
                // What the terminal gets, before it gets it.
                d.when_some(text.as_ref().ok().cloned(), |d, t| {
                    d.child(
                        div()
                            .font_family(crate::fonts::mono())
                            .text_size(z(12.))
                            .text_color(p.mu)
                            .child(t.trim_end_matches('\r').to_string()),
                    )
                })
            })
            .when_some(text.err().filter(|_| !waiting), |d, e| {
                d.child(error_line("saved-fill-wrong", e, cx))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        page::btn(
                            "saved-fill-no",
                            t!("Cancel"),
                            None,
                            Btn::Ghost,
                            false,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(FillEvent::Cancel))),
                    )
                    .child(
                        page::btn("saved-fill-go", label, None, Btn::Primary, false, ok, cx)
                            .when(ok, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| this.go(cx)))
                            }),
                    ),
            )
    }
}

// ---- The palette's rows --------------------------------------------------------------------

/// The active project's saved items under their own heading, then the command that opens the
/// list of them.
fn palette_items(config: &Config) -> Vec<Item> {
    let ws = &config.active().id;
    let mut out: Vec<Item> = config
        .settings
        .saved_prompts
        .iter()
        .filter(|i| i.is_for(ws))
        .map(|i| Item {
            group: Group::Saved,
            label: i.name.clone(),
            detail: format!("{} · {}", kind_label(i.kind), i.first_line()),
            mark: Mark::Icon(kind_icon(i.kind)),
            hint: String::new(),
            action: Does::Command(PaletteCommand::RunSaved(i.id.clone())),
        })
        .collect();
    let action = Does::Command(PaletteCommand::Saved);
    out.push(Item {
        group: Group::Commands,
        label: t!("Saved prompts and commands…").into(),
        detail: t!("add, edit or delete").into(),
        mark: mark_for(&action),
        hint: String::new(),
        action,
    });
    out
}

impl Palette {
    pub fn add_saved(&mut self, config: &Config) {
        let at = self
            .items
            .iter()
            .position(|i| i.group == Group::Commands)
            .unwrap_or(self.items.len());
        self.items.splice(at..at, palette_items(config));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn item(kind: SavedKind, text: &str, send: bool) -> SavedItem {
        SavedItem {
            name: "N".into(),
            send,
            ..new_item(kind, text.into())
        }
    }

    fn fill(item: SavedItem, known: &[(&str, &str)]) -> Fill {
        Fill {
            item,
            known: known
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            shell: ShellKind::Unix,
        }
    }

    #[test]
    fn only_what_is_missing_is_asked() {
        let two = &[("selection", "a\nb"), ("branch", "main")];
        let f = fill(
            item(SavedKind::Prompt, "{{selection}} {{branch}}", false),
            two,
        );
        assert_eq!(f.ready().unwrap(), "a\nb main");
        let f = fill(item(SavedKind::Prompt, "{{who}} {{selection}}", false), two);
        assert!(f.ready().is_err());
        assert_eq!(f.fields(), [("who".to_string(), String::new())]);
        // A command refuses the two lines and shows them as one, to change or accept.
        let f = fill(item(SavedKind::Command, "grep {{selection}}", true), two);
        assert!(f.ready().is_err());
        assert_eq!(f.fields(), [("selection".to_string(), "a b".to_string())]);
        let file = &[("file", "a  b.txt")];
        let f = fill(item(SavedKind::Command, "cp {{file}} {{to}}", false), file);
        assert_eq!(f.fields()[0].1, "a  b.txt");
        let f = fill(item(SavedKind::Command, "git log {{branch}}", true), two);
        assert_eq!(f.ready().unwrap(), "git log main\r");
    }

    #[test]
    fn a_command_of_several_lines_must_run_at_once() {
        assert!(problem(&item(SavedKind::Command, "a\nb", false)).is_some());
        assert!(problem(&item(SavedKind::Command, "a\nb", true)).is_none());
        assert!(problem(&item(SavedKind::Prompt, "a\nb", false)).is_none());
        assert!(problem(&item(SavedKind::Prompt, " ", false)).is_some());
    }

    #[test]
    fn the_palette_has_this_projects_items_and_the_list() {
        let mut c = wraithgrid_core::config::default_config();
        let mut other = item(SavedKind::Prompt, "x", false);
        other.project = Some("w-other".into());
        let mut mine = item(SavedKind::Command, "ls", false);
        mine.project = Some(c.active_workspace.clone());
        c.settings.saved_prompts = vec![other, mine.clone(), item(SavedKind::Prompt, "y", false)];
        let rows = palette_items(&c);
        assert_eq!(rows.len(), 3);
        assert!(rows[0].action == Does::Command(PaletteCommand::RunSaved(mine.id)));
        assert_eq!(rows[0].detail, "saved command · ls");
        assert!(rows[2].action == Does::Command(PaletteCommand::Saved));
    }
}
