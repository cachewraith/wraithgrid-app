//! What belongs to the app and not to one of its windows (#280, ADR 0011): the config's one
//! store, the host connection, the views of chats, terminals and previews with their states,
//! usage, jobs, bots, web access, team runs, the updater, the tray. Every window's [`Shell`]
//! holds the same `AppState` and derefs to it, so `self.chats` is one map for all of them.
//! Background work runs once for the app and acts through [`Lead`], the window used last.

use std::cell::{Cell, Ref, RefCell, RefMut};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::*;
use wraithgrid_core::config::Config;
use wraithgrid_core::host::client::PaneHost;
use wraithgrid_core::store::ConfigStore;
use wraithgrid_usage::store::{PaneOwner, UsageStore, UsageStoreDeps};

use super::{Shell, UpdateState};
use crate::runtime::Router;

/// How often work that waits for a window looks for one (`Lead::finish`).
const WINDOW_WAIT: Duration = Duration::from_millis(500);

/// One value for every window. Borrow it for a statement, never across a call into a shell: the
/// borrow is tied to the shell it came from, so the compiler refuses most such calls.
/// A change is noted, and the next `notify` of any window redraws the others too.
pub(crate) struct Shared<T> {
    value: Rc<RefCell<T>>,
    changed: Rc<Cell<bool>>,
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared {
            value: self.value.clone(),
            changed: self.changed.clone(),
        }
    }
}

impl<T> Shared<T> {
    fn new(changed: &Rc<Cell<bool>>, value: T) -> Self {
        Shared {
            value: Rc::new(RefCell::new(value)),
            changed: changed.clone(),
        }
    }

    pub fn read(&self) -> Ref<'_, T> {
        self.value.borrow()
    }

    pub fn write(&self) -> RefMut<'_, T> {
        self.changed.set(true);
        self.value.borrow_mut()
    }

    pub fn set(&self, value: T) {
        // The old value is dropped after the borrow: it may be a task or a view.
        let _old = self.replace(value);
    }

    pub fn replace(&self, value: T) -> T {
        std::mem::replace(&mut *self.write(), value)
    }
}

impl<T: Default> Shared<T> {
    pub fn take(&self) -> T {
        self.replace(T::default())
    }
}

impl Shared<bool> {
    /// True the first time only, whichever window asks.
    pub fn once(&self) -> bool {
        !self.replace(true)
    }
}

/// Lookups hand out clones (a view is a handle), so nothing stays borrowed.
impl<V: Clone> Shared<HashMap<String, V>> {
    pub fn get(&self, key: &str) -> Option<V> {
        self.read().get(key).cloned()
    }

    pub fn insert(&self, key: String, value: V) -> Option<V> {
        self.write().insert(key, value)
    }

    pub fn remove(&self, key: &str) -> Option<V> {
        // Not a change when there is nothing: every frame may ask.
        if !self.contains_key(key) {
            return None;
        }
        self.write().remove(key)
    }

    pub fn values(&self) -> Vec<V> {
        self.read().values().cloned().collect()
    }

    pub fn entries(&self) -> Vec<(String, V)> {
        (self.read().iter())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
}

impl<V> Shared<HashMap<String, V>> {
    pub fn contains_key(&self, key: &str) -> bool {
        self.read().contains_key(key)
    }
}

/// The accounts' limits, in the order the usage crate keeps them.
impl<V: Clone> Shared<BTreeMap<String, V>> {
    pub fn get(&self, key: &str) -> Option<V> {
        self.read().get(key).cloned()
    }

    pub fn insert(&self, key: String, value: V) -> Option<V> {
        self.write().insert(key, value)
    }
}

impl Shared<HashSet<String>> {
    pub fn contains(&self, id: &str) -> bool {
        self.read().contains(id)
    }

    pub fn insert(&self, id: String) -> bool {
        self.write().insert(id)
    }

    pub fn remove(&self, id: &str) -> bool {
        self.contains(id) && self.write().remove(id)
    }
}

type Job = Shared<Option<Task<()>>>;
type ById<V> = Shared<HashMap<String, V>>;

/// The app's part, the same for every window. Cloning it clones handles.
#[derive(Clone)]
pub struct AppState {
    changed: Rc<Cell<bool>>,
    /// Every window's shell, the one used last first. Closed to the tray, the last one stays,
    /// without a window.
    windows: Rc<RefCell<Vec<Open>>>,
    /// The Wraithgrid account; until signed in a window shows only its gate.
    pub(super) cloud: Arc<crate::cloud::Cloud>,
    pub(super) _cloud_task: Job,
    /// The config's only writer. A window reads its own copy (`Shell::config`).
    pub(super) store: Shared<ConfigStore>,
    pub(super) host: Arc<PaneHost>,
    pub(super) router: Arc<Router>,
    pub(super) terminals: ById<Entity<crate::terminal::TerminalView>>,
    pub(super) chats: ById<Entity<crate::chat_view::ChatView>>,
    /// Each chat's status, for its header dot.
    pub(super) chat_states: ById<wraithgrid_chat::ChatStatus>,
    /// Web preview panes' views (#74), made when first shown.
    pub(super) previews: ById<Entity<crate::preview_view::PreviewView>>,
    /// The views of tabs that show a file or a diff (`docs.rs`), made when first shown.
    pub(super) file_tabs: ById<Entity<crate::files_view::FilesView>>,
    pub(super) diff_tabs: ById<Entity<crate::changes::ChangesPanel>>,
    /// Which window each of these views is live in, and what that window hears of it
    /// (`windows.rs`), by the view's key.
    pub(super) homes: ById<Rc<super::windows::Home>>,
    /// Quitting: the chats are left or stopped, nothing starts any more, and windows that close
    /// now are not closed by the user, and come back.
    pub(super) leaving: Shared<bool>,
    /// The host is being asked which chats went on without a window (`host_chats.rs`): till
    /// then a chat with no view may be at work.
    pub(super) opening_host_chats: Shared<bool>,
    /// Shown while no window is open but the app keeps running (`keepInTray`).
    pub(super) tray: Shared<Option<crate::tray::Tray>>,
    pub(super) _tray_tasks: Shared<Vec<Task<()>>>,
    pub(super) _second_launch: Job,
    /// A window was attached once: later ones are reopens from the tray.
    pub(super) opened: Shared<bool>,
    /// The loops that never end were started.
    pub(super) polling: Shared<bool>,
    /// Each machine's host (H5), by machine id, with the ssh host it was made for.
    pub(super) remotes: ById<(String, Arc<wraithgrid_remote::RemoteHost>)>,
    /// Scheduled runs started by this launch (`live_key`); others left running are stale.
    pub(super) live_runs: Shared<HashSet<String>>,
    /// Jobs that wait for a pull request, a check, an issue or a webhook (#284).
    pub(super) events: Shared<super::events::Events>,
    /// Chat panes opened as terminals this session (until the chat view is ported).
    pub(super) as_terminal: Shared<HashSet<String>>,
    /// Panes whose sign-in banner was closed, and those where /login was run.
    pub(super) banner_hidden: Shared<HashSet<String>>,
    pub(super) login_started: Shared<HashSet<String>>,
    /// Account-switch questions waiting, oldest first (#161).
    pub(super) switch_asks: Shared<Vec<super::auto_switch::SwitchAsk>>,
    /// Panes answered Stay, by the account they stayed on.
    pub(super) switch_declined: ById<String>,
    pub(super) told_none_left: Shared<HashSet<String>>,
    pub(super) switching: Shared<HashSet<String>>,
    /// `chatFrom`: where a new chat moved from (its first screen's "Back to …").
    pub(super) chat_from: ById<String>,
    /// This version, once after an update restarted the app ("Updated to X").
    pub(super) updated_to: Shared<Option<String>>,
    /// Computer use (#289), from an agent's first call on.
    pub(super) computer: Shared<Option<super::computer::Computer>>,
    /// Each pane's state in the host (running, idle, blocked, exited), polled.
    pub(super) states: ById<String>,
    /// When each pane started its current run, for "done" notifications.
    pub(super) running_since: ById<Instant>,
    /// When each chat started working, for "done" after a real run (`alerts.rs`).
    pub(super) chat_since: ById<Instant>,
    pub(super) _poll: Job,
    pub(super) save_task: Job,
    pub(super) gui_task: Job,
    pub(super) update: Shared<UpdateState>,
    /// Each shown pane folder's branch and changed count, polled.
    pub(super) git_heads: ById<wraithgrid_git::GitStatus>,
    /// usage.json, shared with the poll; and the latest limits per account.
    pub(super) usage: Arc<Mutex<UsageStore>>,
    pub(super) limits: Shared<BTreeMap<String, wraithgrid_usage::model::AccountLimits>>,
    /// Who each pane belongs to, for the usage store's turn records.
    pub(super) owners: Arc<Mutex<HashMap<String, PaneOwner>>>,
    pub(super) _usage_save: Job,
    pub(super) _usage_task: Job,
    pub(super) _schedule_task: Job,
    pub(super) _git_task: Job,
    pub(super) _update_task: Job,
    /// Set when the Electron app runs on the same config: nothing may start or be saved.
    pub(super) blocked: Option<String>,
    /// Each account's plan once a status check said it ("Pro", "Max").
    pub(super) plans: ById<String>,
    pub(super) _plan_task: Job,
    /// Each pane's process id in the host, for the close confirm.
    pub(super) pids: ById<i64>,
    /// When each terminal's process was first seen ended (ms), for its exit bar.
    pub(super) ended_at: ById<i64>,
    /// The update bar's Later and its 30-minute check (2.16, `update_bar.rs`).
    pub(super) alerts: Shared<super::update_bar::UpdateBar>,
    /// Web access: the relay socket and paired browsers (#194, `web.rs`).
    pub(super) web: Shared<super::web::Web>,
    /// The job running in each chat drawer's shell (its process group), polled (#207).
    pub(super) drawer_jobs: ById<i32>,
    /// When Stop (Ctrl+C) was sent to a pty, for Force stop after a while (`drawer.rs`).
    pub(super) stop_sent: ById<Instant>,
    /// Teams with a coordinator (#282, `coordinator.rs`).
    pub(super) teams: Shared<super::coordinator::Teams>,
    /// Sign-in alerts, notification clicks, the terminal bell, Start in tray (#259).
    pub(super) notices: Shared<super::alerts::Notices>,
}

/// A window's shell, and the window while there is one.
struct Open {
    /// Its record in the config (`wraithgrid_core::windows`).
    id: String,
    shell: Entity<Shell>,
    window: Option<AnyWindowHandle>,
    /// In front, and the panes that can be seen in it.
    active: bool,
    watched: Vec<String>,
}

impl AppState {
    pub fn new(
        store: ConfigStore,
        host: Arc<PaneHost>,
        router: Arc<Router>,
        blocked: Option<String>,
    ) -> Self {
        let owners = Arc::new(Mutex::new(super::pane_owners(store.get())));
        let usage = UsageStore::new(UsageStoreDeps::new(
            wraithgrid_core::paths::current_user_data_dir().join("usage.json"),
            Box::new({
                let owners = owners.clone();
                move |pane| owners.lock().unwrap().get(pane).cloned()
            }),
        ));
        let changed = Rc::new(Cell::new(false));
        let c = &changed;
        macro_rules! empty {
            () => {
                Shared::new(c, Default::default())
            };
        }
        let app = AppState {
            windows: Rc::default(),
            cloud: crate::cloud::Cloud::load(),
            _cloud_task: empty!(),
            store: Shared::new(c, store),
            host,
            router,
            terminals: empty!(),
            chats: empty!(),
            chat_states: empty!(),
            previews: empty!(),
            file_tabs: empty!(),
            diff_tabs: empty!(),
            homes: empty!(),
            leaving: empty!(),
            opening_host_chats: empty!(),
            tray: empty!(),
            _tray_tasks: empty!(),
            _second_launch: empty!(),
            opened: empty!(),
            polling: empty!(),
            remotes: empty!(),
            live_runs: empty!(),
            events: empty!(),
            as_terminal: empty!(),
            banner_hidden: empty!(),
            login_started: empty!(),
            switch_asks: empty!(),
            switch_declined: empty!(),
            told_none_left: empty!(),
            switching: empty!(),
            chat_from: empty!(),
            updated_to: empty!(),
            computer: empty!(),
            states: empty!(),
            running_since: empty!(),
            chat_since: empty!(),
            _poll: empty!(),
            save_task: empty!(),
            gui_task: empty!(),
            update: Shared::new(c, UpdateState::Idle),
            git_heads: empty!(),
            usage: Arc::new(Mutex::new(usage)),
            limits: empty!(),
            owners,
            _usage_save: empty!(),
            _usage_task: empty!(),
            _schedule_task: empty!(),
            _git_task: empty!(),
            _update_task: empty!(),
            blocked,
            plans: empty!(),
            _plan_task: empty!(),
            pids: empty!(),
            ended_at: empty!(),
            alerts: empty!(),
            web: empty!(),
            drawer_jobs: empty!(),
            stop_sent: empty!(),
            teams: empty!(),
            notices: empty!(),
            changed,
        };
        app.sync_globals(app.store.read().get());
        app
    }

    /// The parts of the config the views read without a shell.
    pub fn sync_globals(&self, c: &Config) {
        crate::motion::sync(&c.settings.prefs);
        crate::chat_view::prefs::sync(&c.settings.prefs);
        crate::chat_view::saved::sync(&c.settings.saved_prompts);
        crate::terminal::sync_prefs(&c.settings.prefs);
    }

    /// A new shell joins the app. When it changed something of everybody's and is redrawn, the
    /// other windows are too.
    pub fn join(&self, shell: Entity<Shell>, cx: &mut App) {
        let id = shell.read(cx).id.clone();
        let app = self.clone();
        cx.observe(&shell, move |shell, cx| {
            if app.changed.take() {
                app.redraw_others(&shell, cx);
            }
        })
        .detach();
        self.windows.borrow_mut().insert(
            0,
            Open {
                id,
                shell,
                window: None,
                active: true,
                watched: vec![],
            },
        );
    }

    /// Draws every window again.
    pub fn redraw(&self, cx: &mut App) {
        for shell in self.shells() {
            shell.update(cx, |_, cx| cx.notify());
        }
    }

    /// The same for the windows other than `me`, once `me` is done.
    pub fn redraw_others(&self, me: &Entity<Shell>, cx: &mut App) {
        for other in self.shells().into_iter().filter(|s| s != me) {
            cx.defer(move |cx| other.update(cx, |_, cx| cx.notify()));
        }
    }

    pub fn shells(&self) -> Vec<Entity<Shell>> {
        (self.windows.borrow().iter())
            .map(|w| w.shell.clone())
            .collect()
    }

    /// `shell` is shown in `window` from now on, and is the one used last.
    pub fn shown_in(&self, shell: &Entity<Shell>, window: AnyWindowHandle) {
        for w in self.windows.borrow_mut().iter_mut() {
            if w.shell == *shell {
                w.window = Some(window);
            }
        }
        self.used(shell);
    }

    /// The user turned to this window.
    pub fn used(&self, shell: &Entity<Shell>) {
        let mut windows = self.windows.borrow_mut();
        if let Some(at) = windows.iter().position(|w| w.shell == *shell) {
            let w = windows.remove(at);
            windows.insert(0, w);
        }
    }

    /// The window's gone; its shell stays (the tray).
    pub fn hidden(&self, shell: &Entity<Shell>) {
        for w in self.windows.borrow_mut().iter_mut() {
            if w.shell == *shell {
                w.window = None;
            }
        }
    }

    /// How many windows are open.
    pub fn open_windows(&self) -> usize {
        (self.windows.borrow().iter())
            .filter(|w| w.window.is_some())
            .count()
    }

    /// The open window with this record.
    pub fn window_named(&self, id: &str) -> Option<(Entity<Shell>, AnyWindowHandle)> {
        let windows = self.windows.borrow();
        let w = windows.iter().find(|w| w.id == id)?;
        Some((w.shell.clone(), w.window?))
    }

    /// The shell shown in the platform window `at`, and its record's id.
    pub fn shell_in(&self, at: WindowId) -> Option<(Entity<Shell>, String)> {
        let windows = self.windows.borrow();
        let w = (windows.iter()).find(|w| w.window.is_some_and(|w| w.window_id() == at))?;
        Some((w.shell.clone(), w.id.clone()))
    }

    /// The window closed for good.
    pub fn forget(&self, shell: &Entity<Shell>) {
        self.windows.borrow_mut().retain(|w| w.shell != *shell);
    }

    /// The window goes on under another record: the main one closed.
    pub fn rename(&self, shell: &Entity<Shell>, id: &str) {
        for w in self.windows.borrow_mut().iter_mut() {
            if w.shell == *shell {
                w.id = id.to_string();
            }
        }
    }

    pub fn active(&self, id: &str, active: bool) {
        for w in self.windows.borrow_mut().iter_mut() {
            if w.id == id {
                w.active = active;
            }
        }
    }

    pub fn watched(&self, id: &str, panes: Vec<String>) {
        for w in self.windows.borrow_mut().iter_mut() {
            if w.id == id {
                w.watched = panes;
                return;
            }
        }
    }

    /// A window other than `me` is in front, and with `pane` that pane can be seen in it.
    pub fn other_in_front(&self, me: &str, pane: Option<&str>) -> bool {
        self.windows.borrow().iter().any(|w| {
            let seen = pane.is_none_or(|p| w.watched.iter().any(|x| x == p));
            w.id != me && w.window.is_some() && w.active && seen
        })
    }

    /// The window other than `me` that is in front.
    pub fn other_active(&self, me: &str) -> Option<Entity<Shell>> {
        (self.windows.borrow().iter())
            .find(|w| w.id != me && w.window.is_some() && w.active)
            .map(|w| w.shell.clone())
    }

    /// The window that acts for the app.
    pub fn lead(&self) -> Lead {
        Lead {
            windows: self.windows.clone(),
            store: self.store.clone(),
            at: None,
        }
    }
}

/// The window used last: background work, a command, a link or a click on a notification acts
/// in it. Stands where a `WeakEntity<Shell>` would, but goes on when that window closes.
#[derive(Clone)]
pub struct Lead {
    windows: Rc<RefCell<Vec<Open>>>,
    store: Shared<ConfigStore>,
    at: Option<String>,
}

impl Lead {
    /// The window that has this pane, while there is one; else the one used last.
    pub fn holding(self, pane: &str) -> Self {
        let at = wraithgrid_core::windows::window_of(self.store.read().get(), pane);
        Lead { at, ..self }
    }

    /// The window with this record, while it is open; else the one used last.
    pub fn at(self, id: &str) -> Self {
        let at = Some(id.to_string());
        Lead { at, ..self }
    }

    /// The window that shows this project's panes: the one used last if it does.
    pub fn showing(self, ws: &str) -> Self {
        let holders = wraithgrid_core::windows::holders(self.store.read().get(), ws);
        let first = |w: &&Open| holders.contains(&w.id);
        let at = (self.windows.borrow().iter().find(first)).map(|w| w.id.clone());
        Lead { at, ..self }
    }

    fn ordered<R>(&self, f: impl FnMut(&Open) -> Option<R> + Copy) -> Option<R> {
        let windows = self.windows.borrow();
        let named = windows.iter().find(|w| Some(&w.id) == self.at.as_ref());
        named.and_then(f).or_else(|| windows.iter().find_map(f))
    }

    /// Its shell, also without a window (in the tray).
    pub fn upgrade(&self) -> Option<Entity<Shell>> {
        self.ordered(|w| Some(w.shell.clone()))
    }

    /// Its shell and window; None while no window is open.
    pub fn open(&self) -> Option<(Entity<Shell>, AnyWindowHandle)> {
        self.ordered(|w| Some((w.shell.clone(), w.window?)))
    }

    pub fn update<R>(
        &self,
        cx: &mut AsyncApp,
        f: impl FnOnce(&mut Shell, &mut Context<Shell>) -> R,
    ) -> anyhow::Result<R> {
        let shell = self.upgrade().ok_or_else(|| anyhow::anyhow!("no shell"))?;
        Ok(cx.update(|cx| shell.update(cx, f)))
    }

    /// For the end of something the user started (a worktree being made for a message, a race):
    /// it is not lost when that window closes meanwhile. Done in another one then, or, in the
    /// tray, once a window is open again. None: the app is over.
    pub async fn finish<R>(
        &self,
        cx: &mut AsyncApp,
        f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
    ) -> Option<R> {
        let mut f = Some(f);
        loop {
            let mut done = None;
            let _ = self.update_in(cx, |s, window, cx| {
                done = f.take().map(|f| f(s, window, cx));
            });
            if done.is_some() || f.is_none() {
                return done;
            }
            self.upgrade()?;
            cx.background_executor().timer(WINDOW_WAIT).await;
        }
    }

    /// Err while no window is open: skip this time, don't stop.
    pub fn update_in<R>(
        &self,
        cx: &mut AsyncApp,
        f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
    ) -> anyhow::Result<R> {
        let (shell, window) = self.open().ok_or_else(|| anyhow::anyhow!("no window"))?;
        window.update(cx, |_, window, cx| {
            shell.update(cx, |s, cx| f(s, window, cx))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{ById, Cell, HashMap, Rc, Shared};

    #[test]
    fn a_change_is_noted_once_and_a_look_is_none() {
        let changed = Rc::new(Cell::new(false));
        let map: ById<i32> = Shared::new(&changed, HashMap::new());
        let twin = map.clone();
        assert_eq!(map.get("a"), None);
        assert_eq!(map.remove("a"), None);
        assert!(!changed.take());
        map.insert("a".into(), 1);
        assert!(changed.take());
        assert_eq!(twin.get("a"), Some(1));
        assert!(!changed.take());
        assert_eq!(twin.remove("a"), Some(1));
        assert!(!map.contains_key("a"));
        assert!(changed.take());
    }

    #[test]
    fn the_loops_start_with_the_first_window_only() {
        let polling = Shared::new(&Rc::default(), false);
        let windows = [polling.clone(), polling.clone(), polling];
        let started: Vec<bool> = windows.iter().map(Shared::once).collect();
        assert_eq!(started, [true, false, false]);
    }
}
