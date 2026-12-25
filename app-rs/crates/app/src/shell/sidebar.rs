//! The sidebar (`Sidebar.tsx`): New chat / Search / Scheduled, the Usage block (#75), projects
//! as dropdowns of their chats (#67, #87) with their right-click menu (rename inline, icon,
//! where it runs, delete), and the footer's account switcher (#49). Collapsed it is an icon
//! rail; below 900 px the rail opens the full sidebar as a drawer. The edge drags to resize and
//! double-click resets (#88). Also project icons and their picker (#80, `ProjectIcon`,
//! `ProjectIconPicker`), provider marks (`ProviderLogo`, `AccountIcon`) and the menus
//! (`ContextMenu`). Icon sets are bundled (`assets/`), never read from config or the network.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use crate::keymap::bindings;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use wraithgrid_core::config::{Pane, Workspace};
use wraithgrid_core::paths::{home_dir, resolve_user_path};
use wraithgrid_core::shortcuts::Binding;
use wraithgrid_core::types::{
    AutoSwitchMode, ShortcutId, SIDEBAR_WIDTH_DEFAULT, SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN,
};

use super::icons::{glyph, hex, svg_image, z, Glyph};
use super::menu::MenuItem;
use super::{pane_label, Shell};
use crate::a11y::A11y as _;
use crate::team_section::team_pane_ids;

mod cards;
mod chats;
pub(super) use chats::UNDO_MS;
mod reorder;

/// Below this window width (CSS px, so zoom counts) the sidebar folds to its rail.
const NARROW_PX: f32 = 900.0;
const RAIL_W: f32 = 52.0;
const DEFAULT_ICON: &str = "ms:folder";
/// Enough icons to browse; typing finds the rest.
const PICKER_MAX: usize = 140;
/// The icon picker's grid columns (`.pip-grid`).
const PICKER_COLS: usize = 7;

/// `--side-t`: the fold's width and its content's fade (sidebar.css).
const SIDE_T: u64 = 120;

/// How far a fold has gone (0..1, linear); 1 at once with motion off or reduced.
fn slide_x(at: std::time::Instant) -> f32 {
    match crate::motion::ms(SIDE_T) {
        Some(d) => (at.elapsed().as_secs_f32() / d.as_secs_f32()).min(1.),
        None => 1.,
    }
}

/// How far a fold has gone (0..1), eased like the CSS (`--side-ease`).
fn slide_t(at: std::time::Instant) -> f32 {
    let x = slide_x(at);
    if x >= 1. {
        1.
    } else {
        (crate::motion::ui_ease())(x)
    }
}

/// The sidebar's own state, kept on the shell.
#[derive(Default)]
pub(super) struct SidebarState {
    /// Folding or unfolding: when it started, and the widths it goes between (`.side`'s
    /// `transition: width 120ms cubic-bezier(0.2, 0, 0, 1)`).
    slide: Option<(std::time::Instant, f32, f32)>,
    /// Whether it was folded last frame, to notice a toggle.
    was_collapsed: Option<bool>,
    menu: Option<Menu>,
    rename: Option<Rename>,
    picker: Option<Picker>,
    /// The full sidebar over the content in a narrow window.
    drawer: bool,
    /// The width while the edge is dragged (CSS px); saved on release.
    drag_width: Option<f32>,
    /// The focused chat's project last frame: when it changes, its dropdown opens.
    focus_ws: Option<String>,
    /// `view:project`: the drawer closes when it changes.
    place: String,
    /// When each pane was last seen working (`activeAt`, ms).
    pub(super) active_at: HashMap<String, i64>,
    /// Where each project row was drawn, for its menu opened from the keyboard.
    row_bounds: std::rc::Rc<std::cell::RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// Pinned, settled and snoozed chats: the chat menu, open groups and Undo (`chats.rs`).
    places: chats::Places,
    /// Projects arranged by hand (`reorder.rs`).
    reorder: reorder::Reorder,
    /// Each project row's keyboard focus (Alt+↑/↓ move the focused one).
    row_focus: HashMap<String, FocusHandle>,
    /// Each chat row's keyboard focus: the row, and the row with its buttons (#231).
    chat_focus: HashMap<String, (FocusHandle, FocusHandle)>,
    /// The chat rows drawn last frame, and the one holding the keyboard (its buttons show).
    chats_drawn: Vec<String>,
    focus_row: Option<String>,
    /// The whole sidebar (`aside.side`), for F6.
    area: Option<FocusHandle>,
}

struct Menu {
    kind: MenuKind,
    at: Point<Pixels>,
    /// The two-step delete was clicked once.
    confirm: bool,
}

#[derive(PartialEq)]
enum MenuKind {
    Project(String),
    Accounts,
}

struct Rename {
    ws: String,
    input: Entity<InputState>,
    _sub: Subscription,
}

struct Picker {
    ws: String,
    general: bool,
    query: Entity<InputState>,
    suggested: Vec<String>,
    /// The grid, for the arrow keys; `cursor` is the cell they are on (suggested, then shown).
    grid: FocusHandle,
    cursor: usize,
    scroll: ScrollHandle,
    _sub: Subscription,
}

/// What a menu item does.
#[derive(Clone)]
pub(super) enum Act {
    NewChat(String),
    NewWindow(String),
    Preview(String),
    /// Run a project action (project, action) in a new terminal (#226).
    RunAction(String, String),
    StartTeam(String),
    StopTeam(String),
    Rename(String),
    Icon(String),
    RunOn(String, Option<String>),
    /// Move to this place (Move to top / up / down).
    Move(String, usize),
    Delete(String),
    Accounts,
    Usage,
    Running,
    Settings,
    /// The Wraithgrid account's rows (`account.rs`).
    Cloud(super::account::CloudAct),
}

/// The edge being dragged.
#[derive(Clone)]
struct SideResize;

impl Render for SideResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The theme's colors under the CSS names the Electron styles use.
#[derive(Clone, Copy)]
pub(super) struct Pal {
    pub tx: Hsla,
    pub mu: Hsla,
    pub fa: Hsla,
    pub line: Hsla,
    pub line2: Hsla,
    pub sel: Hsla,
    pub hover: Hsla,
    pub raise: Hsla,
    pub ok: Hsla,
    pub warn: Hsla,
    pub err: Hsla,
    pub acc: Hsla,
    /// `--acct`: the accent as text, readable on the frame (focus rings).
    pub acct: Hsla,
    pub panel: Hsla,
    pub side: Hsla,
    pub bg: Hsla,
    /// The accent fill of a primary button, its hover, and the text on it.
    pub acc_fill: Hsla,
    pub acc_fill_hover: Hsla,
    pub on_acc: Hsla,
}

/// A sidebar row's hover and current fills, as alphas of the text colour: 5.5% / 9%, or in
/// the lane layout 8% / 11% (`lane.css`).
pub(super) fn row_fills(lane: bool) -> (f32, f32) {
    if lane {
        (0.08, 0.11)
    } else {
        (0.055, 0.09)
    }
}

pub(super) fn pal(cx: &App) -> Pal {
    let t = cx.theme();
    Pal {
        tx: t.foreground,
        mu: t.muted_foreground,
        fa: t.muted_foreground.opacity(0.72),
        line: t.border,
        line2: t.input,
        sel: t.list_active,
        hover: t.secondary,
        raise: t.muted,
        ok: t.success,
        warn: t.warning,
        err: t.danger,
        acc: t.ring,
        acct: t.link,
        panel: t.popover,
        side: t.sidebar,
        bg: t.background,
        acc_fill: t.primary,
        acc_fill_hover: t.primary_hover,
        on_acc: t.primary_foreground,
    }
}

// ---- Icons ------------------------------------------------------------------------------

struct SvgIcon {
    body: String,
    width: f64,
    height: f64,
}

fn svg_icon(i: &serde_json::Value, width: f64, height: f64) -> Option<SvgIcon> {
    Some(SvgIcon {
        body: i["body"].as_str()?.into(),
        width: i["width"].as_f64().unwrap_or(width),
        height: i["height"].as_f64().unwrap_or(height),
    })
}

/// Iconify-style sets as `set:name` → icon.
fn parse_icons(json: &str) -> HashMap<String, SvgIcon> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let mut out = HashMap::new();
    for (set, s) in v.as_object().into_iter().flatten() {
        let w = s["width"].as_f64().unwrap_or(16.0);
        let h = s["height"].as_f64().unwrap_or(16.0);
        for (name, i) in s["icons"].as_object().into_iter().flatten() {
            if let Some(icon) = svg_icon(i, w, h) {
                out.insert(format!("{set}:{name}"), icon);
            }
        }
    }
    out
}

/// The bundled sets (#80): `dev` devicon logos, `ms` Material Symbols, `mit` Material Icon
/// Theme (MIT, its `folder-*` icons left out as the picker hides them).
fn project_icons() -> &'static HashMap<String, SvgIcon> {
    static ICONS: OnceLock<HashMap<String, SvgIcon>> = OnceLock::new();
    ICONS.get_or_init(|| parse_icons(include_str!("../../assets/project-icons.json")))
}

/// Offline provider marks (`provider-logos.json`, docs/PROVIDER-LOGOS.md).
fn provider_logos() -> &'static HashMap<String, SvgIcon> {
    static LOGOS: OnceLock<HashMap<String, SvgIcon>> = OnceLock::new();
    LOGOS.get_or_init(|| {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../../assets/provider-logos.json"))
                .unwrap_or_default();
        v.as_object()
            .into_iter()
            .flatten()
            .filter_map(|(cli, logo)| Some((cli.clone(), svg_icon(logo, 16.0, 16.0)?)))
            .collect()
    })
}

/// `PROJECT_ICON_ID`: `mit|dev|ms` and a lower-case name.
fn valid_icon_id(id: &str) -> bool {
    let Some((set, name)) = id.split_once(':') else {
        return false;
    };
    matches!(set, "mit" | "dev" | "ms")
        && (1..=48).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The bundled icon of a saved id; None (the outlined folder) for none or an unknown one.
fn chosen_icon(id: &str) -> Option<&'static SvgIcon> {
    (id != DEFAULT_ICON && valid_icon_id(id))
        .then(|| project_icons().get(id))
        .flatten()
}

fn svg_of(icon: &SvgIcon, color: Hsla) -> String {
    svg_sized(icon, color, 32.)
}

/// `svg_of` declared at `size` px: GPUI draws images at 2×, so a 16px mark shrinks 2:1.
fn svg_sized(icon: &SvgIcon, color: Hsla, size: f32) -> String {
    let (c, _) = hex(color);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{size:.0}" height="{size:.0}" viewBox="0 0 {} {}">{}</svg>"#,
        icon.width,
        icon.height,
        icon.body.replace("currentColor", &c)
    )
}

/// A project's icon in its own colours (`ProjectIcon`); the outlined folder (`.pj-icon.plain`)
/// when it has none or an unknown one.
pub(super) fn project_icon(id: &str, size: f32, color: Hsla) -> AnyElement {
    match chosen_icon(id) {
        Some(icon) => img(svg_image(svg_sized(icon, color, size)))
            .size(z(size))
            .flex_none()
            .into_any_element(),
        None => glyph(Glyph::Folder, size, color, color).into_any_element(),
    }
}

/// `iconLabel`: `mit:react-ts` → `react ts`.
fn icon_label(id: &str) -> String {
    id.split_once(':').map_or(id, |(_, n)| n).replace('-', " ")
}

/// A name's first letter in a quiet circle (`Initial`).
fn initial(name: &str, size: f32, p: &Pal) -> Div {
    let letter = name
        .trim()
        .chars()
        .next()
        .map_or("?".to_string(), |c| c.to_uppercase().to_string());
    div()
        .size(z(size))
        .flex_none()
        .rounded_full()
        .bg(p.raise)
        .border_1()
        .border_color(p.line)
        .flex()
        .items_center()
        .justify_center()
        .text_size(z((size * 0.48).round()))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.mu)
        .child(letter)
}

/// A CLI's mark (`ProviderLogo`), else the name's letter.
pub(super) fn provider_logo(cli: &str, name: &str, size: f32, p: &Pal) -> AnyElement {
    match provider_logos().get(cli) {
        Some(logo) => img(svg_image(svg_of(logo, p.tx)))
            .size(z(size))
            .flex_none()
            .into_any_element(),
        None => initial(name, size, p).into_any_element(),
    }
}

// ---- Working icons ----------------------------------------------------------------------

/// The frame of `ui-icon-pop` (1600ms, `chat_view/working.rs`) showing now. Every working
/// icon in the sidebar reads this one clock, so they turn together and no row keeps a timer
/// of its own. None with motion off or reduced.
fn pop_now() -> Option<(usize, std::time::Duration)> {
    use crate::chat_view::working::FRAMES;
    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();
    let period = crate::motion::ms(1600)?.as_secs_f64();
    let step = period / FRAMES as f64;
    let at = EPOCH
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64();
    let frame = ((at % period) / step) as usize;
    let wait = step - at % step;
    Some((
        frame.min(FRAMES - 1),
        std::time::Duration::from_secs_f64(wait.max(0.001)),
    ))
}

type PopImages =
    std::cell::RefCell<HashMap<(usize, String, u32, usize), Option<std::sync::Arc<RenderImage>>>>;

thread_local! {
    /// A redraw for the next frame is on its way.
    static POP_TICK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Each icon's frames, drawn once and at once (an `Image` loads in the background and
    /// would blink empty the first time round): (icon, colour, size, frame).
    static POP_IMAGES: PopImages = std::cell::RefCell::new(HashMap::new());
}

/// Asks for the window to redraw at the next frame of the pop, only while the icon it sits
/// on is on screen (a closed list, a scrolled-away row or another page draw nothing). One
/// redraw serves every icon; a window already animating draws them on its own frames.
fn pop_tick(wait: std::time::Duration) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            if !window.content_mask().bounds.intersects(&bounds) || POP_TICK.get() {
                return;
            }
            POP_TICK.set(true);
            let handle = window.window_handle();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(wait).await;
                POP_TICK.set(false);
                let _ = handle.update(cx, |_, window, _| window.refresh());
            })
            .detach();
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// A working icon (`.side-chat.busy .provider-logo`, `.proj.working .pj-icon`,
/// `.rail-ws.working .pj-icon`, ui.css): its parts pop and turn about its centre. `icon`
/// None is the outlined folder. Still with motion off or reduced.
fn turning(
    icon: Option<&'static SvgIcon>,
    size: f32,
    declared: f32,
    color: Hsla,
    cx: &App,
) -> Option<AnyElement> {
    let (frame, wait) = pop_now()?;
    let el = div().relative().flex_none().size(z(size));
    let el = match icon {
        Some(icon) => {
            let (c, _) = hex(color);
            let key = (
                icon as *const SvgIcon as usize,
                c.clone(),
                declared.to_bits(),
                frame,
            );
            let image = POP_IMAGES.with(|m| {
                m.borrow_mut()
                    .entry(key)
                    .or_insert_with(|| {
                        let body = icon.body.replace("currentColor", &c);
                        let svg = crate::chat_view::working::pop_svg(
                            &body,
                            icon.width,
                            icon.height,
                            frame,
                            declared * 1.5,
                        );
                        Image::from_bytes(ImageFormat::Svg, svg.into_bytes())
                            .to_image_data(cx.svg_renderer())
                            .ok()
                    })
                    .clone()
            })?;
            el.child(
                img(image)
                    .absolute()
                    .left(z(-size / 4.))
                    .top(z(-size / 4.))
                    .size(z(size * 1.5)),
            )
        }
        None => {
            let (scale, turn) = crate::chat_view::working::pop_at(
                frame as f32 / crate::chat_view::working::FRAMES as f32,
            );
            el.child(
                glyph(Glyph::Folder, size, color, color).with_transformation(
                    Transformation::scale(gpui_kit::size(scale, scale))
                        .with_rotation(radians(turn.to_radians())),
                ),
            )
        }
    };
    Some(el.child(pop_tick(wait)).into_any_element())
}

/// `provider_logo` turning while its chat works.
fn turning_logo(cli: &str, name: &str, size: f32, p: &Pal, cx: &App) -> AnyElement {
    provider_logos()
        .get(cli)
        .and_then(|logo| turning(Some(logo), size, 32., p.tx, cx))
        .unwrap_or_else(|| provider_logo(cli, name, size, p))
}

/// `project_icon` turning while its project works.
fn turning_project_icon(id: &str, size: f32, color: Hsla, cx: &App) -> AnyElement {
    turning(chosen_icon(id), size, size, color, cx).unwrap_or_else(|| project_icon(id, size, color))
}

/// The letter with the CLI's mark on its corner (`AccountAvatar`).
fn avatar(cli: &str, name: &str, size: f32, p: &Pal) -> Div {
    div()
        .relative()
        .flex_none()
        .child(initial(name, size, p))
        .child(
            div()
                .absolute()
                .right(z(-3.))
                .bottom(z(-3.))
                .child(provider_logo(cli, name, 12., p)),
        )
}

// ---- Shortcut hints ---------------------------------------------------------------------

/// `chord`: `Ctrl+Shift+N`, or `⌘⇧N` on a Mac.
pub(super) fn chord(parts: &[&str]) -> String {
    let mac = cfg!(target_os = "macos");
    let parts: Vec<&str> = parts
        .iter()
        .map(|k| match (*k, mac) {
            ("mod", true) => "⌘",
            ("shift", true) => "⇧",
            ("alt", true) => "⌥",
            ("mod", false) => "Ctrl",
            ("shift", false) => "Shift",
            ("alt", false) => "Alt",
            (k, _) => k,
        })
        .collect();
    parts.join(if mac { "" } else { "+" })
}

/// `bindingHint`: a rebindable shortcut as its keys.
pub(super) fn binding_hint(b: &Binding) -> String {
    let key = match b.code.as_str() {
        "Slash" => "/".to_string(),
        code => code
            .trim_start_matches("Key")
            .trim_start_matches("Digit")
            .to_string(),
    };
    let mut parts = vec!["mod"];
    if b.shift {
        parts.push("shift");
    }
    if b.alt {
        parts.push("alt");
    }
    parts.push(&key);
    chord(&parts)
}

// ---- Small pure helpers -----------------------------------------------------------------

/// `ago`: `now`, `5m`, `3h`, `2d`, `4w`.
fn ago(then: i64, now: i64) -> String {
    let s = ((now - then) / 1000).max(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        86_400..=604_799 => format!("{}d", s / 86_400),
        _ => format!("{}w", s / 604_800),
    }
}

/// When a window resets: the time today, else the weekday (`13:40`, `Mon`).
fn reset_label(at: i64, now: i64) -> String {
    use chrono::TimeZone;
    let Some(t) = chrono::Local.timestamp_millis_opt(at).single() else {
        return String::new();
    };
    if at - now < 20 * 3_600_000 {
        t.format("%H:%M").to_string()
    } else {
        t.format("%a").to_string()
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A project's chat count, else its History, else none (`WorkspaceRow`).
fn chat_count(w: &Workspace) -> String {
    match (w.panes.len(), w.history.len()) {
        (0, 0) => "No chats yet".into(),
        (0, h) => format!("{h} in history"),
        (n, _) => plural(n, "chat", "chats"),
    }
}

/// The last part of a folder path.
fn folder_name(cwd: &str) -> String {
    cwd.split(['/', '\\'])
        .rfind(|s| !s.is_empty())
        .unwrap_or(cwd)
        .to_string()
}

const MARKER_FILES: [&str; 14] = [
    "composer.json",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "package.json",
    "Cargo.toml",
    "go.mod",
    "pyproject.toml",
    "requirements.txt",
    "pubspec.yaml",
    "Gemfile",
    "Dockerfile",
    "compose.yaml",
    "docker-compose.yml",
];

/// package.json dependencies → icon, first match wins (frameworks before their base).
const NODE_DEPS: [(&str, &str); 10] = [
    ("next", "dev:nextjs"),
    ("nuxt", "mit:nuxt"),
    ("@angular/core", "mit:angular"),
    ("svelte", "mit:svelte"),
    ("astro", "mit:astro"),
    ("electron", "dev:electron"),
    ("@tauri-apps/api", "mit:tauri"),
    ("vue", "mit:vue"),
    ("react", "mit:react"),
    ("vite", "mit:vite"),
];

/// Icons that fit a project, best first, from its marker files' text (`suggestProjectIcons`;
/// a file too big to read is present with no text).
fn suggest_icons(files: &HashMap<&str, String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |id: &str| {
        if !out.iter().any(|o| o == id) {
            out.push(id.into());
        }
    };
    let has = |f: &str| files.contains_key(f);
    let text = |f: &str| files.get(f).map_or("", String::as_str);
    if has("composer.json") {
        add(if text("composer.json").contains("laravel/framework") {
            "mit:laravel"
        } else {
            "mit:php"
        });
    }
    let jvm = format!(
        "{}{}{}",
        text("pom.xml"),
        text("build.gradle"),
        text("build.gradle.kts")
    );
    if jvm.contains("spring-boot") || jvm.contains("org.springframework") {
        add("dev:spring");
    }
    if text("build.gradle.kts").contains("kotlin") || text("build.gradle").contains("kotlin") {
        add("mit:kotlin");
    }
    if has("pom.xml") || has("build.gradle") || has("build.gradle.kts") {
        add("mit:java");
    }
    if has("package.json") {
        let pkg: serde_json::Value = serde_json::from_str(text("package.json")).unwrap_or_default();
        let dep = |name: &str| {
            ["devDependencies", "dependencies"]
                .iter()
                .any(|k| pkg[k].as_object().is_some_and(|o| o.contains_key(name)))
        };
        for (name, id) in NODE_DEPS {
            if dep(name) {
                add(id);
            }
        }
        add(if dep("typescript") {
            "mit:typescript"
        } else {
            "mit:nodejs"
        });
    }
    if has("Cargo.toml") {
        add("mit:rust");
    }
    if has("go.mod") {
        add("mit:go");
    }
    let py = format!("{}{}", text("pyproject.toml"), text("requirements.txt")).to_lowercase();
    if py.contains("django") {
        add("mit:django");
    }
    if has("pyproject.toml") || has("requirements.txt") {
        add("mit:python");
    }
    if has("pubspec.yaml") {
        add("dev:flutter");
    }
    if text("Gemfile").contains("rails") {
        add("mit:ruby");
    }
    if has("Dockerfile") || has("compose.yaml") || has("docker-compose.yml") {
        add("mit:docker");
    }
    out
}

/// The project folder's top-level marker files, small ones read (main's `projectSuggestIcons`).
fn read_markers(dir: &Path) -> HashMap<&'static str, String> {
    MARKER_FILES
        .iter()
        .filter_map(|f| {
            let p = dir.join(f);
            let meta = std::fs::metadata(&p).ok().filter(|m| m.is_file())?;
            let text = if meta.len() <= 256 * 1024 {
                std::fs::read_to_string(&p).unwrap_or_default()
            } else {
                String::new()
            };
            Some((*f, text))
        })
        .collect()
}

/// Where an arrow key moves the picker's cursor over `len` cells (`ProjectIconPicker`'s
/// `move`): one cell left/right, a row of 7 up/down, kept inside the list.
fn picker_step(cursor: usize, len: usize, key: &str) -> Option<usize> {
    let step: isize = match key {
        "right" => 1,
        "left" => -1,
        "down" => PICKER_COLS as isize,
        "up" => -(PICKER_COLS as isize),
        _ => return None,
    };
    (len > 0).then(|| (cursor as isize + step).clamp(0, len as isize - 1) as usize)
}

/// The picker's icons for a tab, filtered (`iconNames`, sorted by name).
fn picker_icons(general: bool, query: &str) -> Vec<String> {
    let q = query
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-");
    let mut ids: Vec<&String> = project_icons()
        .keys()
        .filter(|id| {
            if general {
                id.starts_with("ms:")
            } else {
                id.starts_with("dev:") || id.starts_with("mit:")
            }
        })
        .collect();
    ids.sort_by(|a, b| {
        let n = |s: &str| s.split_once(':').map_or("", |(_, n)| n).to_string();
        n(a).cmp(&n(b)).then(a.cmp(b))
    });
    ids.into_iter()
        .filter(|id| q.is_empty() || id.split_once(':').is_some_and(|(_, n)| n.contains(&q)))
        .take(PICKER_MAX)
        .cloned()
        .collect()
}

// ---- The sidebar ------------------------------------------------------------------------

impl Shell {
    /// `view` in the Electron store: what the main area shows.
    pub(super) fn side_view(&self) -> &'static str {
        if self.settings_view.is_some() {
            "settings"
        } else if self.accounts_view.is_some() {
            "accounts"
        } else if self.usage_view.is_some() {
            "usage"
        } else if self.mods_view.is_some() {
            "mods"
        } else if self.scheduled_view.is_some() {
            "scheduled"
        } else if self.project_view.is_some() {
            "project"
        } else if self.running.view.is_some() {
            "running"
        } else if self.race_view.is_some() {
            "race"
        } else {
            "grid"
        }
    }

    /// The lane layout (`lane.css`, Carbon's own; or Appearance → Chat layout): sidebar rows
    /// are 32px with 7px corners, the hover fill 8% and the current row 11% of the text.
    pub(super) fn side_lane(&self, cx: &App) -> bool {
        let prefs = &self.config().settings.prefs;
        crate::theme::lane_layout(wraithgrid_core::prefs::text(prefs, "chatLayout"), cx)
    }

    /// Back to the panes (`setView('grid')`).
    pub(super) fn side_show_grid(&mut self) {
        self.settings_view = None;
        self.accounts_view = None;
        self.usage_view = None;
        self.mods_view = None;
        self.scheduled_view = None;
        self.project_view = None;
        self.running.view = None;
        self.race_view = None;
    }

    /// Per frame: who was working, the focused chat's project opening its dropdown, and the
    /// drawer closing once you go somewhere.
    fn side_sync(&mut self, cx: &mut Context<Self>) {
        // Another screen opened over the Running page: it goes (it is not under them).
        if self.running.view.is_some() && self.side_view() != "running" {
            self.running.view = None;
        }
        self.places_tick(cx);
        let now = wraithgrid_usage::now_ms();
        let busy: Vec<String> = self
            .config()
            .workspaces
            .iter()
            .flat_map(|w| &w.panes)
            .filter(|p| {
                matches!(
                    self.pane_status(&p.id),
                    Some("running" | "background" | "approval")
                )
            })
            .map(|p| p.id.clone())
            .collect();
        for id in busy {
            self.sidebar.active_at.insert(id, now);
        }
        let focus_ws = self.focused.as_ref().and_then(|f| {
            self.config()
                .workspaces
                .iter()
                .find(|w| w.panes.iter().any(|p| &p.id == f))
                .map(|w| w.id.clone())
        });
        if focus_ws != self.sidebar.focus_ws {
            self.sidebar.focus_ws = focus_ws.clone();
            if let Some(ws) = focus_ws {
                if !self.config().settings.sidebar_open_projects.contains(&ws) {
                    self.update(cx, |c| c.settings.sidebar_open_projects.push(ws));
                }
            }
        }
        let place = format!("{}:{}", self.side_view(), self.config().active_workspace);
        if place != self.sidebar.place {
            self.sidebar.place = place;
            self.sidebar.drawer = false;
        }
    }

    /// The whole sidebar's focus (F6 asks whether the keyboard is in it).
    pub(super) fn sidebar_area(&self) -> Option<FocusHandle> {
        self.sidebar.area.clone()
    }

    /// F6 into the sidebar: the focused chat's row (`aria-current`), else the open project's
    /// row, else the sidebar's first Tab stop.
    pub(super) fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let zoom = self.config().settings.ui_zoom as f32;
        let narrow = f32::from(window.viewport_size().width) / zoom < NARROW_PX;
        let full = !narrow && !self.config().settings.sidebar_collapsed;
        let chat = self
            .focused
            .as_ref()
            .filter(|id| self.sidebar.chats_drawn.contains(id))
            .and_then(|id| self.sidebar.chat_focus.get(id))
            .map(|(_, row)| row.clone());
        let active = self.config().active_workspace.clone();
        let project = full
            .then(|| self.sidebar.row_focus.get(&active).cloned())
            .flatten();
        if let Some(h) = chat.or(project) {
            return window.focus(&h, cx);
        }
        if let Some(area) = self.sidebar.area.clone() {
            window.focus(&area, cx);
            window.focus_next(cx);
            if !area.contains_focused(window, cx) {
                window.focus(&area, cx);
            }
        }
    }

    pub(super) fn toggle_sidebar(&mut self, narrow: bool, cx: &mut Context<Self>) {
        if narrow {
            self.sidebar.drawer = !self.sidebar.drawer;
            cx.notify();
        } else {
            self.update(cx, |c| {
                c.settings.sidebar_collapsed = !c.settings.sidebar_collapsed
            });
        }
    }

    /// Opens or closes a project's chat list, saved in `sidebarOpenProjects`.
    fn set_project_open(&mut self, id: &str, open: bool, cx: &mut Context<Self>) {
        let ids: HashSet<String> = self
            .config()
            .workspaces
            .iter()
            .map(|w| w.id.clone())
            .collect();
        let mut kept: Vec<String> = self
            .config()
            .settings
            .sidebar_open_projects
            .iter()
            .filter(|x| *x != id && ids.contains(*x))
            .cloned()
            .collect();
        if open {
            kept.push(id.into());
        }
        self.update(cx, |c| c.settings.sidebar_open_projects = kept);
    }

    fn side_new_chat(&mut self, ws: String, window: &mut Window, cx: &mut Context<Self>) {
        self.select_workspace(ws, cx);
        self.open_new_pane(window, cx);
    }

    /// The sidebar, its resize edge, the narrow window's drawer and its menus and dialogs.
    pub(super) fn render_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.side_sync(cx);
        // Focus anywhere in a chat row (the row or one of its buttons) shows its buttons.
        self.sidebar.focus_row = self
            .sidebar
            .chat_focus
            .iter()
            .find(|(_, (wrap, _))| wrap.contains_focused(window, cx))
            .map(|(id, _)| id.clone());
        self.sidebar.chats_drawn.clear();
        let area = self
            .sidebar
            .area
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let p = pal(cx);
        let zoom = self.config().settings.ui_zoom as f32;
        let viewport = window.viewport_size();
        let narrow = f32::from(viewport.width) / zoom < NARROW_PX;
        if !narrow {
            self.sidebar.drawer = false;
        }
        let collapsed = narrow || self.config().settings.sidebar_collapsed;
        let width = self
            .sidebar
            .drag_width
            .unwrap_or(self.config().settings.sidebar_width as f32);
        // Folding slides the edge (`.side.moving`): closing shows the rail at once in the
        // shrinking width; opening shows the full sidebar at its full width, revealed by the
        // growing edge instead of reflowing. Either way the new content fades in
        // (`side-fade`), the header aside. With motion off or reduced it is instant.
        let target = if collapsed { RAIL_W } else { width };
        let toggled = self
            .sidebar
            .was_collapsed
            .is_some_and(|was| was != collapsed);
        self.sidebar.was_collapsed = Some(collapsed);
        if toggled && !narrow && crate::motion::ms(SIDE_T).is_some() {
            let from = match self.sidebar.slide {
                Some((at, a, b)) => a + (b - a) * slide_t(at),
                None => {
                    if collapsed {
                        width
                    } else {
                        RAIL_W
                    }
                }
            };
            self.sidebar.slide = Some((std::time::Instant::now(), from, target));
        }
        let sliding = self.sidebar.slide.and_then(|(at, a, b)| {
            let t = slide_t(at);
            (t < 1.).then(|| {
                (
                    a + (b - a) * t,
                    (crate::motion::css_ease_out())(slide_x(at)),
                )
            })
        });
        if sliding.is_none() {
            self.sidebar.slide = None;
        }
        let panel = match sliding {
            Some((w, fade)) => {
                window.request_animation_frame();
                div()
                    .h_full()
                    .w(z(w))
                    .overflow_hidden()
                    .child(self.side_panel(collapsed, width, narrow, fade, window, cx))
                    .into_any_element()
            }
            None => self
                .side_panel(collapsed, width, narrow, 1., window, cx)
                .into_any_element(),
        };
        let drawer = (narrow && self.sidebar.drawer)
            .then(|| self.side_panel(false, width, narrow, 1., window, cx));
        let menu = self.side_menu_layer(viewport, window, cx);
        let chat_menu = self.chat_menu_layer(viewport, window, cx);
        let undo = self.undo_layer(viewport, window, cx);
        let picker = self.icon_picker_layer(viewport, window, cx);
        let reorder = self.reorder_frame(window, cx);
        let holding = self.sidebar.reorder.dragging();
        let dragging = self.sidebar.drag_width.is_some();
        let top = self.frame_top(window);
        div()
            .id("sidebar")
            .track_focus(&area)
            .relative()
            .h_full()
            .flex_shrink_0()
            .on_drag_move(
                cx.listener(move |this, e: &DragMoveEvent<SideResize>, _, cx| {
                    let w = f32::from(e.event.position.x - e.bounds.left()) / zoom;
                    this.sidebar.drag_width = Some(
                        w.clamp(SIDEBAR_WIDTH_MIN as f32, SIDEBAR_WIDTH_MAX as f32)
                            .round(),
                    );
                    cx.notify();
                }),
            )
            .child(panel)
            .when(!collapsed, |d| {
                let commit = |this: &mut Shell, cx: &mut Context<Shell>| {
                    if let Some(w) = this.sidebar.drag_width.take() {
                        this.update(cx, |c| c.settings.sidebar_width = w as i64);
                    }
                };
                d.child(
                    div()
                        .id("side-resize")
                        .group("side-resize")
                        .role(Role::Splitter)
                        .aria_label("Resize sidebar")
                        // The gap between the sidebar and main cards is the handle (#88), with
                        // 4px more on each side: a 14px hit area (`.side-resize::before`, #232).
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(z(
                            -super::PANEL_GAP - (super::RESIZE_HIT - super::PANEL_GAP) / 2.
                        ))
                        .w(z(super::RESIZE_HIT))
                        .cursor(CursorStyle::ResizeLeftRight)
                        .tooltip(|window, cx| {
                            crate::tooltip::tip("Drag to resize, double-click to reset")
                                .build(window, cx)
                        })
                        .child(
                            div()
                                .absolute()
                                .top(px(18.))
                                .bottom(px(18.))
                                .left(z(super::RESIZE_HIT / 2. - 1.))
                                .w(px(2.))
                                .rounded(px(1.))
                                .bg(p.acc)
                                .opacity(if dragging { 0.6 } else { 0. })
                                .group_hover("side-resize", |s| s.opacity(0.6)),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                if e.click_count == 2 {
                                    this.sidebar.drag_width = None;
                                    this.update(cx, |c| {
                                        c.settings.sidebar_width = SIDEBAR_WIDTH_DEFAULT
                                    });
                                }
                            }),
                        )
                        .on_drag(SideResize, |r, _, _, cx| cx.new(|_| r.clone()))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| commit(this, cx)),
                        )
                        .on_mouse_up_out(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| commit(this, cx)),
                        ),
                )
            })
            .when_some(drawer, |d, drawer| {
                d.child(
                    deferred(
                        anchored().position(point(px(0.), px(0.))).child(
                            div()
                                .id("side-drawer-scrim")
                                .occlude()
                                .w(viewport.width)
                                .h(viewport.height)
                                .bg(hsla(0., 0., 0., 0.3))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.sidebar.drawer = false;
                                        cx.notify();
                                    }),
                                )
                                .child(
                                    div()
                                        .id("side-drawer")
                                        .occlude()
                                        .absolute()
                                        .left_0()
                                        .top(px(top))
                                        .h(viewport.height - px(top))
                                        .shadow_lg()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .child(drawer),
                                ),
                        ),
                    )
                    .with_priority(1),
                )
            })
            .children(menu)
            .children(chat_menu)
            .children(undo)
            .children(picker)
            .children(reorder)
            .when(holding, |d| d.cursor(CursorStyle::ClosedHand))
            .into_any_element()
    }

    /// The sidebar itself: full, or the icon rail. `fade`: everything under the header at
    /// this opacity (`side-fade` while it folds).
    fn side_panel(
        &mut self,
        collapsed: bool,
        width: f32,
        narrow: bool,
        fade: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = pal(cx);
        let toggle_label = if collapsed {
            "Expand sidebar"
        } else {
            "Collapse sidebar"
        };
        // `.side-hd` (parts.css): 52px, the name at 14px.
        let header = div()
            .h(z(52.))
            .flex_none()
            .flex()
            .items_center()
            .when(collapsed, |d| d.justify_center())
            .when(!collapsed, |d| {
                d.pl(z(14.)).pr(z(8.)).child(
                    div()
                        .flex_1()
                        .text_size(z(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Wraithgrid"),
                )
            })
            .child(
                icon_btn(
                    "side-toggle",
                    Glyph::Sidebar,
                    toggle_label.into(),
                    false,
                    &p,
                )
                .size(z(28.))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_sidebar(narrow, cx))),
            );
        // The sidebar sits on the window itself (refresh.css): no fill, no card. The drawer of
        // a narrow window is the exception and keeps the sidebar colour.
        let base = div()
            .h_full()
            .w(z(if collapsed { RAIL_W } else { width }))
            .flex()
            .flex_col()
            .when(self.sidebar.drawer && narrow && !collapsed, |d| {
                d.bg(p.side).rounded(z(super::PANEL_R))
            })
            .overflow_hidden()
            .text_color(p.tx)
            .text_size(z(13.))
            .child(header);
        if collapsed {
            return base.child(self.side_rail(cx).opacity(fade)).child(
                div()
                    .flex_none()
                    .flex()
                    .justify_center()
                    .py(z(10.))
                    .opacity(fade)
                    .child(self.account_switcher(true, width, window, cx)),
            );
        }
        let prefs = &self.config().settings.prefs;
        let usage_card = prefs
            .get("showUsageCard")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let status_bar = wraithgrid_core::prefs::flag(prefs, "statusBar");
        // Nav, then the projects (the part that scrolls), then at the bottom the usage block
        // and the account footer (`.side-ft`); updates show there as quiet text unless the
        // status bar is on.
        base.child(self.side_nav(cx).opacity(fade))
            .child(self.side_projects(cx).opacity(fade))
            .when(usage_card, |d| d.child(self.side_usage(cx).opacity(fade)))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(z(6.))
                    .p(z(8.))
                    .opacity(fade)
                    .when(!status_bar, |d| d.children(self.side_update(cx)))
                    .child(self.account_switcher(false, width, window, cx))
                    .when(status_bar, |d| d.child(self.side_meta(cx))),
            )
    }

    pub(super) fn hints(&self) -> (String, String) {
        let b = bindings(&self.config().settings.shortcuts);
        let hint = |id: ShortcutId| {
            b.iter()
                .find(|(i, _)| *i == id)
                .map(|(_, b)| binding_hint(b))
                .unwrap_or_default()
        };
        (hint(ShortcutId::NewPane), hint(ShortcutId::Palette))
    }

    /// New chat, Search, Scheduled and Running (`.side-nav`).
    fn side_nav(&mut self, cx: &mut Context<Self>) -> Div {
        let p = pal(cx);
        let (new_hint, search_hint) = self.hints();
        let scheduled = self.side_view() == "scheduled";
        let running_on = self.side_view() == "running";
        let running = self.running_count(cx);
        let lane = self.side_lane(cx);
        let (hover_a, on_a) = row_fills(lane);
        let row = |id: &'static str,
                   g: Glyph,
                   label: &'static str,
                   kbd: Option<String>,
                   tip: String,
                   on: bool,
                   first: bool| {
            let group = SharedString::from(id);
            // `.side-nav .nav-row`: 30px (32px in the lane layout), muted until hovered or
            // current; New chat is bright.
            let color = if on || first { p.tx } else { p.mu };
            div()
                .id(id)
                .tab_ring(p.acct)
                .a11y_toggle(label, on)
                .group(group.clone())
                .h(z(if lane { 32. } else { 30. }))
                .px(z(10.))
                .flex()
                .items_center()
                .gap(z(10.))
                .rounded(z(if lane { 7. } else { 6. }))
                .text_size(z(13.))
                .text_color(color)
                .cursor_pointer()
                .when(on, |d| d.bg(p.tx.opacity(on_a)))
                .when(!on, |d| d.hover(|s| s.text_color(p.tx)))
                .map(|d| {
                    if on {
                        d
                    } else {
                        crate::motion::hover_fill(d, id, None, p.tx.opacity(hover_a))
                    }
                })
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .child(glyph(g, 16., color, p.side))
                .child(div().flex_1().whitespace_nowrap().child(label))
                .when_some(kbd, |d, k| {
                    d.child(
                        kbd_el(k, &p, cx)
                            .opacity(0.)
                            .group_hover(group, |s| s.opacity(1.)),
                    )
                })
        };
        div()
            .flex_none()
            .px(z(8.))
            .pt(z(2.))
            .pb(z(8.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .child(
                row(
                    "side-new-chat",
                    Glyph::Compose,
                    "New chat",
                    Some(new_hint.clone()),
                    format!("New chat ({new_hint})"),
                    false,
                    true,
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_new_pane(window, cx))),
            )
            .child(
                row(
                    "side-search",
                    Glyph::Search,
                    "Search",
                    Some(search_hint.clone()),
                    format!("Search ({search_hint})"),
                    false,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx))),
            )
            .child(
                row(
                    "side-scheduled",
                    Glyph::Clock,
                    "Scheduled",
                    None,
                    "Scheduled chats".into(),
                    scheduled,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_scheduled(window, cx))),
            )
            .child(
                // The Running page (2.16), with its count muted at the end.
                row(
                    "side-running",
                    Glyph::Activity,
                    "Running",
                    None,
                    "What runs in the background, with Stop".into(),
                    running_on,
                    false,
                )
                .when(running > 0, |d| {
                    d.child(
                        div()
                            .flex_none()
                            .text_size(z(12.))
                            .text_color(p.fa)
                            .child(running.to_string()),
                    )
                })
                .on_click(cx.listener(|this, _, window, cx| this.open_running(window, cx))),
            )
    }

    /// The Usage block (`SidebarUsage`): the account of the chat under the pointer, else of
    /// the focused one, else the one new chats use; a line per window with its reset, and
    /// where auto-switch (#61) would go. Follows Usage shows and Switch order. Opens Usage.
    fn side_usage(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        use wraithgrid_usage::format::{
            session_limit_label, shown_pct, side_account, SessionLimit,
        };
        let p = pal(cx);
        let c = self.config();
        let on = self.side_view() == "usage";
        // A chat's account, when the pane exists, runs an account (not a shell) and it is known.
        let of = |pane: Option<&str>| -> Option<&str> {
            let pane = c
                .workspaces
                .iter()
                .flat_map(|w| &w.panes)
                .find(|x| Some(x.id.as_str()) == pane)?;
            let id = pane.account_id.as_deref().filter(|_| !pane.shell)?;
            c.account(id).map(|a| a.id.as_str())
        };
        let default = c
            .settings
            .default_account_id
            .as_deref()
            .or(c.accounts.first().map(|a| a.id.as_str()));
        let (id, from) = side_account(
            of(self.hover_pane.as_deref()),
            of(self.focused.as_deref()),
            default,
        );
        let account = id.and_then(|id| c.account(id)).cloned();
        let left = wraithgrid_core::prefs::text(&c.settings.prefs, "usageShows") == "left";
        let now = wraithgrid_usage::now_ms();
        let lim = account.as_ref().and_then(|a| self.limits.get(&a.id));
        let five = wraithgrid_usage::model::live_window(lim.and_then(|l| l.five_hour), now);
        let week = wraithgrid_usage::model::live_window(lim.and_then(|l| l.seven_day), now);
        let at = c.settings.auto_switch_at;
        let order = self.switch_order();
        let next = account
            .as_ref()
            .filter(|_| c.settings.auto_switch_mode != AutoSwitchMode::Off)
            .and_then(|a| {
                let accounts = self.usage_accounts();
                let from = accounts.iter().find(|u| u.id == a.id)?.clone();
                wraithgrid_usage::next_account_in(
                    &accounts,
                    &from,
                    &self.limits.read(),
                    now,
                    at,
                    order,
                )
                .map(|n| n.name.clone())
            });
        let reports = account
            .as_ref()
            .is_some_and(|a| a.cli.spec().reports_limits);
        let named = c
            .accounts
            .iter()
            .filter(|a| a.cli.spec().reports_limits)
            .count()
            > 1;
        let shown = five.or(week);
        let tip = session_limit_label(
            &SessionLimit {
                account: account.as_ref().map(|a| a.name.as_str()),
                named,
                from,
                week: five.is_none() && week.is_some(),
                pct: shown.map(|w| (w.utilization * 100.0).round() as i64),
            },
            left,
        );
        let line = |name: &'static str, w: wraithgrid_usage::model::UsageWindow| {
            let pct = (w.utilization * 100.0).round() as i64;
            let (bar, text) = if pct >= 95 {
                (p.err, p.err)
            } else if pct >= 80 {
                (p.warn, p.warn)
            } else {
                (p.mu, p.tx)
            };
            // Settings → Usage shows: the bar and number are what is left, the mark where that
            // runs low.
            let shown = shown_pct(pct, left);
            let mark = shown_pct(at, left);
            // `.su-win` (refresh.css): the UI font at 12px, the numbers tabular.
            div()
                .h(z(20.))
                .flex()
                .items_center()
                .gap(z(8.))
                .text_size(z(12.))
                .text_color(p.fa)
                .child(div().w(z(34.)).flex_none().child(name))
                .child(
                    div()
                        .flex_1()
                        .relative()
                        .h(z(3.))
                        .rounded(z(2.))
                        .bg(p.line2)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(relative(shown.clamp(0, 100) as f32 / 100.0))
                                .rounded(z(2.))
                                .bg(bar),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(z(-2.))
                                .left(relative(mark.clamp(0, 100) as f32 / 100.0))
                                .w(px(1.))
                                .h(z(7.))
                                .bg(p.fa)
                                .opacity(0.6),
                        ),
                )
                .child(
                    div()
                        .w(z(34.))
                        .flex_none()
                        .text_right()
                        .text_color(text)
                        .child(format!("{shown}%")),
                )
                .child(
                    div()
                        .w(z(46.))
                        .flex_none()
                        .text_right()
                        .child(reset_label(w.resets_at, now)),
                )
        };
        let foot = |d: Div| d.mt(z(6.)).text_size(z(12.)).text_color(p.fa);
        // `.side-use` (refresh.css): a soft rounded block above the account footer, no rule.
        div()
            .id("side-usage")
            .tab_ring(p.acct)
            .group("side-usage")
            .a11y_button("Usage")
            .flex_none()
            .flex()
            .flex_col()
            .mx(z(8.))
            .px(z(10.))
            .py(z(9.))
            .rounded(z(8.))
            .text_color(p.mu)
            .cursor_pointer()
            .when(on, |d| d.bg(p.tx.opacity(0.055)))
            .hover(|s| s.bg(p.tx.opacity(0.055)))
            .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.open_usage(window, cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .mb(z(8.))
                    .text_size(z(12.))
                    .child(match &account {
                        Some(a) => provider_logo(a.cli.as_str(), &a.name, 12., &p),
                        None => glyph(Glyph::Gauge, 14., p.mu, p.side).into_any_element(),
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(account.as_ref().map_or("Usage".into(), |a| a.name.clone())),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .opacity(0.)
                            .group_hover("side-usage", |s| s.opacity(1.))
                            .child(glyph(Glyph::ChevronRight, 14., p.fa, p.side)),
                    ),
            )
            .when_some(five, |d, w| d.child(line("5h", w)))
            .when_some(week, |d, w| d.child(line("week", w)))
            .when(five.is_none() && week.is_none(), |d| {
                d.child(foot(div()).child(if account.is_some() && !reports {
                    "no limits from this agent"
                } else {
                    "no limits yet"
                }))
            })
            .when_some(
                next.filter(|_| five.is_some() || week.is_some()),
                |d, name| {
                    d.child(
                        foot(div())
                            .flex()
                            .gap(z(4.))
                            .child(format!(
                                "at {}%{} switches to",
                                shown_pct(at, left),
                                if left { " left" } else { "" }
                            ))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.mu)
                                    .child(name),
                            ),
                    )
                },
            )
    }

    /// The Projects list: the only part that scrolls (#67).
    fn side_projects(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = pal(cx);
        let lane = self.side_lane(cx);
        let workspaces = self.ordered_projects();
        let rows: Vec<AnyElement> = workspaces
            .iter()
            .enumerate()
            .map(|(i, w)| self.project_row(i, w, cx))
            .collect();
        let pins = self.side_pins(cx);
        div()
            .id("side-list")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.sidebar.reorder.list_scroll)
            .px(z(8.))
            .py(z(10.))
            .flex()
            .flex_col()
            .children(pins)
            .child(
                // `.side .sec-hd`: 26px, the label muted, + at the end.
                div()
                    .h(z(26.))
                    .mb(px(1.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(z(8.))
                    .pr(z(4.))
                    // `.sec-hd`: 12px, 500, faint (muted in the lane layout).
                    .text_size(z(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if lane { p.mu } else { p.fa })
                    .child("Projects")
                    .child(
                        div()
                            .id("side-new-project")
                            .tab_ring(p.acct)
                            .a11y_button("New project")
                            .size(z(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(z(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(p.tx.opacity(0.055)))
                            .tooltip(|window, cx| {
                                crate::tooltip::tip("New project").build(window, cx)
                            })
                            .child(glyph(Glyph::Plus, 14., p.fa, p.side))
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.open_new_project(window, cx)
                                }),
                            ),
                    ),
            )
            .children(rows)
            .child(
                div()
                    .id("side-said")
                    .role(Role::Status)
                    .aria_label(self.sidebar.reorder.said.clone())
                    .absolute()
                    .size(px(0.))
                    .overflow_hidden(),
            )
    }

    /// One project (`WorkspaceRow`): chevron, icon, name, machine, count or state; click opens
    /// its page, right-click its menu, + a new chat in it.
    fn project_row(&mut self, i: usize, w: &Workspace, cx: &mut Context<Self>) -> AnyElement {
        let p = pal(cx);
        let c = self.config();
        let id = w.id.clone();
        let open = c.settings.sidebar_open_projects.contains(&w.id);
        // Settings → Chat counts on projects (`showChatCounts`, on by default).
        let counts = c
            .settings
            .prefs
            .get("showChatCounts")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let on = c.active_workspace == w.id && self.side_view() == "project";
        let statuses: Vec<Option<&'static str>> =
            w.panes.iter().map(|p| self.pane_status(&p.id)).collect();
        // Only running and background chats make a closed project "Working" (Sidebar.tsx).
        let running = statuses.contains(&Some("running"));
        let background = statuses.contains(&Some("background"));
        let waiting = statuses.contains(&Some("approval")) || statuses.contains(&Some("login"));
        let busy = waiting || running || background;
        let state = if waiting {
            "needs you"
        } else if running {
            "working"
        } else {
            "in background"
        };
        let count = chat_count(w);
        // Cards also count the project's pull requests (#266).
        let cards = crate::chat_places::SidebarStyle::of(&c.settings.prefs)
            == crate::chat_places::SidebarStyle::Cards;
        // A narrow sidebar keeps the plain count, so the name has room.
        let width = self.sidebar.drag_width;
        let roomy = width.unwrap_or(c.settings.sidebar_width as f32) >= 220.;
        let cards = cards && roomy;
        let prs = if cards { self.project_prs(w) } else { 0 };
        let count = match prs {
            0 => count,
            _ => format!(
                "{} \u{b7} {count}",
                plural(prs, "pull request", "pull requests")
            ),
        };
        let (dy, held) = self.sidebar.reorder.offset(false, &w.id);
        let manual = self.manual_order();
        let row_focus = self
            .sidebar
            .row_focus
            .entry(w.id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let c = self.config();
        // Ctrl+Shift+1…9 go by the arranged order, also while sorted otherwise.
        let n = c.workspaces.iter().position(|x| x.id == w.id).unwrap_or(i);
        let hint = if n < 9 {
            format!(" ({})", chord(&["mod", "shift", &(n + 1).to_string()]))
        } else {
            String::new()
        };
        let tip = [
            Some(w.name.clone()),
            Some(count),
            busy.then(|| state.to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
            + &hint;
        let machine = w
            .machine_id
            .as_ref()
            .and_then(|m| c.machines.iter().find(|x| &x.id == m))
            .map(|m| {
                (
                    m.name.clone(),
                    format!("Runs on {} ({})", m.name, m.ssh_host),
                )
            });
        let menu_open = self
            .sidebar
            .menu
            .as_ref()
            .is_some_and(|m| m.kind == MenuKind::Project(w.id.clone()));
        let empty = w.panes.is_empty();
        let group = SharedString::from(format!("ws-g-{}", w.id));
        let renaming = self
            .sidebar
            .rename
            .as_ref()
            .filter(|r| r.ws == w.id)
            .map(|r| r.input.clone());

        // Renaming (`Sidebar.tsx`): the whole block is one `.ws-row.on` with the name field,
        // its chats hidden until the name is saved or Esc.
        let renaming_now = renaming.is_some();
        // `.ws-row`: 33px, 32px in the lane layout (where the current one is 11%).
        let lane = self.side_lane(cx);
        let ws_h = if lane { 32. } else { 33. };
        let on_a = row_fills(lane).1;
        let head = match renaming {
            Some(input) => div()
                .id(SharedString::from(format!("ws-rename-{}", w.id)))
                .h(z(ws_h))
                .px(z(8.))
                .flex()
                .items_center()
                .rounded(z(7.))
                .bg(p.sel)
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                    if e.keystroke.key == "escape" {
                        this.sidebar.rename = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(div().flex_1().child(Input::new(&input).small()))
                .into_any_element(),
            None => {
                let (tg_id, row_id, add_id) = (id.clone(), id.clone(), id.clone());
                let name = w.name.clone();
                let tg_tip = if open {
                    format!("Hide chats in {}", w.name)
                } else {
                    format!("Show chats in {}", w.name)
                };
                let add_tip = format!("New chat in {}", w.name);
                div()
                    .id(SharedString::from(format!("ws-wrap-{}", w.id)))
                    .group(group.clone())
                    .relative()
                    .h(z(ws_h))
                    .pl(z(4.))
                    .flex()
                    .items_center()
                    .gap(z(6.))
                    .rounded(z(7.))
                    .when(on, |d| d.bg(p.tx.opacity(on_a)))
                    .map(|d| {
                        if on || menu_open {
                            d.when(!on, |d| d.bg(p.tx.opacity(0.055)))
                        } else {
                            crate::motion::hover_fill(
                                d,
                                format!("ws-row-{}", w.id),
                                None,
                                p.tx.opacity(0.055),
                            )
                        }
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("ws-tg-{}", w.id)))
                            .tab_ring(p.acct)
                            .a11y_button(tg_tip.clone())
                            .w(z(16.))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(move |window, cx| {
                                crate::tooltip::tip(tg_tip.clone()).build(window, cx)
                            })
                            .children(crate::icons::react("Chevron", z(12.), p.fa).map(|svg| {
                                crate::motion::chevron(format!("ws-chev-{}", w.id), open, svg)
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_project_open(&tg_id, !open, cx)
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("ws-row-{}", w.id)))
                            .a11y_button(name.clone())
                            .flex_1()
                            .min_w(px(0.))
                            .h_full()
                            .pr(z(6.))
                            .flex()
                            .items_center()
                            .gap(z(8.))
                            .text_size(z(13.5))
                            .cursor_pointer()
                            .when(!self.sidebar_popup_open(), |d| {
                                d.tooltip(move |window, cx| {
                                    crate::tooltip::tip(tip.clone()).build(window, cx)
                                })
                            })
                            // A closed working project's icon turns (`.proj.working`); open,
                            // its chats' logos do.
                            .child(if !open && (running || background) {
                                turning_project_icon(&w.icon, 16., p.mu, cx)
                            } else {
                                project_icon(&w.icon, 16., p.mu)
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .when(empty, |d| d.text_color(p.mu))
                                    .child(name),
                            )
                            .when_some(machine, |d, (m, mtip)| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("ws-mach-{}", w.id)))
                                        .flex_none()
                                        .max_w(relative(0.4))
                                        .truncate()
                                        // `.ws-mach`: no border, `--ctl-r`, `--fill`.
                                        .px(z(4.))
                                        .rounded(z(8.))
                                        .bg(p.tx.opacity(0.06))
                                        .text_size(z(10.5))
                                        .text_color(p.mu)
                                        .tooltip(move |window, cx| {
                                            crate::tooltip::tip(mtip.clone()).build(window, cx)
                                        })
                                        .child(m),
                                )
                            })
                            .map(|d| {
                                let tag = div()
                                    .flex_none()
                                    .text_size(z(12.))
                                    .group_hover(group.clone(), |s| s.opacity(0.));
                                // A closed project says it's working; approvals show on the chat (#75).
                                if !open && (running || background) {
                                    // `.ws-row > .sch-st::first-letter`: "Working".
                                    d.child(working_word(
                                        tag,
                                        "Working",
                                        format!("ws-working-{}", w.id),
                                        &p,
                                    ))
                                } else if !empty && counts {
                                    let n = w.panes.len();
                                    let tag = tag.text_color(p.fa);
                                    d.child(if cards {
                                        cards::counts(tag, prs, n, &p)
                                    } else {
                                        tag.child(n.to_string())
                                    })
                                } else {
                                    d
                                }
                            })
                            .when(manual, |d| d.cursor(CursorStyle::OpenHand))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener({
                                    let (id, rows) = (id.clone(), self.sidebar.row_bounds.clone());
                                    move |this, e: &MouseDownEvent, window, cx| {
                                        // The + at the row's end keeps its own press.
                                        let add = z(30.).to_pixels(window.rem_size());
                                        let on_add = rows
                                            .borrow()
                                            .get(&id)
                                            .is_some_and(|b| e.position.x > b.right() - add);
                                        if !on_add {
                                            this.reorder_press(&id, false, e.position);
                                            cx.notify();
                                        }
                                    }
                                }),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !this.sidebar.reorder.eat_click() {
                                    this.open_project_page(row_id.clone(), window, cx)
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener({
                                    let id = id.clone();
                                    move |this, e: &MouseDownEvent, _, cx| {
                                        this.open_project_menu(id.clone(), e.position, false, cx)
                                    }
                                }),
                            )
                            // From the keyboard: ←/→ fold the chat list, Shift+F10 or the
                            // Menu key opens the row's menu under it.
                            .track_focus(&row_focus)
                            .tab_index(0)
                            .when(manual, |d| d.aria_keyshortcuts("Alt+ArrowUp Alt+ArrowDown"))
                            .focus_visible(|s| s.shadow(crate::a11y::ring_shadow(p.acct)))
                            .on_key_down(cx.listener({
                                let (id, rows) = (id.clone(), self.sidebar.row_bounds.clone());
                                move |this, e: &KeyDownEvent, _, cx| {
                                    let k = &e.keystroke;
                                    match k.key.as_str() {
                                        "right" | "left" if !k.modifiers.modified() => {
                                            this.set_project_open(&id, k.key == "right", cx)
                                        }
                                        "f10" if k.modifiers.shift => {}
                                        "menu" | "contextmenu" => {}
                                        _ => return,
                                    }
                                    if k.key != "right" && k.key != "left" {
                                        let at = rows
                                            .borrow()
                                            .get(&id)
                                            .map_or(point(px(40.), px(120.)), |b| {
                                                b.bottom_left() + point(px(12.), px(0.))
                                            });
                                        this.open_project_menu(id.clone(), at, true, cx);
                                    }
                                    cx.stop_propagation();
                                }
                            }))
                            .child({
                                let (rows, key) = (self.sidebar.row_bounds.clone(), id.clone());
                                canvas(
                                    move |b, _, _| {
                                        rows.borrow_mut().insert(key, b);
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .size_full()
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("ws-add-{}", w.id)))
                            .a11y_button(add_tip.clone())
                            .absolute()
                            .right(z(4.))
                            .top(z(5.5))
                            .size(z(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(z(6.))
                            .cursor_pointer()
                            .opacity(0.)
                            .group_hover(group.clone(), |s| s.opacity(1.))
                            .hover(|s| s.bg(p.tx.opacity(0.09)))
                            // `.ws-add:focus-visible`: shown, with the ring.
                            .tab_ring(p.acct)
                            .focus_visible(move |s| {
                                s.opacity(1.).shadow(crate::a11y::ring_shadow(p.acct))
                            })
                            .tooltip(move |window, cx| {
                                crate::tooltip::tip(add_tip.clone()).build(window, cx)
                            })
                            .child(glyph(Glyph::Plus, 14., p.fa, p.side))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.side_new_chat(add_id.clone(), window, cx)
                            })),
                    )
                    .into_any_element()
            }
        };
        // Held (#179): its chats fold away and it rides above the others, raised.
        let open = open && !held;
        let block = div()
            .relative()
            .top(px(dy))
            .flex()
            .flex_col()
            .when(i > 0, |d| d.mt(px(1.)))
            .when(held, |d| lifted(d, &p))
            .child(head)
            .when(!renaming_now, |d| {
                d.children({
                    // `sch-in`: the project's chats come in as it opens.
                    let fold = format!("ws-list-{}", w.id);
                    let list = crate::motion::folding(fold.clone(), open)
                        .then(|| self.project_chat_list(w, cx));
                    crate::motion::reveal(fold, open, move || div().children(list))
                })
            })
            .child(self.sidebar.reorder.measure(false, &w.id, dy));
        if held {
            deferred(block).with_priority(1).into_any_element()
        } else {
            block.into_any_element()
        }
    }

    /// The collapsed sidebar: New chat, Search, Usage, then each project's icon (`RailProject`).
    fn side_rail(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = pal(cx);
        let (new_hint, search_hint) = self.hints();
        let usage = self.side_view() == "usage";
        let running = self.running_count(cx);
        let running_on = self.side_view() == "running";
        let c = self.config().clone();
        let (rail_hover, rail_on) = row_fills(self.side_lane(cx));
        let manual = self.manual_order();
        let projects: Vec<AnyElement> = self
            .ordered_projects()
            .iter()
            .map(|w| {
                let (dy, held) = self.sidebar.reorder.offset(true, &w.id);
                let working = w.panes.iter().any(|x| {
                    matches!(
                        self.pane_status(&x.id),
                        Some("running" | "starting" | "background")
                    )
                });
                let on = c.active_workspace == w.id;
                let tip = if working {
                    format!("{} · working", w.name)
                } else {
                    w.name.clone()
                };
                let id = w.id.clone();
                let row = div()
                    .id(SharedString::from(format!("rail-ws-{}", w.id)))
                    .tab_ring(p.acct)
                    .a11y_button(w.name.clone())
                    .relative()
                    .top(px(dy))
                    .size(z(34.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(z(9.))
                    .cursor_pointer()
                    .when(manual, |d| d.cursor(CursorStyle::OpenHand))
                    .when(on, |d| d.bg(p.tx.opacity(rail_on)))
                    .when(held, |d| lifted(d, &p))
                    .map(|d| {
                        if on || held {
                            d
                        } else {
                            crate::motion::hover_fill(
                                d,
                                format!("rail-row-{}", w.id),
                                None,
                                p.tx.opacity(rail_hover),
                            )
                        }
                    })
                    .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                    // Working, the icon pops and turns (#121) rather than carrying a dot.
                    .child(if working {
                        turning_project_icon(&w.icon, 20., p.mu, cx)
                    } else {
                        project_icon(&w.icon, 20., p.mu)
                    })
                    .child(self.sidebar.reorder.measure(true, &w.id, dy))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener({
                            let id = id.clone();
                            move |this, e: &MouseDownEvent, _, cx| {
                                this.reorder_press(&id, true, e.position);
                                cx.notify();
                            }
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.sidebar.reorder.eat_click() {
                            this.open_project_page(id.clone(), window, cx)
                        }
                    }));
                if held {
                    deferred(row).with_priority(1).into_any_element()
                } else {
                    row.into_any_element()
                }
            })
            .collect();
        div()
            .id("side-rail")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.sidebar.reorder.rail_scroll)
            .flex()
            .flex_col()
            .items_center()
            .gap(z(4.))
            .pt(z(4.))
            .pb(z(8.))
            .child(
                icon_btn(
                    "rail-new",
                    Glyph::Compose,
                    format!("New chat ({new_hint})"),
                    false,
                    &p,
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_new_pane(window, cx))),
            )
            .child(
                icon_btn(
                    "rail-search",
                    Glyph::Search,
                    format!("Search ({search_hint})"),
                    false,
                    &p,
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx))),
            )
            .child(
                icon_btn("rail-usage", Glyph::Gauge, "Usage".into(), usage, &p)
                    .on_click(cx.listener(|this, _, window, cx| this.open_usage(window, cx))),
            )
            .child(
                icon_btn(
                    "rail-running",
                    Glyph::Activity,
                    if running == 0 {
                        "Running".into()
                    } else {
                        format!("Running ({running})")
                    },
                    running_on,
                    &p,
                )
                .on_click(cx.listener(|this, _, window, cx| this.open_running(window, cx))),
            )
            .child(div().w(z(20.)).h(px(1.)).my(z(6.)).bg(p.line))
            .children(projects)
    }

    /// The footer: who new chats run as; its menu switches it and leads to accounts.
    fn account_switcher(
        &mut self,
        compact: bool,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = pal(cx);
        let c = self.config();
        let current = c
            .settings
            .default_account_id
            .as_ref()
            .and_then(|id| c.account(id))
            .or(c.accounts.first())
            .cloned();
        let label = current
            .as_ref()
            .map_or("No account".to_string(), |a| a.name.clone());
        // Its plan when known ("Pro · new chats"), else how many accounts there are.
        let plan = current.as_ref().and_then(|a| self.plans.get(&a.id));
        let sub = if c.accounts.is_empty() {
            "Add one to start".to_string()
        } else if current.as_ref().is_some_and(|a| !a.signed_in) {
            "Login needed".to_string()
        } else {
            plan.unwrap_or_else(|| plural(c.accounts.len(), "account", "accounts"))
        };
        // Signed in: the Wraithgrid account, its name and plan (`account.rs`).
        let me = self.cloud_footer();
        let me_avatar = self.cloud_avatar(26., cx);
        let open = self
            .sidebar
            .menu
            .as_ref()
            .is_some_and(|m| m.kind == MenuKind::Accounts);
        let menu = open.then(|| {
            let w = if compact {
                240.
            } else {
                (width - 16.).max(240.)
            };
            let items = self.account_items(&p, cx);
            self.menu_list("Accounts", items, Some(w), window, cx)
        });
        let tip = match &me {
            Some((name, plan)) => format!("{name}, {plan}. Account menu"),
            None => format!("New chats use {label}"),
        };
        let (label, sub) = me.unwrap_or((label, sub));
        div()
            .id(if compact { "acct-sw-rail" } else { "acct-sw" })
            .tab_ring(p.acct)
            .a11y_button(tip.clone())
            .relative()
            .flex()
            .items_center()
            .gap(z(10.))
            .when(!compact, |d| d.w_full().px(z(8.)).py(z(6.)))
            .when(compact, |d| d.p(z(4.)))
            .rounded(z(10.))
            .cursor_pointer()
            .when(open, |d| d.bg(p.tx.opacity(0.055)))
            .hover(|s| s.bg(p.tx.opacity(0.055)))
            .when(compact, |d| {
                d.tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if open {
                    this.close_menus(cx);
                    return;
                }
                this.close_menus(cx);
                this.sidebar.menu = Some(Menu {
                    kind: MenuKind::Accounts,
                    at: point(px(0.), px(0.)),
                    confirm: false,
                });
                this.menu_opened(false);
                cx.notify();
            }))
            .child(match (me_avatar, &current) {
                (Some(me), _) => me,
                (None, Some(a)) => avatar(a.cli.as_str(), &a.name, 26., &p).into_any_element(),
                (None, None) => div()
                    .size(z(28.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_dashed()
                    .border_color(p.line2)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(glyph(Glyph::UserPlus, 14., p.fa, p.side))
                    .into_any_element(),
            })
            .when(!compact, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(z(13.))
                                .font_weight(FontWeight::MEDIUM)
                                .child(label),
                        )
                        .child(div().text_size(z(11.5)).text_color(p.fa).child(sub)),
                )
                // `.acct-chev`: up while closed, turned down while the menu is open.
                .children(crate::icons::react("Chevron", z(14.), p.fa).map(|svg| {
                    crate::motion::turn(
                        "acct-chev",
                        open,
                        svg,
                        -std::f32::consts::FRAC_PI_2,
                        std::f32::consts::FRAC_PI_2,
                    )
                }))
            })
            // Opens upwards from the switcher, as wide as it (`ContextMenu above`).
            .when_some(menu, |d, menu| {
                d.child(
                    div().absolute().top_0().left_0().child(
                        deferred(
                            anchored()
                                .anchor(Anchor::BottomLeft)
                                .offset(point(px(0.), px(-6.)))
                                .snap_to_window_with_margin(px(4.))
                                .child(menu),
                        )
                        .with_priority(3),
                    ),
                )
            })
    }

    /// What the status bar says about updates, where it is off (`UpdateNotice`): quiet text
    /// over the account footer, never a coloured button.
    fn side_update(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let p = pal(cx);
        let updated = self.updated_to.read().clone();
        let (label, run) = match (&updated, &*self.update.read()) {
            (Some(v), _) => (format!("Updated to {v} · See what’s new"), false),
            (None, super::UpdateState::Available(r)) => {
                (format!("Update available: {}", r.version), false)
            }
            (None, super::UpdateState::Ready { .. }) => (self.update_button()?.0, true),
            (None, _) => (self.update_button()?.0, false),
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(z(4.))
                .px(z(8.))
                .pt(px(2.))
                .pb(z(6.))
                .text_size(z(12.))
                .child(
                    div()
                        .id("side-upd")
                        .tab_ring(p.acct)
                        .a11y_button(label.clone())
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_color(p.mu)
                        .cursor_pointer()
                        .hover(|s| s.text_color(p.tx))
                        .child(label)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if run {
                                this.run_update(cx);
                            } else {
                                this.updated_to.set(None);
                                this.show_updates(window, cx);
                            }
                        })),
                )
                .when(updated.is_some(), |d| {
                    d.child(
                        div()
                            .id("side-upd-x")
                            .tab_ring(p.acct)
                            .a11y_button("Dismiss")
                            .px(z(4.))
                            .text_color(p.fa)
                            .cursor_pointer()
                            .hover(|s| s.text_color(p.tx))
                            .child("×")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.updated_to.set(None);
                                cx.notify();
                            })),
                    )
                }),
        )
    }

    /// Pane and account counts of the active project, and the version (`SidebarMeta`).
    fn side_meta(&mut self, cx: &mut Context<Self>) -> Div {
        let p = pal(cx);
        let ws = self.config().active();
        let panes = ws.panes.len();
        let accounts = ws
            .panes
            .iter()
            .filter_map(|x| x.account_id.as_ref())
            .collect::<HashSet<_>>()
            .len();
        div()
            .flex()
            .items_center()
            .gap(z(12.))
            .px(z(8.))
            .pt(z(6.))
            .pb(z(2.))
            .text_size(z(10.5))
            .text_color(p.fa)
            .child(div().flex_none().child(plural(panes, "pane", "panes")))
            .child(
                div()
                    .flex_none()
                    .child(plural(accounts, "account", "accounts")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_right()
                    .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
            )
    }

    // ---- Menus --------------------------------------------------------------------------

    fn project_items(&self, ws: &str, confirm: bool, p: &Pal) -> Vec<MenuItem<Act>> {
        let c = self.config();
        let Some(w) = c.workspaces.iter().find(|w| w.id == ws) else {
            return vec![];
        };
        let panes = w.panes.len();
        let can_delete = c.workspaces.len() > 1;
        let g = |g: Glyph| glyph(g, 14., p.mu, p.panel);
        let mut items =
            vec![MenuItem::new("New chat", Act::NewChat(ws.into())).icon(g(Glyph::Compose))];
        items.push(MenuItem::new(
            "Open in new window",
            Act::NewWindow(ws.into()),
        ));
        if !w.team.is_empty() {
            items.push(if team_pane_ids(&w.team, &w.panes).is_empty() {
                MenuItem::new("Start team", Act::StartTeam(ws.into())).icon(g(Glyph::Play))
            } else {
                MenuItem::new("Stop team", Act::StopTeam(ws.into())).icon(g(Glyph::Stop))
            });
        }
        // A web preview runs on this computer only (H5).
        if w.machine_id.is_none() {
            items.push(
                MenuItem::new("Preview", Act::Preview(ws.into()))
                    .icon(crate::icons::react("Globe", z(14.), p.mu).unwrap_or_else(svg)),
            );
        }
        // Project actions: each opens a terminal in the project's folder that runs it (#226).
        for (i, a) in w.actions.iter().enumerate() {
            items.push(MenuItem {
                heading: (i == 0).then_some("Actions"),
                divider: i == 0,
                ..MenuItem::new(a.name.clone(), Act::RunAction(ws.into(), a.id.clone()))
                    .icon(g(Glyph::Terminal))
            });
        }
        items.push(MenuItem {
            divider: !w.actions.is_empty(),
            ..MenuItem::new("Rename", Act::Rename(ws.into())).icon(g(Glyph::Rename))
        });
        items.push(
            MenuItem::new("Change icon", Act::Icon(ws.into()))
                .icon(project_icon(&w.icon, 14., p.mu)),
        );
        // Arranged by hand (#179): only with Project order on Manual.
        if self.manual_order() {
            let at = c.workspaces.iter().position(|x| x.id == ws).unwrap_or(0);
            let last = c.workspaces.len() - 1;
            let keys = bindings(&c.settings.shortcuts);
            let hint = |id: ShortcutId| {
                keys.iter()
                    .find(|(i, _)| *i == id)
                    .map(|(_, b)| wraithgrid_core::shortcuts::binding_hint(b, crate::keymap::MAC))
                    .unwrap_or_default()
            };
            let down = crate::icons::react("ArrowDown", z(14.), p.mu);
            items.push(MenuItem {
                divider: true,
                disabled: at == 0,
                ..MenuItem::new("Move to top", Act::Move(ws.into(), 0)).icon(g(Glyph::ArrowUp))
            });
            items.push(MenuItem {
                disabled: at == 0,
                ..MenuItem::new("Move up", Act::Move(ws.into(), at.saturating_sub(1)))
                    .icon(g(Glyph::ArrowUp))
                    .kbd(hint(ShortcutId::MoveProjectUp))
            });
            let mut item = MenuItem {
                disabled: at == last,
                ..MenuItem::new("Move down", Act::Move(ws.into(), at + 1))
                    .kbd(hint(ShortcutId::MoveProjectDown))
            };
            if let Some(down) = down {
                item = item.icon(down);
            }
            items.push(item);
        }
        // Where the panes run can change only while there are none.
        if !c.machines.is_empty() {
            let targets = std::iter::once((None, "this computer".to_string()))
                .chain(
                    c.machines
                        .iter()
                        .map(|m| (Some(m.id.clone()), m.name.clone())),
                )
                .filter(|(id, _)| *id != w.machine_id);
            for (id, name) in targets {
                let label = if panes > 0 {
                    format!("Run on {name} (close its panes first)")
                } else {
                    format!("Run on {name}")
                };
                items.push(MenuItem {
                    disabled: panes > 0,
                    ..MenuItem::new(label, Act::RunOn(ws.into(), id)).icon(g(Glyph::Monitor))
                });
            }
        }
        let label = if !can_delete {
            "Delete (last project)".to_string()
        } else if confirm {
            if panes > 0 {
                format!("Click again: closes {}", plural(panes, "pane", "panes"))
            } else {
                "Click again to delete".into()
            }
        } else {
            "Delete project".into()
        };
        let trash = glyph(
            Glyph::Trash,
            14.,
            if can_delete { p.err } else { p.mu },
            p.panel,
        );
        items.push(MenuItem {
            danger: true,
            disabled: !can_delete,
            ..MenuItem::new(label, Act::Delete(ws.into())).icon(trash)
        });
        items
    }

    /// The account menu (`AccountSwitcher` in Sidebar.tsx, 2.16): Edit profile, the agent
    /// accounts with their count (or "Login needed"), Usage, Running, Settings, Send
    /// feedback, and Sign out with the email beside it. Choosing which account new chats
    /// use is in the New chat dialog and on the Accounts page, not here.
    fn account_items(&self, p: &Pal, cx: &mut App) -> Vec<MenuItem<Act>> {
        let c = self.config();
        let me = self.cloud_user();
        let g = |g: Glyph| glyph(g, 14., p.mu, p.panel);
        let mut items: Vec<MenuItem<Act>> = vec![];
        if me.is_some() {
            items.push(
                MenuItem::new(
                    "Edit profile",
                    Act::Cloud(super::account::CloudAct::EditProfile),
                )
                .icon(g(Glyph::User)),
            );
        }
        if !c.accounts.is_empty() || !c.account_folders.is_empty() {
            let login = c.accounts.iter().any(|a| !a.signed_in);
            items.push(MenuItem {
                note: Some(if login {
                    "Login needed".to_string()
                } else {
                    c.accounts.len().to_string()
                }),
                note_warn: login,
                ..MenuItem::new(
                    if me.is_some() {
                        "Agent accounts"
                    } else {
                        "Manage accounts"
                    },
                    Act::Accounts,
                )
                .icon(g(Glyph::Users))
            });
        } else {
            items.push(
                MenuItem::new(
                    if me.is_some() {
                        "Add an agent account"
                    } else {
                        "New account"
                    },
                    Act::Accounts,
                )
                .icon(g(Glyph::UserPlus)),
            );
        }
        items.push(MenuItem::new("Usage", Act::Usage).icon(g(Glyph::Gauge)));
        let running = self.running_count(cx);
        items.push(MenuItem {
            note: (running > 0).then(|| running.to_string()),
            ..MenuItem::new("Running", Act::Running).icon(g(Glyph::Activity))
        });
        items.push(MenuItem::new("Settings", Act::Settings).icon(g(Glyph::Settings)));
        items.push(
            MenuItem::new(
                "Send feedback",
                Act::Cloud(super::account::CloudAct::Feedback),
            )
            .icon(g(Glyph::Feedback)),
        );
        if let Some(u) = me {
            items.push(MenuItem {
                divider: true,
                note: Some(u.email.clone()),
                ..MenuItem::new("Sign out", Act::Cloud(super::account::CloudAct::SignOut))
                    .icon(g(Glyph::Login))
            });
        }
        items
    }

    /// A sidebar menu (`ContextMenu`), run by `run_side_menu`.
    fn menu_list(
        &mut self,
        label: &'static str,
        items: Vec<MenuItem<Act>>,
        width: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.menu_card(
            "side-menu",
            label,
            items,
            width,
            |this, act, window, cx| this.run_side_menu(act, window, cx),
            window,
            cx,
        )
    }

    /// Opens a project's menu at a point (right-click, or Shift+F10 on its row).
    fn open_project_menu(
        &mut self,
        ws: String,
        at: Point<Pixels>,
        keys: bool,
        cx: &mut Context<Self>,
    ) {
        self.close_menus(cx);
        self.sidebar.menu = Some(Menu {
            kind: MenuKind::Project(ws),
            at,
            confirm: false,
        });
        self.menu_opened(keys);
        cx.notify();
    }

    /// A scrim that closes the open menu, and a project's menu at the pointer.
    fn side_menu_layer(
        &mut self,
        viewport: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(menu) = &self.sidebar.menu else {
            return vec![];
        };
        let project = match &menu.kind {
            MenuKind::Project(ws) => Some((menu.at, ws.clone(), menu.confirm)),
            MenuKind::Accounts => None,
        };
        let mut out = vec![deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("side-menu-scrim")
                    .occlude()
                    .w(viewport.width)
                    .h(viewport.height)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.close_menus(cx);
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, _, cx| {
                            this.close_menus(cx);
                        }),
                    ),
            ),
        )
        .with_priority(2)
        .into_any_element()];
        if let Some((at, ws, confirm)) = project {
            let p = pal(cx);
            let items = self.project_items(&ws, confirm, &p);
            let card = self.menu_list("Project", items, None, window, cx);
            out.push(
                deferred(
                    anchored()
                        .position(at)
                        .snap_to_window_with_margin(px(4.))
                        .child(card),
                )
                .with_priority(3)
                .into_any_element(),
            );
        }
        out
    }

    /// The footer's account menu open (`WRAITHGRID_OPEN=account-menu`, for screenshots).
    pub(super) fn open_account_menu(&mut self, cx: &mut Context<Self>) {
        self.close_menus(cx);
        self.sidebar.menu = Some(Menu {
            kind: MenuKind::Accounts,
            at: point(px(0.), px(0.)),
            confirm: false,
        });
        self.menu_opened(false);
        cx.notify();
    }

    /// Closes the sidebar's own menu; true when one was open.
    pub(super) fn close_side_menu(&mut self) -> bool {
        self.sidebar.menu.take().is_some() | self.close_chat_menu()
    }

    /// A sidebar menu or the icon picker is open (drawn over the grid).
    pub(super) fn sidebar_popup_open(&self) -> bool {
        self.sidebar.menu.is_some() || self.sidebar.picker.is_some() || self.chat_menu_open()
    }

    /// Closes an open sidebar menu, the icon picker or the narrow window's drawer; true when
    /// one was open.
    pub(super) fn close_side_popups(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.reorder_cancel(cx)
            | self.close_menus(cx)
            | self.sidebar.picker.take().is_some()
            | std::mem::take(&mut self.sidebar.drawer);
        if open {
            cx.notify();
        }
        open
    }

    fn run_side_menu(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if let Act::Delete(_) = act {
            // Two steps: the first click only asks.
            if let Some(m) = self.sidebar.menu.as_mut().filter(|m| !m.confirm) {
                m.confirm = true;
                return cx.notify();
            }
        }
        self.close_menus(cx);
        match act {
            Act::NewChat(ws) => self.side_new_chat(ws, window, cx),
            Act::Preview(ws) => self.open_preview(&ws, window, cx),
            Act::RunAction(ws, id) => self.run_project_action(&ws, &id, window, cx),
            Act::StartTeam(ws) => self.start_team(ws, None, false, window, cx),
            Act::StopTeam(ws) => self.stop_team(ws, false, window, cx),
            Act::NewWindow(ws) => {
                let what = super::windows::Carry::Project(ws);
                self.open_in_new_window(what, None, window, cx)
            }
            Act::Rename(ws) => self.start_rename(ws, window, cx),
            Act::Icon(ws) => self.open_icon_picker(ws, window, cx),
            Act::RunOn(ws, machine) => self.update(cx, |c| {
                if let Some(w) = c
                    .workspaces
                    .iter_mut()
                    .find(|w| w.id == ws && w.panes.is_empty())
                {
                    w.machine_id = machine;
                }
            }),
            Act::Move(ws, to) => self.move_project(&ws, to, cx),
            Act::Delete(ws) => {
                if self.project_view.is_some() && self.config().active_workspace == ws {
                    self.project_view = None;
                }
                self.delete_project(ws, cx);
            }
            Act::Accounts => self.open_accounts(window, cx),
            Act::Usage => self.open_usage(window, cx),
            Act::Running => self.open_running(window, cx),
            Act::Settings => self.open_settings(window, cx),
            Act::Cloud(act) => self.run_cloud_act(act, window, cx),
        }
        cx.notify();
    }

    // ---- Rename and icon ----------------------------------------------------------------

    fn start_rename(&mut self, ws: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self
            .config()
            .workspaces
            .iter()
            .find(|w| w.id == ws)
            .map(|w| w.name.clone())
        else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.save_rename(cx);
            }
        });
        input.update(cx, |s, cx| s.select_all(window, cx));
        window.focus(&input.focus_handle(cx), cx);
        self.sidebar.rename = Some(Rename {
            ws,
            input,
            _sub: sub,
        });
        cx.notify();
    }

    fn save_rename(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.sidebar.rename.take() else {
            return;
        };
        let name: String = r.input.read(cx).value().trim().chars().take(64).collect();
        if !name.is_empty() {
            self.update(cx, |c| {
                if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == r.ws) {
                    w.name = name;
                }
            });
        }
        cx.notify();
    }

    fn open_icon_picker(&mut self, ws: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.config().workspaces.iter().find(|w| w.id == ws) else {
            return;
        };
        // The project's own folder (else its first chat's), top-level markers; none remote.
        let suggested = match (&w.machine_id, w.folder.as_str()) {
            (Some(_), _) => vec![],
            (None, "") => w.panes.first().map(|p| p.cwd.clone()).map_or(vec![], |d| {
                suggest_icons(&read_markers(&resolve_user_path(&d, &home_dir())))
            }),
            (None, dir) => suggest_icons(&read_markers(&resolve_user_path(dir, &home_dir()))),
        };
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search icons"));
        let sub = cx.subscribe_in(&query, window, |this, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                if let Some(pk) = this.sidebar.picker.as_mut() {
                    pk.cursor = 0;
                }
                cx.notify();
            }
        });
        window.focus(&query.focus_handle(cx), cx);
        self.sidebar.picker = Some(Picker {
            ws,
            general: false,
            query,
            suggested,
            grid: cx.focus_handle(),
            cursor: 0,
            scroll: ScrollHandle::new(),
            _sub: sub,
        });
        cx.notify();
    }

    fn pick_icon(&mut self, icon: String, cx: &mut Context<Self>) {
        if let Some(picker) = self.sidebar.picker.take() {
            self.update(cx, |c| {
                if let Some(w) = c.workspaces.iter_mut().find(|w| w.id == picker.ws) {
                    w.icon = icon;
                }
            });
        }
        cx.notify();
    }

    /// The picker's cells in grid order: the suggested ones (no query), then the tab's.
    fn picker_cells(&self, cx: &App) -> (Vec<String>, Vec<String>) {
        let Some(pk) = self.sidebar.picker.as_ref() else {
            return (vec![], vec![]);
        };
        let query = pk.query.read(cx).value().to_string();
        let suggested = if query.trim().is_empty() {
            pk.suggested.clone()
        } else {
            vec![]
        };
        (suggested, picker_icons(pk.general, &query))
    }

    /// Keys in the picker (`ProjectIconPicker`): ArrowDown from the search goes to the grid,
    /// arrows move through it 7 to a row, Enter (or Space) picks.
    fn picker_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (suggested, shown) = self.picker_cells(cx);
        let Some(pk) = self.sidebar.picker.as_mut() else {
            return;
        };
        let key = e.keystroke.key.as_str();
        let len = suggested.len() + shown.len();
        if !pk.grid.is_focused(window) {
            if key == "down" && pk.query.focus_handle(cx).is_focused(window) && len > 0 {
                pk.cursor = 0;
                pk.scroll.scroll_to_item(0);
                window.focus(&pk.grid, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        let at = pk.cursor.min(len.saturating_sub(1));
        if matches!(key, "enter" | "space") {
            if let Some(id) = suggested.into_iter().chain(shown).nth(at) {
                self.pick_icon(id, cx);
            }
            cx.stop_propagation();
            return;
        }
        let Some(next) = picker_step(at, len, key) else {
            return;
        };
        pk.cursor = next;
        // The body's children: the suggested heading and rows, then the tab's heading and rows.
        let ns = suggested.len();
        let row = if next == 0 {
            0
        } else if next < ns {
            1 + next / PICKER_COLS
        } else {
            let base = if ns > 0 {
                2 + ns.div_ceil(PICKER_COLS)
            } else {
                1
            };
            base + (next - ns) / PICKER_COLS
        };
        pk.scroll.scroll_to_item(row);
        cx.stop_propagation();
        cx.notify();
    }

    /// Change a project's icon (`ProjectIconPicker`): search, Tech / General, icons suggested
    /// from the folder, Remove icon. Arrows move through the grid, Enter picks, Esc closes.
    fn icon_picker_layer(
        &mut self,
        viewport: Size<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (suggested, shown) = self.picker_cells(cx);
        let picker = self.sidebar.picker.as_ref()?;
        let w = self
            .config()
            .workspaces
            .iter()
            .find(|w| w.id == picker.ws)?
            .clone();
        let p = pal(cx);
        // On a dialog `--hover`, `--sel` and `--line` are the text colour's fills (parts.css).
        let (hover, sel, line) = (p.tx.opacity(0.06), p.tx.opacity(0.105), p.tx.opacity(0.08));
        let query = picker.query.read(cx).value().to_string();
        let general = picker.general;
        let input = picker.query.clone();
        let (grid_focus, scroll) = (picker.grid.clone(), picker.scroll.clone());
        let len = suggested.len() + shown.len();
        // The cell the arrows are on: filled like a hovered one while the grid has focus.
        let at = grid_focus
            .is_focused(window)
            .then(|| picker.cursor.min(len.saturating_sub(1)));
        let ns = suggested.len();
        let cell = |ix: usize, id: String, cx: &mut Context<Self>| {
            let on = w.icon == id;
            let (tip, pick) = (icon_label(&id), id.clone());
            div()
                .id(SharedString::from(format!("pip-{id}")))
                .a11y_toggle(tip.clone(), on)
                .flex_1()
                .min_w(px(0.))
                .h(z(40.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(z(8.))
                .cursor_pointer()
                .when(on, |d| d.bg(sel))
                .when(at == Some(ix) && !on, |d| d.bg(hover))
                .hover(|s| s.bg(hover))
                .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
                .child(project_icon(&id, 20., p.mu))
                .on_click(cx.listener(move |this, _, _, cx| this.pick_icon(pick.clone(), cx)))
                .into_any_element()
        };
        // `.pip-grid`: 7 equal columns 2px apart; each row is one child of the body, so the
        // arrows can scroll it into view.
        let rows = |first: usize, ids: Vec<String>, cx: &mut Context<Self>| {
            let mut out = vec![];
            for (r, chunk) in ids.chunks(PICKER_COLS).enumerate() {
                let start = first + r * PICKER_COLS;
                let mut cells: Vec<AnyElement> = chunk
                    .iter()
                    .enumerate()
                    .map(|(i, id)| cell(start + i, id.clone(), cx))
                    .collect();
                cells.extend(
                    (chunk.len()..PICKER_COLS)
                        .map(|_| div().flex_1().min_w(px(0.)).into_any_element()),
                );
                out.push(
                    div()
                        .flex()
                        .gap(z(2.))
                        .px(z(10.))
                        .pb(z(2.))
                        .children(cells)
                        .into_any_element(),
                );
            }
            out
        };
        // `.pip-sec`.
        let section = |t: &'static str| {
            div()
                .pt(z(10.))
                .pb(z(4.))
                .px(z(14.))
                .text_size(z(11.5))
                .text_color(p.fa)
                .child(t)
                .into_any_element()
        };
        let tab = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            div()
                .id(id)
                .role(Role::Tab)
                .aria_label(label)
                .aria_selected(on)
                .px(z(10.))
                .py(z(4.))
                .rounded(z(6.))
                .cursor_pointer()
                .text_size(z(12.5))
                .text_color(if on { p.tx } else { p.fa })
                .when(on, |d| d.bg(sel))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(pk) = this.sidebar.picker.as_mut() {
                        pk.general = id == "pip-general";
                        pk.cursor = 0;
                    }
                    cx.notify();
                }))
        };
        let none = shown.is_empty();
        let current = if w.icon.is_empty() {
            "folder".to_string()
        } else {
            icon_label(&w.icon)
        };
        let has_icon = !w.icon.is_empty();
        let mut body: Vec<AnyElement> = vec![];
        if !suggested.is_empty() {
            body.push(section("Suggested from the folder"));
            body.extend(rows(0, suggested, cx));
        }
        body.push(section(if general { "General" } else { "Tech" }));
        body.extend(rows(ns, shown, cx));
        let tech_tab = tab("pip-tech", "Tech", !general, cx);
        let general_tab = tab("pip-general", "General", general, cx);
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    div()
                        .id("pip-overlay")
                        .occlude()
                        .w(viewport.width)
                        .h(viewport.height)
                        .flex()
                        .justify_center()
                        .items_start()
                        .pt(px(90.))
                        .bg(hsla(0., 0., 0., 0.45))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.sidebar.picker = None;
                                cx.notify();
                            }),
                        )
                        .child(
                            // `.dlg.pip`: min(380px, 100vw - 32px), no padding.
                            div()
                                .id("pip")
                                .a11y_dialog(format!("Icon for {}", w.name))
                                .w(z(380.))
                                .max_w(viewport.width - px(32.))
                                .max_h(viewport.height - px(140.))
                                .flex()
                                .flex_col()
                                .rounded(z(12.))
                                .bg(p.panel)
                                .shadow(crate::page::pop_shadow(cx))
                                .text_size(z(13.))
                                .text_color(p.tx)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .capture_key_down(cx.listener(Self::picker_key))
                                .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                                    if e.keystroke.key == "escape" {
                                        this.sidebar.picker = None;
                                        cx.stop_propagation();
                                        cx.notify();
                                    }
                                }))
                                .child(
                                    // `.pip-search`: 42px, a hairline under it.
                                    div()
                                        .flex_none()
                                        .h(z(42.))
                                        .px(z(14.))
                                        .flex()
                                        .items_center()
                                        .gap(z(8.))
                                        .border_b_1()
                                        .border_color(line)
                                        .child(glyph(Glyph::Search, 14., p.fa, p.panel))
                                        .child(div().flex_1().min_w(px(0.)).child(
                                            Input::new(&input).appearance(false).px_0().small(),
                                        )),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .pt(z(8.))
                                        .px(z(10.))
                                        .flex()
                                        .gap(z(2.))
                                        .child(tech_tab)
                                        .child(general_tab),
                                )
                                .child(
                                    // `.pip-body`: up to 330px, then it scrolls.
                                    div()
                                        .id("pip-body")
                                        .track_focus(&grid_focus)
                                        .track_scroll(&scroll)
                                        .min_h(px(0.))
                                        .max_h(z(330.))
                                        .overflow_y_scroll()
                                        .children(body)
                                        .when(none, |d| {
                                            d.child(
                                                div()
                                                    .mx(z(14.))
                                                    .my(z(8.))
                                                    .text_size(z(12.5))
                                                    .text_color(p.fa)
                                                    .child(format!(
                                                        "No icon matches “{}”.",
                                                        query.trim()
                                                    )),
                                            )
                                        }),
                                )
                                .child(
                                    // `.pip-ft`: a quiet Remove icon, the current icon's name.
                                    div()
                                        .flex_none()
                                        .mt(z(10.))
                                        .flex()
                                        .items_center()
                                        .gap(z(10.))
                                        .px(z(14.))
                                        .py(z(10.))
                                        .border_t_1()
                                        .border_color(line)
                                        .child(
                                            div()
                                                .id("pip-remove")
                                                .a11y_button("Remove icon")
                                                .h(z(30.))
                                                .px(z(13.))
                                                .flex()
                                                .items_center()
                                                .rounded(z(8.))
                                                .text_color(p.mu)
                                                .when(!has_icon, |d| d.opacity(0.5))
                                                .when(has_icon, |d| {
                                                    d.cursor_pointer()
                                                        .hover(|s| s.bg(hover).text_color(p.tx))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.pick_icon(String::new(), cx)
                                                        }))
                                                })
                                                .child("Remove icon"),
                                        )
                                        .child(
                                            div()
                                                .ml_auto()
                                                .font_family(crate::fonts::MONO)
                                                .text_size(z(11.))
                                                .text_color(p.fa)
                                                .child(current),
                                        ),
                                ),
                        ),
                ),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }
}

/// A project row in the hand (`[data-drag]::after`): raised on the panel colour.
fn lifted<E: Styled>(d: E, p: &Pal) -> E {
    d.rounded(z(8.))
        .bg(p.panel)
        .border_1()
        .border_color(p.line2)
        .shadow(vec![BoxShadow::new(
            px(0.),
            px(20.),
            hsla(0., 0., 0., 0.45),
        )
        .blur_radius(px(46.))
        .spread_radius(px(-18.))])
}

/// A Working / Background word: a light sweeps across it (#75, `sch-sweep`) rather than it
/// carrying a dot.
fn working_word(el: Div, word: &'static str, id: String, p: &Pal) -> AnyElement {
    crate::motion::sweep(el, SharedString::from(id), word, p.ok, p.fa, p.mu)
}

/// A square icon button (`.icon-btn`).
fn icon_btn(id: &'static str, g: Glyph, tip: String, on: bool, p: &Pal) -> Stateful<Div> {
    let p = *p;
    div()
        .id(id)
        .tab_ring(p.acct)
        .a11y_button(tip.clone())
        .size(z(30.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(z(6.))
        .cursor_pointer()
        .map(|d| {
            crate::motion::hover_fill(d, id, on.then(|| p.tx.opacity(0.105)), p.tx.opacity(0.105))
        })
        .tooltip(move |window, cx| crate::tooltip::tip(tip.clone()).build(window, cx))
        .child(glyph(g, 16., p.mu, p.side))
}

/// A shortcut hint (`kbd` in parts.css): no box, 12px in the UI font, faint.
fn kbd_el(text: String, p: &Pal, _: &App) -> Div {
    div()
        .flex_none()
        .font_family(crate::fonts::UI)
        .text_size(z(12.))
        .text_color(p.fa)
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    // `super::*` brings gpui's `test` attribute (through `gpui_kit::*`); these are plain tests.
    use core::prelude::v1::test;

    #[test]
    fn suggests_icons_from_marker_files() {
        let files = |pairs: &[(&'static str, &str)]| -> HashMap<&'static str, String> {
            pairs.iter().map(|(k, v)| (*k, v.to_string())).collect()
        };
        assert_eq!(
            suggest_icons(&files(&[(
                "package.json",
                r#"{"dependencies":{"next":"1","react":"1"},"devDependencies":{"typescript":"5"}}"#
            )])),
            ["dev:nextjs", "mit:react", "mit:typescript"]
        );
        assert_eq!(
            suggest_icons(&files(&[
                ("composer.json", "laravel/framework"),
                ("Dockerfile", "")
            ])),
            ["mit:laravel", "mit:docker"]
        );
        assert_eq!(
            suggest_icons(&files(&[("package.json", "not json"), ("Cargo.toml", "")])),
            ["mit:nodejs", "mit:rust"]
        );
        assert!(suggest_icons(&HashMap::new()).is_empty());
    }

    #[test]
    fn icon_ids_and_bundled_sets() {
        assert!(valid_icon_id("mit:react"));
        assert!(!valid_icon_id("🦀"));
        assert!(!valid_icon_id("mit:React"));
        assert!(!valid_icon_id("x:react"));
        // Unknown ids draw the folder; every suggested id exists.
        assert!(chosen_icon("mit:nope").is_none() && chosen_icon(DEFAULT_ICON).is_none());
        assert!(chosen_icon("mit:react").is_some());
        for id in [
            "dev:nextjs",
            "mit:nuxt",
            "mit:angular",
            "mit:svelte",
            "mit:astro",
            "dev:electron",
            "mit:tauri",
            "mit:vue",
            "mit:react",
            "mit:vite",
            "mit:typescript",
            "mit:nodejs",
            "mit:rust",
            "mit:go",
            "mit:django",
            "mit:python",
            "dev:flutter",
            "mit:ruby",
            "mit:docker",
            "mit:laravel",
            "mit:php",
            "dev:spring",
            "mit:kotlin",
            "mit:java",
        ] {
            assert!(project_icons().contains_key(id), "{id}");
        }
        assert!(provider_logos().contains_key("claude"));
        assert!(picker_icons(true, "").iter().all(|i| i.starts_with("ms:")));
        assert!(picker_icons(false, "react").contains(&"mit:react".to_string()));
        assert!(picker_icons(false, "")
            .iter()
            .all(|i| !i.starts_with("mit:folder-")));
        assert_eq!(icon_label("mit:react-ts"), "react ts");
    }

    #[test]
    fn picker_arrows_walk_a_seven_column_grid() {
        assert_eq!(picker_step(0, 20, "right"), Some(1));
        assert_eq!(picker_step(0, 20, "left"), Some(0));
        assert_eq!(picker_step(3, 20, "down"), Some(10));
        assert_eq!(picker_step(10, 20, "up"), Some(3));
        assert_eq!(picker_step(3, 20, "up"), Some(0));
        assert_eq!(picker_step(16, 20, "down"), Some(19));
        assert_eq!(picker_step(0, 0, "down"), None);
        assert_eq!(picker_step(0, 20, "enter"), None);
    }

    #[test]
    fn labels() {
        assert_eq!(ago(0, 30_000), "now");
        assert_eq!(ago(0, 5 * 60_000), "5m");
        assert_eq!(ago(0, 3 * 3_600_000), "3h");
        assert_eq!(folder_name("~/code/api/"), "api");
        assert_eq!(plural(1, "pane", "panes"), "1 pane");
        if !cfg!(target_os = "macos") {
            assert_eq!(
                binding_hint(&Binding {
                    modifier: Some(wraithgrid_core::shortcuts::Modifier::Mod),
                    shift: true,
                    alt: false,
                    code: "KeyN".into()
                }),
                "Ctrl+Shift+N"
            );
            assert_eq!(chord(&["mod", "shift", "3"]), "Ctrl+Shift+3");
        }
    }
}
