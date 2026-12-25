//! The community theme gallery (`CommunityThemes.tsx`, #24), under Settings → Appearance →
//! Theme: themes others published as GitHub repositories, listed in
//! cachewraith/wraithgrid-themes. The themes crate fetches and checks everything (off the UI
//! thread); this shows the list, installs, updates and removes, and installs a repository
//! given by its address.

use crate::tokens::cpx;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, RwLock};
use wraithgrid_i18n::t;

use base64::Engine as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme as _, IndexPath, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::a11y::A11y as _;
use wraithgrid_core::paths::{home_dir, themes_root};
use wraithgrid_themes::{
    all_themes, repo_from_url, AppTheme, CommunityTheme, CommunityThemes, CommunityThemesDeps,
    ThemeName,
};

use crate::theme_editor::Choice;

/// One for the app, as in main: the list is kept for five minutes between opens.
static COMMUNITY: LazyLock<RwLock<CommunityThemes>> = LazyLock::new(|| {
    RwLock::new(CommunityThemes::new(CommunityThemesDeps::live(
        themes_root(&home_dir()),
        crate::runtime::APP_VERSION,
    )))
});

const TEMPLATE: &str = "https://github.com/cachewraith/wraithgrid-theme-template";

/// `.ctg-tools > .inpt` (parts.css): a 34px `--fill` field without a border, growing from
/// 180px.
fn field_box(fill: Hsla) -> Div {
    div()
        .flex_1()
        .min_w(cpx(180.))
        .h(cpx(34.))
        .px(cpx(2.))
        .flex()
        .items_center()
        .rounded(crate::tokens::r2())
        .bg(fill)
}

/// A card's button (`.btn.sm`): the solid one, a plain fill, or a quiet one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Primary,
    Plain,
    Ghost,
}

/// `.ctg-shot.skel`: a lighter band (`--hover`) sweeping across the screenshot's place,
/// 1.4s, linear, for as long as it loads; with motion off a plain `--raise`.
fn shimmer(id: SharedString, band: Hsla) -> AnyElement {
    let clear = band.opacity(0.);
    let half = |from: Hsla, to: Hsla| {
        div().flex_1().h_full().bg(linear_gradient(
            90.,
            linear_color_stop(from, 0.),
            linear_color_stop(to, 1.),
        ))
    };
    // The band is the screenshot's width (`background-size: 200%`).
    let el = div()
        .absolute()
        .top_0()
        .h_full()
        .w(relative(1.))
        .flex()
        .child(half(clear, band))
        .child(half(band, clear));
    // Right to left, as `background-position` 0 → -200%; at rest off to the side.
    crate::motion::looping(
        el,
        id,
        1400,
        1.,
        |t| t,
        |el, t| el.left(relative(1. - 2. * t)),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Name,
    Author,
}

pub enum ThemesGalleryEvent {
    /// Use this installed theme.
    Use(Box<AppTheme>),
    /// Theme files changed (a theme was removed): draw the chosen one again.
    Changed,
    Close,
}

pub struct ThemesGallery {
    list: Option<Vec<CommunityTheme>>,
    error: Option<String>,
    busy: Option<String>,
    sort: Sort,
    mode: Option<ThemeName>,
    search: Entity<InputState>,
    url: Entity<InputState>,
    sort_select: Entity<SelectState<Vec<Choice>>>,
    /// Each repository's screenshot once fetched; None when it has none.
    shots: HashMap<String, Option<Arc<Image>>>,
    /// Its width as last laid out (CSS px), for the grid's columns.
    width: Rc<Cell<f32>>,
    _subscriptions: Vec<Subscription>,
}

/// The installed theme with this id, read from the themes folder.
fn installed(id: &str) -> Option<AppTheme> {
    all_themes(&themes_root(&home_dir()))
        .0
        .into_iter()
        .find(|t| t.id == id)
}

fn shot(repo: &str) -> Option<Arc<Image>> {
    let url = COMMUNITY.read().ok()?.screenshot(repo)?;
    let b64 = url.strip_prefix("data:image/png;base64,")?;
    let png = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
}

impl ThemesGallery {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("Search themes and authors…")));
        let url = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://github.com/owner/theme-repo")
        });
        let sorts = vec![
            Choice::new("name", t!("Name")),
            Choice::new("author", t!("Author")),
        ];
        let sort_select =
            cx.new(|cx| SelectState::new(sorts, Some(IndexPath::default().row(0)), window, cx));
        let subs = vec![
            cx.observe(&search, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &url,
                window,
                |this, input, e: &InputEvent, window, cx| match e {
                    InputEvent::PressEnter { .. } => this.install_url(input.clone(), window, cx),
                    _ => cx.notify(),
                },
            ),
            cx.subscribe(&sort_select, |this, _, e: &SelectEvent<Vec<Choice>>, cx| {
                let SelectEvent::Confirm(Some(v)) = e else {
                    return;
                };
                this.sort = if v.as_ref() == "author" {
                    Sort::Author
                } else {
                    Sort::Name
                };
                cx.notify();
            }),
        ];
        let mut gallery = ThemesGallery {
            list: None,
            error: None,
            busy: None,
            sort: Sort::Name,
            mode: None,
            search,
            url,
            sort_select,
            shots: HashMap::new(),
            width: Rc::new(Cell::new(700.)),
            _subscriptions: subs,
        };
        gallery.reload(cx);
        gallery
    }

    /// The list again (installed state from the lock), then any screenshot not yet fetched.
    fn reload(&mut self, cx: &mut Context<Self>) {
        // Debug builds: `WRAITHGRID_THEMES_DEMO=1` shows made-up cards without the network
        // (screenshots still loading, one without any) to look at the gallery headless.
        if cfg!(debug_assertions) && std::env::var_os("WRAITHGRID_THEMES_DEMO").is_some() {
            let demo = |repo: &str, name: &str, installed: bool, update: bool| CommunityTheme {
                repo: repo.into(),
                name: name.into(),
                author: repo.split('/').next().unwrap_or_default().into(),
                version: "1.2.0".into(),
                min_app_version: None,
                description: t!("A calm dark theme with warm accents.").into(),
                modes: vec![ThemeName::Dark, ThemeName::Light],
                installed_id: installed.then(|| format!("{name}-id")),
                installed_version: installed.then(|| "1.1.0".into()),
                update,
                too_new: false,
            };
            self.list = Some(vec![
                demo("ana/ember", "Ember", false, false),
                demo("bo/fjord", "Fjord", true, false),
                demo("cy/moss", "Moss", true, true),
            ]);
            self.shots.insert("bo/fjord".into(), None);
            return cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move {
                    let mut c = COMMUNITY.write().map_err(|e| e.to_string())?;
                    c.list().map_err(|e| e.to_string())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(l) => this.list = Some(l.themes),
                    Err(e) => {
                        this.list = Some(Vec::new());
                        this.error = Some(e);
                    }
                }
                this.fetch_shots(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn fetch_shots(&mut self, cx: &mut Context<Self>) {
        let repos: Vec<String> = self
            .list
            .iter()
            .flatten()
            .map(|t| t.repo.clone())
            .filter(|r| !self.shots.contains_key(r))
            .collect();
        for repo in repos {
            cx.spawn(async move |this, cx| {
                let r = repo.clone();
                let img = cx.background_spawn(async move { shot(&r) }).await;
                let _ = this.update(cx, |this, cx| {
                    this.shots.insert(repo, img);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Installs (or updates) a repository, given as `owner/repo` or its address; then uses it.
    fn install(&mut self, repo: String, cx: &mut Context<Self>) -> Task<()> {
        self.busy = Some(repo.clone());
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_spawn(async move {
                    let Some(repo) = repo_from_url(&repo) else {
                        return Err(t!(
                            "Give a GitHub repository: owner/repo or its github.com address."
                        )
                        .to_string());
                    };
                    let r = COMMUNITY.read().map_err(|e| e.to_string())?.install(&repo);
                    match r {
                        Ok(Ok(id)) => {
                            eprintln!("[wraithgrid] installed community theme {id} from {repo}");
                            Ok(installed(&id))
                        }
                        Ok(Err(e)) => Err(e),
                        Err(_) => Err(t!("Could not install the theme").to_string()),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match r {
                    Err(e) => this.error = Some(e),
                    Ok(t) => {
                        if let Some(t) = t {
                            cx.emit(ThemesGalleryEvent::Use(Box::new(t)));
                        }
                        this.reload(cx);
                    }
                }
                cx.notify();
            });
        })
    }

    fn install_url(
        &mut self,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = input.read(cx).value().trim().to_string();
        if url.is_empty() || self.busy.is_some() {
            return;
        }
        let task = self.install(url, cx);
        cx.spawn_in(window, async move |_, cx| {
            task.await;
            let _ = input.update_in(cx, |i, window, cx| i.set_value("", window, cx));
        })
        .detach();
    }

    fn remove(&mut self, id: String, cx: &mut Context<Self>) {
        let r = match COMMUNITY.read() {
            Ok(c) => match c.uninstall(&id) {
                Ok(true) => Ok(()),
                Ok(false) => Err(t!("Not a community theme.").to_string()),
                Err(_) => Err(t!("Could not remove the theme").to_string()),
            },
            Err(e) => Err(e.to_string()),
        };
        match r {
            Ok(()) => {
                cx.emit(ThemesGalleryEvent::Changed);
                self.reload(cx);
            }
            Err(e) => self.error = Some(e),
        }
        cx.notify();
    }

    fn shown(&self, cx: &App) -> Vec<CommunityTheme> {
        let needle = self.search.read(cx).value().trim().to_lowercase();
        let mut out: Vec<CommunityTheme> = self
            .list
            .iter()
            .flatten()
            .filter(|t| self.mode.is_none_or(|m| t.modes.contains(&m)))
            .filter(|t| {
                needle.is_empty()
                    || format!("{} {} {} {}", t.name, t.author, t.description, t.repo)
                        .to_lowercase()
                        .contains(&needle)
            })
            .cloned()
            .collect();
        let key = |t: &CommunityTheme| match self.sort {
            Sort::Name => t.name.to_lowercase(),
            Sort::Author => t.author.to_lowercase(),
        };
        out.sort_by_key(key);
        out
    }

    fn card(&self, t: &CommunityTheme, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let tx = theme.foreground;
        let (fill, fill2, fa) = (
            theme.foreground.opacity(0.06),
            theme.foreground.opacity(0.105),
            crate::theme::faint(cx),
        );
        // `.btn.sm` in a settings row: 30px, 0 9px, 12px 500; `.gh` no fill and `--mu` until
        // hovered, `.pri` the solid one.
        let small = |id: String, text: String, kind: Btn| {
            div()
                .id(SharedString::from(id))
                .a11y_button(text.clone())
                .flex_none()
                .h(cpx(30.))
                .px(cpx(9.))
                .flex()
                .items_center()
                .rounded(crate::tokens::r2())
                .text_size(cpx(12.))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .map(|d| match kind {
                    Btn::Primary => d
                        .bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .hover(|d| d.bg(theme.primary_hover)),
                    Btn::Plain => d.bg(fill).hover(|d| d.bg(fill2)),
                    Btn::Ghost => d
                        .text_color(theme.muted_foreground)
                        .hover(|d| d.bg(fill).text_color(tx)),
                })
                .child(text)
        };
        // `.ctg-shot`: the card's width at 16:10, `--raise` behind; a loading one shimmers
        // (`.ctg-shot.skel`, polish.css), one without a picture says so.
        let frame = || {
            div()
                .w_full()
                .aspect_ratio(16. / 10.)
                .flex_none()
                .overflow_hidden()
                .rounded_t(cpx(12.))
                .bg(theme.muted)
        };
        let shot: AnyElement = match self.shots.get(&t.repo) {
            None => frame()
                .relative()
                .child(shimmer(
                    SharedString::from(format!("ctg-skel-{}", t.repo)),
                    theme.secondary,
                ))
                .into_any_element(),
            Some(None) => frame()
                .flex()
                .items_center()
                .justify_center()
                .text_size(cpx(12.))
                .text_color(fa)
                .child(t!("No screenshot"))
                .into_any_element(),
            Some(Some(img_src)) => frame()
                .child(
                    img(img_src.clone())
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element(),
        };
        let busy = self.busy.as_deref() == Some(t.repo.as_str());
        let repo = t.repo.clone();
        let action: AnyElement = if t.too_new {
            div()
                .text_size(cpx(13.))
                .text_color(fa)
                .child(t!(
                    "Needs Wraithgrid {min_app_version}",
                    min_app_version = t.min_app_version.clone().unwrap_or_default()
                ))
                .into_any_element()
        } else if t.update || t.installed_id.is_none() {
            let text = if t.update {
                t!("Update")
            } else if busy {
                t!("Installing…")
            } else {
                t!("Install")
            };
            small(
                format!("ctg-install-{}", t.repo),
                text.into(),
                if t.update { Btn::Primary } else { Btn::Plain },
            )
            .when(busy, |d| d.opacity(0.5))
            .when(!busy, |d| {
                d.on_click(
                    cx.listener(move |this, _, _, cx| this.install(repo.clone(), cx).detach()),
                )
            })
            .into_any_element()
        } else {
            let id = t.installed_id.clone().unwrap_or_default();
            small(format!("ctg-use-{}", t.repo), t!("Use").into(), Btn::Plain)
                .on_click(cx.listener(move |_, _, _, cx| {
                    if let Some(t) = installed(&id) {
                        cx.emit(ThemesGalleryEvent::Use(Box::new(t)));
                    }
                }))
                .into_any_element()
        };
        // `.ctg-badge`: 0 7px, a pill, 11px 500: `--ok` on 15% of it; `.up` `--acct` on 16%
        // of the accent.
        let accent = crate::theme::accent(cx);
        let badge = |text: String, up: bool| {
            div()
                .px(cpx(7.))
                .rounded_full()
                .bg(if up {
                    accent.opacity(0.16)
                } else {
                    theme.success.opacity(0.15)
                })
                .text_color(if up { theme.link } else { theme.success })
                .text_size(cpx(12.))
                .font_weight(FontWeight::MEDIUM)
                .child(text)
        };
        let page = format!("https://github.com/{}", t.repo);
        // `.ctg-card` (parts.css): no border, radius 12, `--fill`; it lifts 1px under the
        // pointer.
        div()
            .id(SharedString::from(format!("ctg-{}", t.repo)))
            .role(Role::Group)
            .aria_label(t.name.clone())
            .relative()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .rounded(crate::tokens::r3())
            .bg(fill)
            .overflow_hidden()
            .hover(|d| d.top(px(-1.)))
            .child(shot)
            .child(
                // `.ctg-body`: 10px 12px, 3 apart.
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(cpx(3.))
                    .px(cpx(12.))
                    .py(cpx(10.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(cpx(6.))
                            .text_size(cpx(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t.name.clone())
                            .when(t.update, |d| {
                                d.child(badge(t!("Update {version}", version = t.version), true))
                            })
                            .when(!t.update && t.installed_id.is_some(), |d| {
                                d.child(badge(t!("Installed").into(), false))
                            }),
                    )
                    // `.ctg-by`: 12px `--fa`; `.ctg-ds`: 12.5px `--mu`, 1.45.
                    .child(
                        div()
                            .text_size(cpx(12.))
                            .text_color(fa)
                            .child(t!("by {author}", author = t.author)),
                    )
                    .when(!t.description.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(cpx(13.))
                                .line_height(relative(1.45))
                                .text_color(theme.muted_foreground)
                                .child(t.description.clone()),
                        )
                    })
                    // `.ctg-tags`: 4 apart, 2 down; a tag (parts.css) a `--fill` chip, 11px
                    // `--mu`; the version 12px `--fa` at the end.
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(cpx(4.))
                            .mt(cpx(2.))
                            .children(t.modes.iter().map(|m| {
                                div()
                                    .px(cpx(6.))
                                    .rounded(crate::tokens::r2())
                                    .bg(fill)
                                    .text_size(cpx(12.))
                                    .text_color(theme.muted_foreground)
                                    .child(m.as_str())
                            }))
                            .child(div().ml_auto().text_size(cpx(12.)).text_color(fa).child(
                                format!("v{}", t.installed_version.as_ref().unwrap_or(&t.version)),
                            )),
                    ),
            )
            // `.ctg-ft`: 8px 10px, 6 apart, a hairline over it, Repository at the left; it
            // wraps when a narrow card can't hold three buttons.
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(cpx(6.))
                    .px(cpx(10.))
                    .py(cpx(8.))
                    .border_t_1()
                    .border_color(theme.foreground.opacity(0.08))
                    .child(
                        small(
                            format!("ctg-repo-{}", t.repo),
                            t!("Repository").into(),
                            Btn::Ghost,
                        )
                        .on_click(move |_, _, cx| cx.open_url(&page)),
                    )
                    .child(div().flex_1())
                    .when_some(t.installed_id.clone(), |d, id| {
                        d.child(
                            small(
                                format!("ctg-remove-{}", t.repo),
                                t!("Remove").into(),
                                Btn::Ghost,
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.remove(id.clone(), cx)),
                            ),
                        )
                    })
                    .child(action),
            )
    }
}

impl EventEmitter<ThemesGalleryEvent> for ThemesGallery {}

impl Render for ThemesGallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tx = theme.foreground;
        let hint = |text: String| {
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(text)
        };
        let modes = [
            (None, t!("All")),
            (Some(ThemeName::Dark), t!("Dark")),
            (Some(ThemeName::Light), t!("Light")),
        ];
        let (fill, fill2) = (
            theme.foreground.opacity(0.06),
            theme.foreground.opacity(0.105),
        );
        // `.ted-seg` (parts.css): no borders, radius 8, 3px 10px, 12.5px `--mu`; the chosen
        // one `--fill2`, the others `--fill` under the pointer.
        let seg = div()
            .id("ctg-show")
            .role(Role::RadioGroup)
            .aria_label(t!("Show"))
            .flex()
            .gap(cpx(4.))
            .children(modes.into_iter().map(|(m, label)| {
                let on = self.mode == m;
                div()
                    .id(SharedString::from(format!("ctg-mode-{label}")))
                    .role(Role::RadioButton)
                    .aria_label(label)
                    .aria_toggled(if on { Toggled::True } else { Toggled::False })
                    .px(cpx(10.))
                    .py(cpx(3.))
                    .rounded(crate::tokens::r2())
                    .text_size(cpx(13.))
                    .cursor_pointer()
                    .text_color(if on {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .when(on, |d| d.bg(fill2))
                    .when(!on, |d| {
                        d.child(crate::motion::glow(None, fill, crate::tokens::r2()))
                            .hover(|d| d.text_color(tx))
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.mode = m;
                        cx.notify();
                    }))
            }));
        // `.btn` (parts.css, in a settings row): 30px, 0 13px, radius 8, 13px 500, `--fill`;
        // `ghost`: no fill and `--mu` until hovered.
        let button = |id: &'static str, text: &'static str, enabled: bool, ghost: bool| {
            div()
                .id(id)
                .a11y_button(text)
                .flex_none()
                .h(cpx(30.))
                .px(cpx(13.))
                .flex()
                .items_center()
                .rounded(crate::tokens::r2())
                .text_size(cpx(13.))
                .font_weight(FontWeight::MEDIUM)
                .when(!ghost, |d| d.bg(fill))
                .when(ghost, |d| d.text_color(theme.muted_foreground))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .child(crate::motion::glow(
                            None,
                            if ghost { fill } else { fill2 },
                            cpx(8.),
                        ))
                        .hover(|d| d.text_color(tx))
                })
                .when(!enabled, |d| d.opacity(0.5))
                .child(text)
        };

        let tools = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(cpx(8.))
            .child(
                field_box(fill).child(
                    Input::new(&self.search)
                        .appearance(false)
                        .small()
                        .aria_label(t!("Search community themes")),
                ),
            )
            .child(
                div()
                    .w(cpx(110.))
                    .child(Select::new(&self.sort_select).small()),
            )
            .child(seg)
            .child(
                button("ctg-close", t!("Close"), true, true)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ThemesGalleryEvent::Close))),
            );
        // `.ctg-grid`: `repeat(auto-fill, minmax(220px, 1fr))`, 12 apart, in the gallery's
        // width less its 14px padding.
        let cols = crate::settings::logic::grid_cols(self.width.get() - 28., 220., 12., None);

        let shown = self.shown(cx);
        let body: AnyElement = match &self.list {
            None => hint(t!("Loading the community list…").into()).into_any_element(),
            Some(list) if shown.is_empty() && self.error.is_none() => hint(if list.is_empty() {
                t!("No community themes yet.").into()
            } else {
                t!("No theme matches.").into()
            })
            .into_any_element(),
            Some(_) => div()
                .grid()
                .grid_cols(cols)
                .gap(cpx(12.))
                .children(shown.iter().map(|t| self.card(t, cx)))
                .into_any_element(),
        };

        let url_set = !self.url.read(cx).value().trim().is_empty();
        let can_install = url_set && self.busy.is_none();
        let url = self.url.clone();
        let form = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                field_box(fill).child(
                    Input::new(&self.url)
                        .appearance(false)
                        .small()
                        .aria_label(t!("Theme repository address")),
                ),
            )
            .child(
                button(
                    "ctg-url-install",
                    t!("Install from GitHub"),
                    can_install,
                    false,
                )
                .when(can_install, |d| {
                    d.on_click(cx.listener(move |this, _, window, cx| {
                        this.install_url(url.clone(), window, cx)
                    }))
                }),
            );

        let width = self.width.clone();
        let measure = canvas(
            move |b, window, _| {
                let zoom = f32::from(window.rem_size()) / 16.;
                let w = f32::from(b.size.width) / zoom.max(0.1);
                if (width.replace(w) - w).abs() >= 1. {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        // `.ctg` (parts.css): no popover frame (border, radius, panel) any more; 14px inside,
        // 12 apart, 4 above and 8 below.
        div()
            .id("ctg")
            .role(Role::Region)
            .aria_label(t!("Community themes"))
            .relative()
            .flex()
            .flex_col()
            .gap(cpx(12.))
            .mt(cpx(4.))
            .mb(cpx(8.))
            .p(cpx(14.))
            .child(measure)
            .child(tools)
            .when_some(self.error.clone(), |d, e| {
                d.child(
                    div()
                        .px(cpx(10.))
                        .py_2()
                        .rounded(crate::tokens::r2())
                        .border_1()
                        .border_color(theme.danger.opacity(0.45))
                        .bg(theme.danger.opacity(0.08))
                        .text_size(rems(0.8125))
                        .child(e),
                )
            })
            .child(body)
            .child(form)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{}\u{a0}", t!("Themes are data only — colors, fonts and shapes — checked before they install. Make your own from the")))
                    .child(
                        div()
                            .id("ctg-template")
                            .a11y_button(t!("theme template"))
                            .cursor_pointer()
                            .text_color(theme.link)
                            .hover(|d| d.underline())
                            .child(t!("theme template"))
                            .on_click(|_, _, cx| cx.open_url(TEMPLATE)),
                    )
                    .child("."),
            )
    }
}
