//! Settings → Plugins (#290): what is installed, with its permissions, projects, own settings and
//! log; the catalog; and the question before anything is installed. Everything slow (reading,
//! downloading, starting) runs off the UI thread; what a plugin says about itself is shown as
//! its words, never as ours.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use wraithgrid_core::paths::{contract_home, home_dir};
use wraithgrid_i18n::t;
use wraithgrid_plugins::{
    Asks, Catalog, Field, FieldKind, Installed, Listed, Offer, Permission, Plugins, Project,
    Source, World,
};

use crate::a11y::A11y as _;
use crate::page::{btn, check_mark, field, icon_btn, labeled, pal, z, Btn, Pal};
use crate::settings::screen as ui;
use crate::shell::plugins::{hub, is_local, Hub};
use crate::switch::Switch;
use crate::tokens::{r1, r2, TEXT_META, TEXT_UI};

/// A row leads out of the page.
pub enum PluginsEvent {
    OpenPanel(String),
    /// Settings → Claude mods.
    Mods,
}

/// The question before an install or an update.
struct Asked {
    offer: Offer,
    /// The projects ticked in it.
    projects: BTreeSet<String>,
    error: Option<String>,
}

pub struct PluginsView {
    hub: Option<Entity<Hub>>,
    list: Vec<Installed>,
    broken: Vec<(String, String)>,
    catalog: Option<Result<Vec<Listed>, String>>,
    shots: HashMap<String, Option<Arc<Image>>>,
    search: Entity<InputState>,
    /// The plugins whose rows are open.
    open: BTreeSet<String>,
    /// Text, number and secret fields, by plugin and field.
    inputs: HashMap<(String, String), (Entity<InputState>, Subscription)>,
    /// The choice whose list is open.
    choosing: Option<(String, String)>,
    log: Option<(String, String)>,
    asked: Option<Asked>,
    /// A slow job runs, on this plugin ('': on none yet).
    busy: Option<String>,
    /// What went wrong, by plugin ('' : above the list).
    errors: HashMap<String, String>,
    /// Remove was clicked once.
    leaving: Option<String>,
    /// The window as last drawn has no room for the catalog's pictures.
    narrow: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PluginsEvent> for PluginsView {}

/// What a permission lets a plugin do, in the user's words.
fn allows(p: &Permission) -> String {
    match p {
        Permission::Chats => t!("Read your chats in the projects you choose").into(),
        Permission::Files => t!("Read the files of the projects you choose").into(),
        Permission::Host(h) => t!("Reach {host}", host = h),
    }
}

/// Reading and sending together: said as one thing, because it is.
fn both(asks: &Asks, reads: bool) -> Option<String> {
    let hosts = asks.hosts.iter().cloned().collect::<Vec<_>>().join(", ");
    if hosts.is_empty() || !(reads || asks.reads()) {
        return None;
    }
    Some(match (asks.chats, asks.files) {
        (true, true) => t!("It can read chats and files and send them to anyone, through {hosts}. Chats can hold account names, and secrets an agent printed.", hosts = hosts),
        (true, false) => t!("It can read chats and send them to anyone, through {hosts}. They can hold account names, and secrets an agent printed.", hosts = hosts),
        (false, true) => t!("It can read files and send them to anyone, through {hosts}.", hosts = hosts),
        (false, false) => t!("It could read before, and can send what it kept to anyone, through {hosts}.", hosts = hosts),
    })
}

/// The projects the user can choose for a plugin.
fn projects_for(w: &World, asks: &Asks) -> Vec<Project> {
    (w.projects.iter())
        .filter(|p| asks.chats || w.may_grant_files(p))
        .cloned()
        .collect()
}

fn pill(text: impl Into<SharedString>, p: Pal) -> Div {
    div()
        .flex_none()
        .px(z(6.))
        .rounded(r1())
        .bg(p.fill)
        .text_size(z(TEXT_META))
        .line_height(z(18.))
        .text_color(p.mu)
        .child(text.into())
}

fn quiet(text: impl Into<SharedString>, p: Pal) -> Div {
    div()
        .text_size(z(TEXT_META))
        .line_height(relative(1.5))
        .text_color(p.fa)
        .child(text.into())
}

fn sub(text: impl Into<SharedString>, p: Pal) -> Div {
    div()
        .pt(z(6.))
        .text_size(z(TEXT_META))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.mu)
        .child(text.into())
}

/// A list's row: a hairline above every one but the first.
fn row(first: bool, p: Pal) -> Div {
    div()
        .py(z(12.))
        .when(first, |d| d.pt(z(0.)))
        .when(!first, |d| d.border_t_1().border_color(p.hair))
        .flex()
        .flex_col()
        .gap(z(8.))
}

impl PluginsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("Search the catalog…")));
        let mut subs = vec![cx.observe(&search, |_, _, cx| cx.notify())];
        let hub = hub(cx);
        if let Some(hub) = &hub {
            subs.push(cx.observe(hub, |this, _, cx| this.reload(cx)));
        }
        let mut view = PluginsView {
            hub,
            list: vec![],
            broken: vec![],
            catalog: None,
            shots: HashMap::new(),
            search,
            open: BTreeSet::new(),
            inputs: HashMap::new(),
            choosing: None,
            log: None,
            asked: None,
            busy: None,
            errors: HashMap::new(),
            leaving: None,
            narrow: false,
            _subs: subs,
        };
        view.reload(cx);
        view.load_catalog(cx);
        view
    }

    fn plugins(&self, cx: &App) -> Option<Arc<Plugins>> {
        self.hub.as_ref().map(|h| h.read(cx).plugins.clone())
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(all) = self.plugins(cx) {
            self.list = all.list();
            self.broken = all.broken();
        }
        cx.notify();
    }

    fn load_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(all) = self.plugins(cx) else { return };
        self.catalog = None;
        cx.spawn(async move |this, cx| {
            let got = cx
                .background_spawn({
                    let all = all.clone();
                    async move {
                        let c: Catalog = all.catalog()?;
                        Ok::<_, String>((all.updates(&c), all.listed(&c)))
                    }
                })
                .await;
            let there = this.update(cx, |this, cx| {
                this.catalog = Some(got.map(|(updates, listed)| {
                    if let Some(hub) = &this.hub {
                        hub.update(cx, |h, _| h.updates = updates);
                    }
                    listed
                }));
                cx.notify();
                this.catalog.clone()
            });
            // The pictures after the list, one by one.
            let Ok(Some(Ok(listed))) = there else { return };
            for l in listed {
                let (all, entry) = (all.clone(), l.entry.clone());
                let png = cx
                    .background_spawn(async move { all.screenshot(&entry) })
                    .await;
                let image = png.map(|b| Arc::new(Image::from_bytes(ImageFormat::Png, b)));
                let shown = this.update(cx, |this, cx| {
                    this.shots.insert(l.entry.id.clone(), image);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Runs `job` off the UI thread; an error shows on `id`'s row.
    fn work<T: Send + 'static>(
        &mut self,
        id: &str,
        job: impl FnOnce(&Plugins) -> Result<T, String> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(all) = self.plugins(cx).filter(|_| self.busy.is_none()) else {
            return;
        };
        let id = id.to_string();
        self.busy = Some(id.clone());
        self.errors.remove(&id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let got = cx.background_spawn(async move { job(&all) }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match got {
                    Ok(v) => then(this, v, cx),
                    Err(e) => match &mut this.asked {
                        Some(a) if a.offer.manifest.id == id => a.error = Some(e),
                        _ => {
                            this.errors.insert(id, e);
                        }
                    },
                }
                this.reload(cx);
            });
        })
        .detach();
    }

    /// Shows the question, or just does it when it was all agreed to before.
    fn ask(&mut self, offer: Offer, cx: &mut Context<Self>) {
        if offer.agreed() {
            return self.accept(offer.clone(), offer.projects, cx);
        }
        let w = self.plugins(cx).map(|p| p.world()).unwrap_or_default();
        let may = projects_for(&w, &offer.manifest.asks);
        let mut projects = offer.projects.clone();
        projects.retain(|id| may.iter().any(|p| &p.id == id));
        self.asked = Some(Asked {
            offer,
            projects,
            error: None,
        });
        cx.notify();
    }

    fn accept(&mut self, offer: Offer, projects: BTreeSet<String>, cx: &mut Context<Self>) {
        let id = offer.manifest.id.clone();
        let done = id.clone();
        self.work(
            &id,
            move |p| p.accept(offer, projects),
            move |this, (), cx| {
                this.asked = None;
                this.open.insert(done.clone());
                if let Some(hub) = &this.hub {
                    hub.update(cx, |h, _| h.updates.retain(|e| e.id != done));
                }
            },
            cx,
        );
    }

    fn load_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            if let Some(dir) = paths.into_iter().next() {
                let _ = this.update(cx, |this, cx| this.offer_folder("", dir, cx));
            }
        })
        .detach();
    }

    pub fn offer_folder(&mut self, id: &str, dir: PathBuf, cx: &mut Context<Self>) {
        self.work(
            id,
            move |p| p.offer_folder(&dir),
            |this, offer, cx| this.ask(offer, cx),
            cx,
        );
    }

    fn offer_listed(&mut self, id: &str, cx: &mut Context<Self>) {
        let listed = self.catalog.as_ref().and_then(|c| c.as_ref().ok());
        let entry = listed
            .and_then(|l| l.iter().find(|l| l.entry.id == id))
            .map(|l| l.entry.clone());
        let entry = entry.or_else(|| {
            let hub = self.hub.as_ref()?.read(cx);
            hub.updates.iter().find(|e| e.id == id).cloned()
        });
        let Some(entry) = entry else { return };
        self.work(
            id,
            move |p| p.offer_entry(&entry),
            |this, offer, cx| this.ask(offer, cx),
            cx,
        );
    }

    /// A second click does it: its data goes too.
    fn remove(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.leaving.as_deref() != Some(id) {
            self.leaving = Some(id.to_string());
            return cx.notify();
        }
        self.leaving = None;
        let gone = id.to_string();
        self.work(
            id,
            move |p| p.remove(&gone),
            |this, (), _| this.inputs.clear(),
            cx,
        );
    }

    fn set(&mut self, id: &str, field: &str, value: Value, cx: &mut Context<Self>) {
        let Some(all) = self.plugins(cx) else { return };
        match all.set_setting(id, field, &value) {
            Ok(()) => self.errors.remove(id),
            Err(e) => self.errors.insert(id.to_string(), e),
        };
        cx.notify();
    }

    // ---- An installed plugin ---------------------------------------------------------------

    fn installed(
        &mut self,
        first: bool,
        it: &Installed,
        w: &World,
        p: Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let m = &it.manifest;
        let id = m.id.clone();
        let open = self.open.contains(&id);
        let updates = self.hub.as_ref().map(|h| h.read(cx).updates.clone());
        let newer = updates.and_then(|u| u.into_iter().find(|e| e.id == id));
        let toggle = {
            let id = id.clone();
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.open.remove(&id) {
                    this.open.insert(id.clone());
                }
                this.leaving = None;
                cx.notify();
            })
        };
        let flip = {
            let id = id.clone();
            cx.listener(move |this, on: &bool, _, cx| {
                let (at, on) = (id.clone(), *on);
                this.work(&id, move |p| p.set_enabled(&at, on), |_, (), _| {}, cx);
            })
        };
        let line = if m.description.is_empty() {
            t!("by {author}", author = m.author)
        } else {
            m.description.clone()
        };
        let head = div()
            .flex()
            .items_start()
            .gap(z(12.))
            .child(
                div()
                    .id(SharedString::from(format!("plugin-{id}")))
                    .a11y_button(m.name.clone())
                    .aria_expanded(open)
                    .flex_1()
                    .min_w(px(0.))
                    .cursor_pointer()
                    .on_click(toggle)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(z(8.))
                            .text_size(z(TEXT_UI))
                            .child(div().text_color(p.tx).child(m.name.clone()))
                            .child(quiet(m.version.clone(), p))
                            .when(is_local(it), |d| d.child(pill(t!("Local"), p)))
                            .when(newer.is_some(), |d| {
                                d.child(pill(t!("Update available"), p))
                            }),
                    )
                    .child(
                        div()
                            .mt(z(1.))
                            .text_size(z(TEXT_UI))
                            .line_height(relative(1.5))
                            .text_color(p.fa)
                            .when(!open, |d| d.truncate())
                            .child(line),
                    ),
            )
            .child(
                Switch::new(SharedString::from(format!("plugin-on-{id}")))
                    .checked(it.enabled)
                    .color(p.ok)
                    .accessibility_label(t!("Turn {plugin} on", plugin = m.name))
                    .on_click(flip),
            );
        let problem = self.errors.get(&id).cloned().or(it.problem.clone());
        row(first, p)
            .child(head)
            .children(
                problem
                    .map(|e| ui::err_line(format!("plugin-err-{id}"), e, cx).text_size(z(TEXT_UI))),
            )
            .when(open, |d| {
                d.child(self.details(it, newer.is_some(), w, p, window, cx))
            })
            .into_any_element()
    }

    fn details(
        &mut self,
        it: &Installed,
        newer: bool,
        w: &World,
        p: Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let m = it.manifest.clone();
        let id = m.id.clone();
        let from = match &it.source {
            Source::Catalog { repo, .. } => {
                t!("by {author}, from {place}", author = m.author, place = repo)
            }
            Source::Folder { path } => {
                let home = home_dir().to_string_lossy().into_owned();
                let place = contract_home(&path.to_string_lossy(), &home);
                t!(
                    "by {author}, from {place}",
                    author = m.author,
                    place = place
                )
            }
        };
        let mut out = div().flex().flex_col().gap(z(10.)).child(quiet(from, p));
        out = out.child(sub(t!("Permissions"), p));
        if m.asks.is_empty() {
            out = out.child(quiet(
                t!("None. It can’t read your chats or files, and has no network."),
                p,
            ));
        }
        for (i, perm) in m.asks.list().into_iter().enumerate() {
            let (at, what, words) = (id.clone(), perm.clone(), allows(&perm));
            let on = it.grant.allows(&perm);
            out = out.child(line_switch(
                format!("plugin-perm-{id}-{i}"),
                words,
                None,
                on,
                p,
                cx.listener(move |this, on: &bool, _, cx| {
                    let Some(all) = this.plugins(cx) else { return };
                    if let Err(e) = all.switch(&at, &what, *on) {
                        this.errors.insert(at.clone(), e);
                    }
                    this.reload(cx);
                }),
            ));
        }
        if let Some(warn) = both(&m.asks, it.grant.ever_read) {
            out = out.child(quiet(warn, p));
        }
        if m.asks.reads() {
            out = out.child(sub(t!("Projects it may read"), p));
            let now = it.grant.projects.clone();
            for pr in projects_for(w, &m.asks) {
                let (at, now) = (id.clone(), now.clone());
                out = out.child(project_line(
                    format!("plugin-project-{id}-{}", pr.id),
                    &pr,
                    now.contains(&pr.id),
                    p,
                    cx,
                    cx.listener(move |this, project: &String, _, cx| {
                        let Some(all) = this.plugins(cx) else { return };
                        let mut next = now.clone();
                        if !next.remove(project) {
                            next.insert(project.clone());
                        }
                        if let Err(e) = all.set_projects(&at, next) {
                            this.errors.insert(at.clone(), e);
                        }
                        this.reload(cx);
                    }),
                ));
            }
        }
        if !m.settings.is_empty() {
            out = out.child(sub(t!("Settings"), p));
            let now = self.plugins(cx).map(|a| a.settings(&id));
            let now = now.unwrap_or_default();
            for f in &m.settings {
                let v = now.get(&f.id).cloned().unwrap_or(Value::Null);
                out = out.child(self.setting(&id, f, &v, p, window, cx));
            }
        }
        let small = |key: &str, words: &'static str, icon: Option<&str>, kind: Btn, cx: &App| {
            btn(
                SharedString::from(format!("plugin-{key}-{id}")),
                words,
                icon,
                kind,
                true,
                self.busy.is_none(),
                cx,
            )
        };
        let mut acts = div().pt(z(4.)).flex().flex_wrap().gap(z(8.));
        if m.panel.is_some() && it.running {
            let at = id.clone();
            acts = acts.child(
                small("panel", t!("Open panel"), Some("SideChat"), Btn::Plain, cx).on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(PluginsEvent::OpenPanel(at.clone()))),
                ),
            );
        }
        if newer {
            let at = id.clone();
            acts = acts.child(
                small("update", t!("Update"), Some("Import"), Btn::Plain, cx)
                    .on_click(cx.listener(move |this, _, _, cx| this.offer_listed(&at, cx))),
            );
        }
        if let Source::Folder { path } = &it.source {
            let (at, dir) = (id.clone(), path.clone());
            let words = if it.changed {
                t!("Reload: its files changed")
            } else {
                t!("Reload")
            };
            acts = acts.child(
                small("reload", words, Some("Restart"), Btn::Plain, cx).on_click(
                    cx.listener(move |this, _, _, cx| this.offer_folder(&at, dir.clone(), cx)),
                ),
            );
        }
        let shown = self.log.as_ref().filter(|(l, _)| *l == id);
        let words = if shown.is_some() {
            t!("Hide log")
        } else {
            t!("Show log")
        };
        let at = id.clone();
        acts = acts.child(
            small("log", words, Some("List"), Btn::Ghost, cx).on_click(cx.listener(
                move |this, _, _, cx| {
                    let open = this.log.as_ref().is_some_and(|(l, _)| *l == at);
                    this.log = (!open)
                        .then(|| this.plugins(cx).map(|a| (at.clone(), a.log(&at))))
                        .flatten();
                    cx.notify();
                },
            )),
        );
        let words = if self.leaving.as_deref() == Some(&id) {
            t!("Click again: its settings and data go too")
        } else {
            t!("Remove")
        };
        let at = id.clone();
        acts = acts.child(
            small("remove", words, Some("Trash"), Btn::Ghost, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.remove(&at, cx))),
        );
        out.child(acts).children(shown.map(|(_, text)| {
            let text = if text.trim().is_empty() {
                t!("Nothing in the log yet.").to_string()
            } else {
                text.clone()
            };
            div()
                .id("plugin-log")
                .max_h(z(240.))
                .overflow_y_scroll()
                .p(z(10.))
                .rounded(r2())
                .bg(p.fill)
                .font_family(crate::fonts::mono())
                .text_size(z(TEXT_META))
                .line_height(relative(1.5))
                .text_color(p.mu)
                .child(text)
        }))
    }

    /// One of the plugin's own settings.
    fn setting(
        &mut self,
        id: &str,
        f: &Field,
        now: &Value,
        p: Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (id.to_string(), f.id.clone());
        let el = SharedString::from(format!("plugin-set-{id}-{}", f.id));
        let note = (!f.description.is_empty()).then(|| f.description.clone());
        match &f.kind {
            FieldKind::Switch { .. } => line_switch(
                el.to_string(),
                f.label.clone(),
                note,
                now.as_bool().unwrap_or_default(),
                p,
                cx.listener(move |this, on: &bool, _, cx| {
                    this.set(&key.0, &key.1, (*on).into(), cx)
                }),
            )
            .into_any_element(),
            FieldKind::Choice { options, .. } => {
                let words = options.iter().map(|o| o.1.clone()).collect();
                let at = options
                    .iter()
                    .position(|o| Some(o.0.as_str()) == now.as_str());
                let values: Vec<String> = options.iter().map(|o| o.0.clone()).collect();
                let (a, b) = (key.clone(), key.clone());
                let list = crate::select::select(
                    el,
                    f.label.clone(),
                    words,
                    at,
                    self.choosing.as_ref() == Some(&key),
                    move |this: &mut Self, open, _| this.choosing = open.then(|| a.clone()),
                    move |this, i, cx| this.set(&b.0, &b.1, values[i].clone().into(), cx),
                    window,
                    cx,
                );
                div()
                    .max_w(z(320.))
                    .child(labeled(&f.label, note, list, cx))
                    .into_any_element()
            }
            FieldKind::Text { .. } | FieldKind::Number { .. } | FieldKind::Secret => {
                let secret = f.kind == FieldKind::Secret;
                let input = self.setting_input(key, f, now, window, cx);
                let note = note.or_else(|| {
                    (secret && !now.is_null()).then(|| t!("Saved. Type to replace it.").to_string())
                });
                div()
                    .max_w(z(320.))
                    .child(labeled(
                        &f.label,
                        note,
                        field(&input, secret, false, cx),
                        cx,
                    ))
                    .into_any_element()
            }
        }
    }

    /// Kept at Enter and when the field is left; an empty one is the default again.
    fn setting_input(
        &mut self,
        key: (String, String),
        f: &Field,
        now: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some((input, _)) = self.inputs.get(&key) {
            return input.clone();
        }
        let secret = f.kind == FieldKind::Secret;
        let shown = match now {
            Value::String(s) if !secret => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(secret)
                .default_value(shown.clone())
        });
        let (at, number) = (key.clone(), matches!(f.kind, FieldKind::Number { .. }));
        let mut kept = shown;
        let sub = cx.subscribe_in(
            &input,
            window,
            move |this, input, e: &InputEvent, window, cx| {
                if !matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    return;
                }
                let typed = input.read(cx).value().trim().to_string();
                // A secret left empty stays; nothing typed is nothing to keep.
                if typed == kept || (secret && typed.is_empty()) {
                    return;
                }
                let value = match typed.parse::<f64>() {
                    _ if typed.is_empty() => Value::Null,
                    Ok(n) if number => serde_json::json!(n),
                    _ => typed.clone().into(),
                };
                this.set(&at.0, &at.1, value, cx);
                if secret {
                    // It never stays in a field longer than needed.
                    input.update(cx, |i, cx| i.set_value("", window, cx));
                } else {
                    kept = typed;
                }
            },
        );
        self.inputs.insert(key, (input.clone(), sub));
        input
    }

    // ---- The catalog -----------------------------------------------------------------------

    fn catalog(&self, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let listed = match &self.catalog {
            None => {
                return div()
                    .flex()
                    .items_center()
                    .gap(z(8.))
                    .child(crate::page::spinner("plugins-loading", 12., p.ok))
                    .child(quiet(t!("Reading the catalog…"), p))
                    .into_any_element()
            }
            Some(Err(e)) => {
                return div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(z(8.))
                    .child(ui::err_line("plugins-catalog-err", e.clone(), cx))
                    .child(
                        btn(
                            "plugins-again",
                            t!("Try again"),
                            Some("Restart"),
                            Btn::Plain,
                            true,
                            true,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.load_catalog(cx))),
                    )
                    .into_any_element()
            }
            Some(Ok(l)) => l,
        };
        let q = self.search.read(cx).value().trim().to_lowercase();
        let hits: Vec<&Listed> = (listed.iter())
            .filter(|l| {
                let m = &l.manifest;
                let all = format!("{} {} {} {}", m.id, m.name, m.description, m.author);
                all.to_lowercase().contains(&q)
            })
            .collect();
        if hits.is_empty() {
            let none = if listed.is_empty() {
                t!("There is nothing in the catalog yet.")
            } else {
                t!("No plugin matches.")
            };
            return quiet(none, p).into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .children((hits.into_iter().enumerate()).map(|(i, l)| self.listed(i == 0, l, p, cx)))
            .into_any_element()
    }

    fn listed(&self, first: bool, l: &Listed, p: Pal, cx: &mut Context<Self>) -> AnyElement {
        let (m, id) = (&l.manifest, l.entry.id.clone());
        let there = self.list.iter().any(|i| i.manifest.id == id);
        let busy = self.busy.as_deref() == Some(id.as_str());
        let page = l.entry.page();
        let asks = m.asks.list();
        let wants = if asks.is_empty() {
            t!("Asks for no permission").to_string()
        } else {
            asks.iter().map(allows).collect::<Vec<_>>().join(" · ")
        };
        let words = if there {
            t!("Installed")
        } else if busy {
            t!("Checking…")
        } else {
            t!("Install")
        };
        let can = !there && self.busy.is_none();
        let at = id.clone();
        let install = btn(
            SharedString::from(format!("plugin-install-{id}")),
            words,
            None,
            Btn::Plain,
            true,
            can,
            cx,
        )
        .when(can, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| this.offer_listed(&at, cx)))
        });
        let shot = (self.shots.get(&id).cloned().flatten()).filter(|_| !self.narrow);
        let shot = shot.map(|image| {
            div()
                .flex_none()
                .w(z(120.))
                .h(z(75.))
                .rounded(r2())
                .overflow_hidden()
                .bg(p.fill)
                .child(img(image).size_full().object_fit(ObjectFit::Cover))
        });
        row(first, p)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(z(12.))
                    .children(shot)
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .flex_col()
                            .gap(z(2.))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(z(8.))
                                    .text_size(z(TEXT_UI))
                                    .child(m.name.clone())
                                    .child(quiet(m.version.clone(), p))
                                    .child(quiet(t!("by {author}", author = m.author), p)),
                            )
                            .child(
                                div()
                                    .text_size(z(TEXT_UI))
                                    .line_height(relative(1.5))
                                    .text_color(p.mu)
                                    .child(m.description.clone()),
                            )
                            .child(quiet(wants, p)),
                    )
                    .child(
                        icon_btn(
                            SharedString::from(format!("plugin-source-{id}")),
                            t!("See its source"),
                            "Globe",
                            cx,
                        )
                        .tooltip(|window, cx| {
                            crate::tooltip::tip(t!("See its source")).build(window, cx)
                        })
                        .on_click(move |_, _, cx| cx.open_url(&page)),
                    )
                    .child(install),
            )
            .children(
                self.errors
                    .get(&id)
                    .filter(|_| !there)
                    .map(|e| ui::err_line(format!("plugin-install-err-{id}"), e.clone(), cx)),
            )
            .into_any_element()
    }

    // ---- The question ----------------------------------------------------------------------

    fn question(
        &self,
        w: &World,
        p: Pal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let a = self.asked.as_ref()?;
        let m = &a.offer.manifest;
        let title = match &a.offer.updates {
            Some(_) => t!(
                "Update {plugin} to {version}?",
                plugin = m.name,
                version = m.version
            ),
            None => t!(
                "Install {plugin} {version}?",
                plugin = m.name,
                version = m.version
            ),
        };
        let from = match &a.offer.source {
            Source::Catalog { repo, .. } => {
                t!("by {author}, from {place}", author = m.author, place = repo)
            }
            Source::Folder { path } => {
                t!(
                    "by {author}, from {place}",
                    author = m.author,
                    place = path.display()
                )
            }
        };
        let mut body = ui::dialog_body().gap(z(10.)).child(quiet(from, p));
        if a.offer.replaces {
            body = body.child(
                div()
                    .text_color(p.warn)
                    .line_height(relative(1.5))
                    .child(t!(
                "Another plugin with this name is installed. It goes, with its settings and data."
            )),
            );
        }
        let asks = m.asks.list();
        if asks.is_empty() {
            body = body.child(div().line_height(relative(1.5)).child(t!(
                "It asks for nothing: it can’t read your chats or files, and has no network."
            )));
        } else {
            body = body.child(sub(t!("It will be able to"), p));
            for perm in asks {
                let new = a.offer.updates.is_some() && a.offer.new.contains(&perm);
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(z(8.))
                        .children(crate::icons::named("Check", z(13.), p.mu))
                        .child(div().flex_1().min_w(px(0.)).child(allows(&perm)))
                        .when(new, |d| d.child(pill(t!("New"), p))),
                );
            }
        }
        if let Some(warn) = both(&m.asks, a.offer.sends_away) {
            body = body.child(
                div()
                    .flex()
                    .items_start()
                    .gap(z(8.))
                    .children(crate::icons::named("Warn", z(14.), p.warn).map(|i| i.mt(z(2.))))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .line_height(relative(1.5))
                            .child(warn),
                    ),
            );
        }
        if m.asks.reads() {
            body = body.child(sub(t!("In these projects"), p));
            let may = projects_for(w, &m.asks);
            if may.is_empty() {
                body = body.child(quiet(t!("You have no project it could read."), p));
            }
            for pr in may {
                body = body.child(project_line(
                    format!("plugin-ask-{}", pr.id),
                    &pr,
                    a.projects.contains(&pr.id),
                    p,
                    cx,
                    cx.listener(|this, project: &String, _, cx| {
                        if let Some(a) = &mut this.asked {
                            if !a.projects.remove(project) {
                                a.projects.insert(project.clone());
                            }
                        }
                        cx.notify();
                    }),
                ));
            }
        }
        body = body
            .children((a.error.as_ref()).map(|e| ui::err_line("plugin-ask-err", e.clone(), cx)));
        let free = self.busy.is_none();
        let yes = match (&a.offer.updates, free) {
            (_, false) => t!("Installing…"),
            (Some(_), _) => t!("Update"),
            (None, _) => t!("Install"),
        };
        let foot = ui::dialog_foot()
            .child(
                btn(
                    "plugin-ask-no",
                    t!("Cancel"),
                    None,
                    Btn::Plain,
                    false,
                    true,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.asked = None;
                    cx.notify();
                })),
            )
            .child(
                btn("plugin-ask-yes", yes, None, Btn::Primary, false, free, cx).when(free, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| {
                        if let Some(a) = &this.asked {
                            let (offer, projects) = (a.offer.clone(), a.projects.clone());
                            this.accept(offer, projects, cx);
                        }
                    }))
                }),
            );
        let close = cx.listener(|this, _: &MouseDownEvent, _, cx| {
            this.asked = None;
            cx.notify();
        });
        Some(ui::dialog_layer(
            "plugin-ask",
            title.clone(),
            460.,
            vec![
                ui::dialog_head(None, title).into_any_element(),
                body.into_any_element(),
                foot.into_any_element(),
            ],
            close,
            window,
            cx,
        ))
    }
}

/// A line with a switch at its end.
fn line_switch(
    key: String,
    words: String,
    note: Option<String>,
    on: bool,
    p: Pal,
    set: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(z(12.))
        .text_size(z(TEXT_UI))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .line_height(relative(1.5))
                .child(words.clone())
                .children(note.map(|n| quiet(n, p))),
        )
        .child(
            Switch::new(SharedString::from(key))
                .checked(on)
                .color(p.ok)
                .accessibility_label(words)
                .on_click(set),
        )
}

/// A project with a box to tick.
fn project_line(
    key: String,
    pr: &Project,
    on: bool,
    p: Pal,
    cx: &App,
    pick: impl Fn(&String, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let id = pr.id.clone();
    let home = home_dir().to_string_lossy().into_owned();
    let dir = (pr.dir.as_ref()).map(|d| contract_home(&d.to_string_lossy(), &home));
    div()
        .id(SharedString::from(key))
        .role(Role::CheckBox)
        .aria_label(pr.name.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .tab_ring(p.tx.opacity(0.5))
        .min_h(z(26.))
        .flex()
        .items_center()
        .gap(z(8.))
        .text_size(z(TEXT_UI))
        .cursor_pointer()
        .child(check_mark(on, cx))
        .child(div().flex_none().child(pr.name.clone()))
        .children(dir.map(|d| {
            div()
                .flex_1()
                .min_w(px(0.))
                .truncate()
                .text_size(z(TEXT_META))
                .text_color(p.fa)
                .child(d)
        }))
        .on_click(move |_, window, cx| pick(&id, window, cx))
}

impl Render for PluginsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = pal(cx);
        self.narrow = window.viewport_size().width < window.rem_size() * (620. / 16.);
        let w = self.plugins(cx).map(|a| a.world()).unwrap_or_default();
        let free = self.hub.is_some() && self.busy.is_none();
        let folder = btn(
            "plugins-folder",
            t!("Load from folder…"),
            Some("Folder"),
            Btn::Plain,
            false,
            free,
            cx,
        )
        .when(free, |d| {
            d.on_click(cx.listener(|this, _, window, cx| this.load_folder(window, cx)))
        });
        let head = ui::head(
            t!("Plugins"),
            t!("Plugins add commands and panels to Wraithgrid. Each runs closed off from the rest, and asks before it reads anything."),
            vec![folder.into_any_element()],
            cx,
        );
        let mods = div()
            .id("plugins-mods")
            .a11y_button(t!("Mods for claude’s own screen are under Claude mods"))
            .mt(z(6.))
            .text_size(z(TEXT_UI))
            .text_color(p.mu)
            .cursor_pointer()
            .hover(move |s| s.text_color(p.tx))
            .child(t!("Mods for claude’s own screen are under Claude mods"))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PluginsEvent::Mods)));
        let list = self.list.clone();
        let rows: Vec<AnyElement> = (list.iter().enumerate())
            .map(|(i, it)| self.installed(i == 0, it, &w, p, window, cx))
            .collect();
        let broken = self.broken.clone();
        let broken: Vec<AnyElement> = (broken.into_iter())
            .map(|(id, why)| {
                let at = id.clone();
                let words = if self.leaving.as_deref() == Some(&id) {
                    t!("Click again: its settings and data go too")
                } else {
                    t!("Remove")
                };
                row(false, p)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(z(12.))
                            .text_size(z(TEXT_UI))
                            .child(div().flex_1().min_w(px(0.)).child(id.clone()))
                            .child(
                                btn(
                                    SharedString::from(format!("plugin-broken-{id}")),
                                    words,
                                    Some("Trash"),
                                    Btn::Ghost,
                                    true,
                                    free,
                                    cx,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| this.remove(&at, cx))),
                            ),
                    )
                    .child(ui::err_line(format!("plugin-broken-why-{id}"), why, cx))
                    .into_any_element()
            })
            .collect();
        let none = rows.is_empty() && broken.is_empty();
        let top = self.errors.get("").cloned();
        let column = div()
            .flex()
            .flex_col()
            .child(head)
            .child(div().flex().child(mods))
            .children(top.map(|e| ui::err_line("plugins-err", e, cx).mt(z(12.))))
            .child(ui::group(t!("Installed")))
            .when(none, |d| {
                d.child(quiet(
                    t!("None yet. Install one from the catalog below, or load your own from a folder."),
                    p,
                ))
            })
            .children(rows)
            .children(broken)
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(z(12.))
                    .child(ui::group(t!("Catalog")).flex_1())
                    .child(
                        div()
                            .pb(z(8.))
                            .w(z(220.))
                            .child(ui::field(&self.search, Some("Search"), 30., cx)),
                    ),
            )
            .child(self.catalog(p, cx));
        div()
            .size_full()
            .relative()
            .child(ui::page("plugins-page", 720., column))
            .children(self.question(&w, p, window, cx))
    }
}
