//! Plugins for Wraithgrid's own window (#290, ADR 0007): a WebAssembly file and a manifest that
//! add palette commands, a side panel, settings and themes, and hear about events. A plugin runs
//! in a sandbox on a thread of its own (`engine`, `run`) and reaches the app only through the
//! `broker`, which checks what the user agreed to at every call.
//!
//! `Plugins` is what the window holds. Its slow calls (reading, installing, starting) say so and
//! belong on a background thread; `command`, `action`, `event` and `list` never wait for one.
//! This crate must never depend on `cloud`, `relay` or `mods` (a test checks).

mod broker;
mod catalog;
mod data;
mod engine;
mod files;
mod manifest;
mod net;
mod panel;
mod permission;
mod run;
#[cfg(test)]
mod tests;
mod text;
mod themes;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, Weak};
use std::time::{Duration, Instant, SystemTime};
use wraithgrid_i18n::t;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use wraithgrid_core::store::write_file_atomic;
use wraithgrid_themes::{AppTheme, FetchFn};

pub use broker::{Chat, Desk, Happened, Message, Out, Project, Tool, World};
pub use catalog::{Blocked, Catalog, Entry, Listed, CATALOG_URL, SHOT};
pub use manifest::{Command, Event, Field, FieldKind, Manifest, PanelInfo, FILE, MODULE};
pub use panel::{Action, Node, State};
pub use permission::{can_send_away, Asks, Grant, Permission};

use broker::Session;
use catalog::sha256;
use engine::Checked;
use run::{Msg, Running};

/// A start may load the module, work for its two seconds and wait for one network request.
const START_WAIT: Duration = Duration::from_secs(20);
const STATE: &str = "state.json";

/// Where a plugin came from. The same id from elsewhere is another plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind")]
pub enum Source {
    Catalog {
        repo: String,
        commit: String,
    },
    /// A folder on this computer, while writing it.
    Folder {
        path: PathBuf,
    },
}

impl Source {
    fn same(&self, o: &Source) -> bool {
        match (self, o) {
            (Source::Catalog { .. }, Source::Catalog { .. }) => true,
            (Source::Folder { path: a }, Source::Folder { path: b }) => a == b,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    source: Source,
    version: String,
    /// The SHA-256 of what was agreed to and runs.
    files: BTreeMap<String, String>,
    enabled: bool,
    /// Why it is off, when the user didn't turn it off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    #[serde(default)]
    grant: Grant,
    salt: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Saves {
    #[serde(default)]
    plugins: BTreeMap<String, Saved>,
    /// The last list read, so a blocked build stays off without a connection.
    #[serde(default)]
    blocked: Vec<Blocked>,
}

struct Live {
    running: Running,
    grant: Arc<RwLock<Grant>>,
}

#[derive(Default)]
struct Inner {
    saved: Saves,
    manifests: BTreeMap<String, Arc<Manifest>>,
    live: BTreeMap<String, Live>,
    /// A local folder's files as they were last looked at.
    stamps: BTreeMap<String, Vec<Option<(u64, SystemTime)>>>,
    /// Local plugins whose files changed and that wait for **Reload**.
    changed: BTreeSet<String>,
}

/// One plugin as Settings lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub manifest: Arc<Manifest>,
    pub source: Source,
    pub enabled: bool,
    pub running: bool,
    pub problem: Option<String>,
    pub grant: Grant,
    /// Its files on disk are newer than what runs.
    pub changed: bool,
}

/// A version that was read and checked, for the user to agree to.
#[derive(Clone)]
pub struct Offer {
    pub manifest: Arc<Manifest>,
    pub source: Source,
    /// What the user didn't agree to before: all of it at a first install.
    pub new: Vec<Permission>,
    /// The version there now, from the same source.
    pub updates: Option<String>,
    /// Another plugin of this id is there: its settings and data go.
    pub replaces: bool,
    /// The dialog has to say that what it reads can be sent away.
    pub sends_away: bool,
    pub projects: BTreeSet<String>,
    files: BTreeMap<String, Vec<u8>>,
}

impl Offer {
    /// Nothing to ask: an update inside what was agreed to.
    pub fn agreed(&self) -> bool {
        self.updates.is_some() && self.new.is_empty() && !self.replaces
    }
}

pub struct Plugins {
    dir: PathBuf,
    app: String,
    desk: Arc<dyn Desk>,
    world: Arc<RwLock<World>>,
    fetch: FetchFn,
    inner: Mutex<Inner>,
    /// One install, start or removal at a time. Never held while `inner` is waited for by the
    /// window.
    work: Mutex<()>,
    me: Weak<Plugins>,
}

fn salt() -> String {
    let mut b = [0u8; 16];
    // Without randomness the names would be the same on every computer: better to stop.
    getrandom::fill(&mut b).expect("the system gives random numbers");
    b.iter().map(|b| format!("{b:02x}")).collect()
}

impl Plugins {
    /// Reads what is installed; nothing runs until `start_all`. `dir`: `<userData>/plugins`.
    pub fn open(dir: PathBuf, app: &str, desk: Arc<dyn Desk>, fetch: FetchFn) -> Arc<Plugins> {
        let saved: Saves = fs::read_to_string(dir.join(STATE))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let mut inner = Inner {
            saved,
            ..Inner::default()
        };
        let ids: Vec<String> = inner.saved.plugins.keys().cloned().collect();
        for id in ids {
            let s = &inner.saved.plugins[&id];
            let m = fs::read(Plugins::code_dir(&dir, &id, s).join(FILE))
                .map_err(|_| t!("Its files are gone.").to_string())
                .and_then(|b| Manifest::parse(&b))
                .and_then(|m| {
                    let ok = m.id == id;
                    ok.then_some(m).ok_or(t!("Its id has changed.").to_string())
                });
            match m {
                Ok(m) => {
                    inner.manifests.insert(id, Arc::new(m));
                }
                Err(e) => {
                    if let Some(s) = inner.saved.plugins.get_mut(&id) {
                        s.problem = Some(e);
                    }
                }
            }
        }
        Arc::new_cyclic(|me| Plugins {
            dir,
            app: app.to_string(),
            desk,
            world: Arc::default(),
            fetch,
            inner: Mutex::new(inner),
            work: Mutex::default(),
            me: me.clone(),
        })
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn working(&self) -> MutexGuard<'_, ()> {
        self.work.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn code_dir(dir: &Path, id: &str, s: &Saved) -> PathBuf {
        match &s.source {
            Source::Catalog { .. } => dir.join(id).join(&s.version),
            Source::Folder { path } => path.clone(),
        }
    }

    fn data_dir(&self, id: &str) -> PathBuf {
        self.dir.join(id).join("data")
    }

    fn save(&self, inner: &Inner) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&inner.saved).unwrap_or_default();
        fs::create_dir_all(&self.dir)
            .and_then(|()| write_file_atomic(&self.dir.join(STATE), &text))
            .map_err(|e| format!("The plugins could not be saved: {e}"))
    }

    /// What the window shows now.
    pub fn set_world(&self, w: World) {
        *self.world.write().unwrap_or_else(PoisonError::into_inner) = w;
    }

    pub fn world(&self) -> World {
        let w = self.world.read().unwrap_or_else(PoisonError::into_inner);
        w.clone()
    }

    pub fn list(&self) -> Vec<Installed> {
        let inner = self.inner();
        (inner.saved.plugins.iter())
            .filter_map(|(id, s)| {
                Some(Installed {
                    manifest: inner.manifests.get(id)?.clone(),
                    source: s.source.clone(),
                    enabled: s.enabled,
                    running: inner.live.contains_key(id),
                    problem: s.problem.clone(),
                    grant: s.grant.clone(),
                    changed: inner.changed.contains(id),
                })
            })
            .collect()
    }

    /// Installed ones whose files can't be read any more: they can only be removed.
    pub fn broken(&self) -> Vec<(String, String)> {
        let inner = self.inner();
        (inner.saved.plugins.iter())
            .filter(|(id, _)| !inner.manifests.contains_key(*id))
            .map(|(id, s)| (id.clone(), s.problem.clone().unwrap_or_default()))
            .collect()
    }

    /// Starts everything that is on. Slow.
    pub fn start_all(&self) {
        let _work = self.working();
        let on: Vec<String> = (self.inner().saved.plugins.iter())
            .filter(|(_, s)| s.enabled)
            .map(|(id, _)| id.clone())
            .collect();
        for id in on {
            let _ = self.start(&id);
        }
    }

    /// Reads, checks and starts one, and keeps why it didn't.
    fn start(&self, id: &str) -> Result<(), String> {
        let got = self.try_start(id);
        let mut inner = self.inner();
        if let Some(s) = inner.saved.plugins.get_mut(id) {
            s.problem = got.as_ref().err().cloned();
        }
        let _ = self.save(&inner);
        drop(inner);
        self.desk.tell(id, Out::Changed);
        got
    }

    fn try_start(&self, id: &str) -> Result<(), String> {
        let (saved, manifest, blocked) = {
            let inner = self.inner();
            let s = inner
                .saved
                .plugins
                .get(id)
                .ok_or(t!("It is not installed."))?;
            let m = inner.manifests.get(id).ok_or(t!("Its files are gone."))?;
            (s.clone(), m.clone(), inner.saved.blocked.clone())
        };
        if let Some(why) = manifest.too_new_for(&self.app) {
            return Err(why);
        }
        let dir = Plugins::code_dir(&self.dir, id, &saved);
        let mut wasm = Vec::new();
        // What is checked is what runs: each file is read once.
        for (name, want) in &saved.files {
            let max = if name == MODULE {
                engine::MODULE_MAX
            } else {
                2_000_000
            };
            let bytes = read_capped(&dir.join(name), max)?;
            if &sha256(&bytes) != want {
                return Err(match saved.source {
                    Source::Folder { .. } => t!("Its files changed. Reload it to run them.").into(),
                    Source::Catalog { .. } => {
                        t!("Its files are not the ones that were installed. Remove it and install it again.").to_string()
                    }
                });
            }
            if name == MODULE {
                wasm = bytes;
            }
        }
        if let Some(b) = blocked
            .iter()
            .find(|b| saved.files.get(MODULE) == Some(&b.wasm))
        {
            return Err(format!("Blocked by the catalog: {}", b.reason));
        }
        let module = Checked::new(&wasm)?;
        let grant = Arc::new(RwLock::new(saved.grant));
        let session = Session::new(
            manifest,
            self.data_dir(id),
            saved.salt,
            grant.clone(),
            self.world.clone(),
            self.desk.clone(),
        );
        let (me, name) = (self.me.clone(), id.to_string());
        let off = move |why: String| {
            if let Some(me) = me.upgrade() {
                me.turned_off(&name, why);
            }
        };
        let running = Running::start(module, session, off).map_err(|e| e.to_string())?;
        let (tx, rx) = sync_channel(1);
        running.send(Msg::Start(tx));
        match rx.recv_timeout(START_WAIT) {
            Ok(Ok(())) => {
                self.inner()
                    .live
                    .insert(id.to_string(), Live { running, grant });
                Ok(())
            }
            Ok(Err(why)) => {
                running.end();
                Err(t!("It didn't start: {why}.", why = why))
            }
            Err(_) => Err(t!("It didn't start in time.").into()),
        }
    }

    /// From the plugin's own thread, which ends right after: it can't be waited for here.
    fn turned_off(&self, id: &str, why: String) {
        let mut inner = self.inner();
        inner.live.remove(id);
        if let Some(s) = inner.saved.plugins.get_mut(id) {
            (s.enabled, s.problem) = (false, Some(why));
        }
        let _ = self.save(&inner);
        drop(inner);
        self.desk.tell(id, Out::Changed);
    }

    fn stop(&self, id: &str) {
        let live = self.inner().live.remove(id);
        if let Some(l) = live {
            l.running.end();
        }
    }

    /// Turns it on or off. Slow.
    pub fn set_enabled(&self, id: &str, on: bool) -> Result<(), String> {
        let _work = self.working();
        self.stop(id);
        {
            let mut inner = self.inner();
            let s = (inner.saved.plugins.get_mut(id)).ok_or(t!("It is not installed."))?;
            (s.enabled, s.problem) = (on, None);
            self.save(&inner)?;
        }
        if on {
            return self.start(id);
        }
        self.desk.tell(id, Out::Changed);
        Ok(())
    }

    /// Turns one permission off, or on again; what runs sees it at its next call.
    pub fn switch(&self, id: &str, p: &Permission, on: bool) -> Result<(), String> {
        self.regrant(id, |g| g.switch(p, on))
    }

    /// The projects it may read; one that can't be granted is left out.
    pub fn set_projects(&self, id: &str, projects: BTreeSet<String>) -> Result<(), String> {
        let projects = self.grantable(projects);
        self.regrant(id, |g| g.projects = projects)
    }

    fn regrant(&self, id: &str, f: impl FnOnce(&mut Grant)) -> Result<(), String> {
        let mut inner = self.inner();
        let s = (inner.saved.plugins.get_mut(id)).ok_or(t!("It is not installed."))?;
        f(&mut s.grant);
        let now = s.grant.clone();
        if let Some(l) = inner.live.get(id) {
            *l.grant.write().unwrap_or_else(PoisonError::into_inner) = now;
        }
        self.save(&inner)
    }

    fn grantable(&self, mut chosen: BTreeSet<String>) -> BTreeSet<String> {
        let w = self.world();
        chosen.retain(|id| w.projects.iter().any(|p| &p.id == id));
        chosen
    }

    fn offer(
        &self,
        source: Source,
        manifest: Manifest,
        files: BTreeMap<String, Vec<u8>>,
    ) -> Result<Offer, String> {
        if let Some(why) = manifest.too_new_for(&self.app) {
            return Err(why);
        }
        let inner = self.inner();
        let there = inner.saved.plugins.get(&manifest.id);
        let same = there.filter(|s| s.source.same(&source));
        let grant = same.map(|s| s.grant.clone()).unwrap_or_default();
        Ok(Offer {
            new: grant.new_in(&manifest.asks),
            updates: same.map(|s| s.version.clone()),
            replaces: there.is_some() && same.is_none(),
            sends_away: can_send_away(&manifest.asks, grant.ever_read),
            projects: grant.projects,
            manifest: Arc::new(manifest),
            source,
            files,
        })
    }

    /// Reads a plugin from a folder with its manifest and built module. Slow.
    pub fn offer_folder(&self, folder: &Path) -> Result<Offer, String> {
        let path = dunce::canonicalize(folder).map_err(|_| t!("That folder is not there."))?;
        let manifest = read_capped(&path.join(FILE), manifest::MANIFEST_MAX)
            .map_err(|_| t!("There is no {file} in that folder.", file = FILE))?;
        let wasm = read_capped(&path.join(MODULE), engine::MODULE_MAX).map_err(|_| {
            t!(
                "There is no {file} of at most 4 MB in that folder. Build the plugin first.",
                file = MODULE
            )
        })?;
        let m = Manifest::parse(&manifest)?;
        Checked::new(&wasm)?;
        let files = [(FILE.to_string(), manifest), (MODULE.to_string(), wasm)];
        self.offer(Source::Folder { path }, m, files.into())
    }

    /// Downloads and checks a plugin of the catalog. Slow.
    pub fn offer_entry(&self, e: &Entry) -> Result<Offer, String> {
        let (m, manifest) = e.manifest(&self.fetch)?;
        let wasm = e.file(&self.fetch, MODULE)?;
        let hash = &e.files[MODULE];
        if let Some(b) = self.inner().saved.blocked.iter().find(|b| &b.wasm == hash) {
            return Err(format!("Blocked by the catalog: {}", b.reason));
        }
        Checked::new(&wasm)?;
        let source = Source::Catalog {
            repo: e.repo.clone(),
            commit: e.commit.clone(),
        };
        let files = [(FILE.to_string(), manifest), (MODULE.to_string(), wasm)];
        self.offer(source, m, files.into())
    }

    /// The user agreed: installs or updates it and starts it. When the new version doesn't
    /// start, everything is as before. Slow.
    pub fn accept(&self, o: Offer, projects: BTreeSet<String>) -> Result<(), String> {
        let _work = self.working();
        let id = o.manifest.id.clone();
        let projects = self.grantable(projects);
        let before = {
            let inner = self.inner();
            let s = inner.saved.plugins.get(&id).cloned();
            s.map(|s| (s, inner.manifests.get(&id).cloned()))
        };
        self.stop(&id);
        let kept = before.as_ref().filter(|(s, _)| s.source.same(&o.source));
        let mut grant = kept.map(|(s, _)| s.grant.clone()).unwrap_or_default();
        grant.agree(&o.manifest.asks, projects);
        let home = self.dir.join(&id);
        // Another source: its data waits aside until this one has started.
        let aside = self.dir.join(format!("{id}.old"));
        let _ = fs::remove_dir_all(&aside);
        if kept.is_none() && home.exists() {
            fs::rename(&home, &aside).map_err(|e| format!("It could not be installed: {e}"))?;
        }
        let saved = Saved {
            version: o.manifest.version.clone(),
            files: (o.files.iter())
                .map(|(n, b)| (n.clone(), sha256(b)))
                .collect(),
            source: o.source.clone(),
            enabled: true,
            problem: None,
            grant,
            salt: kept.map_or_else(salt, |(s, _)| s.salt.clone()),
        };
        let dir = Plugins::code_dir(&self.dir, &id, &saved);
        let written = match &o.source {
            Source::Folder { .. } => Ok(()),
            Source::Catalog { .. } => write_all(&dir, &o.files),
        };
        let started = written.and_then(|()| {
            let mut inner = self.inner();
            inner.saved.plugins.insert(id.clone(), saved.clone());
            inner.manifests.insert(id.clone(), o.manifest.clone());
            inner.changed.remove(&id);
            self.save(&inner)?;
            drop(inner);
            self.start(&id)
        });
        if let Err(why) = started {
            self.undo(&id, before, &saved, &dir, &aside);
            return Err(why);
        }
        let _ = fs::remove_dir_all(&aside);
        // The version before this one has done its work.
        for e in fs::read_dir(&home).into_iter().flatten().flatten() {
            let old = e.path() != dir && e.file_name() != "data";
            if old {
                let _ = fs::remove_dir_all(e.path());
            }
        }
        Ok(())
    }

    fn undo(
        &self,
        id: &str,
        before: Option<(Saved, Option<Arc<Manifest>>)>,
        new: &Saved,
        dir: &Path,
        aside: &Path,
    ) {
        let home = self.dir.join(id);
        let same_files = before
            .as_ref()
            .is_some_and(|(s, _)| Plugins::code_dir(&self.dir, id, s) == dir);
        if matches!(new.source, Source::Catalog { .. }) && !same_files {
            let _ = fs::remove_dir_all(dir);
        }
        if aside.exists() || before.is_none() {
            let _ = fs::remove_dir_all(&home);
            let _ = fs::rename(aside, &home);
        }
        let mut inner = self.inner();
        inner.saved.plugins.remove(id);
        inner.manifests.remove(id);
        let again = before.as_ref().is_some_and(|(s, _)| s.enabled);
        if let Some((s, m)) = before {
            inner.saved.plugins.insert(id.to_string(), s);
            if let Some(m) = m {
                inner.manifests.insert(id.to_string(), m);
            }
        }
        let _ = self.save(&inner);
        drop(inner);
        if again {
            let _ = self.start(id);
        }
        self.desk.tell(id, Out::Changed);
    }

    /// Takes it out with everything it kept. Slow.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let _work = self.working();
        self.stop(id);
        let mut inner = self.inner();
        if inner.saved.plugins.remove(id).is_none() {
            return Err(t!("It is not installed.").into());
        }
        inner.manifests.remove(id);
        inner.stamps.remove(id);
        inner.changed.remove(id);
        self.save(&inner)?;
        drop(inner);
        // `id` came from the saved list, whose ids were checked: a plain folder name.
        let gone = fs::remove_dir_all(self.dir.join(id));
        self.desk.tell(id, Out::Changed);
        match gone {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(format!("Its files could not all be deleted: {e}"))
            }
            _ => Ok(()),
        }
    }

    /// Looks at the folders of local plugins. A rebuilt one runs at once only when it has no
    /// permission; otherwise it waits for **Reload**, so an agent that works in that folder
    /// can't use what the user allowed this plugin. Slow when something changed.
    pub fn look_at_folders(&self) {
        let folders: Vec<(String, PathBuf, Saved)> = (self.inner().saved.plugins.iter())
            .filter_map(|(id, s)| match &s.source {
                Source::Folder { path } => Some((id.clone(), path.clone(), s.clone())),
                Source::Catalog { .. } => None,
            })
            .collect();
        for (id, path, saved) in folders {
            let stamp: Vec<_> = [FILE, MODULE]
                .iter()
                .map(|f| {
                    let m = fs::metadata(path.join(f)).ok()?;
                    Some((m.len(), m.modified().ok()?))
                })
                .collect();
            if self.inner().stamps.insert(id.clone(), stamp.clone()) == Some(stamp) {
                continue;
            }
            // Half-written while it is being built: looked at again at the next change.
            let Ok(o) = self.offer_folder(&path) else {
                continue;
            };
            let same = o
                .files
                .iter()
                .all(|(n, b)| saved.files.get(n) == Some(&sha256(b)));
            if o.manifest.id != id || same {
                self.inner().changed.remove(&id);
                continue;
            }
            if saved.enabled && saved.grant.agreed.is_empty() && o.manifest.asks.is_empty() {
                let _ = self.accept(o, BTreeSet::new());
            } else {
                self.inner().changed.insert(id.clone());
                self.desk.tell(&id, Out::Changed);
            }
        }
    }

    /// Reads the catalog, turns off what it blocks and returns it. Slow.
    pub fn catalog(&self) -> Result<Catalog, String> {
        let c = Catalog::read(&self.fetch)?;
        let hit: Vec<(String, String)> = {
            let mut inner = self.inner();
            inner.saved.blocked = c.blocked.clone();
            let _ = self.save(&inner);
            (inner.saved.plugins.iter())
                .filter_map(|(id, s)| {
                    let wasm = s.files.get(MODULE)?;
                    let b = c.blocked.iter().find(|b| &b.wasm == wasm)?;
                    Some((id.clone(), format!("Blocked by the catalog: {}", b.reason)))
                })
                .collect()
        };
        for (id, why) in hit {
            let _work = self.working();
            self.stop(&id);
            self.turned_off(&id, why);
        }
        Ok(c)
    }

    /// The catalog's entries with their manifests, for its page. Slow.
    pub fn listed(&self, c: &Catalog) -> Vec<Listed> {
        c.listed(&self.fetch)
    }

    /// An entry's screenshot, checked like its code. Slow.
    pub fn screenshot(&self, e: &Entry) -> Option<Vec<u8>> {
        e.file(&self.fetch, SHOT).ok()
    }

    /// Whether the catalog may be read in the background: only for someone who uses it.
    pub fn uses_catalog(&self) -> bool {
        let inner = self.inner();
        let mut all = inner.saved.plugins.values();
        all.any(|s| matches!(s.source, Source::Catalog { .. }))
    }

    /// Entries newer than what is installed from the catalog.
    pub fn updates(&self, c: &Catalog) -> Vec<Entry> {
        let inner = self.inner();
        (c.entries.iter())
            .filter(|e| {
                let there = inner.saved.plugins.get(&e.id);
                there.is_some_and(|s| {
                    matches!(s.source, Source::Catalog { .. })
                        && text::version(&e.version) > text::version(&s.version)
                })
            })
            .cloned()
            .collect()
    }

    fn send(&self, id: &str, m: Msg) -> bool {
        self.inner().live.get(id).is_some_and(|l| l.running.send(m))
    }

    /// Runs one of its commands. False when it isn't running.
    pub fn command(&self, id: &str, command: &str) -> bool {
        let known = {
            let inner = self.inner();
            let m = inner.manifests.get(id);
            m.is_some_and(|m| m.commands.iter().any(|c| c.id == command))
        };
        known
            && self.send(
                id,
                Msg::Command {
                    id: command.into(),
                    at: Instant::now(),
                },
            )
    }

    /// Something in its panel was used.
    pub fn action(&self, id: &str, part: &str, value: Value) -> bool {
        self.send(
            id,
            Msg::Action {
                id: part.into(),
                value,
                at: Instant::now(),
            },
        )
    }

    pub fn panel_opened(&self, id: &str) -> bool {
        self.send(id, Msg::PanelOpened)
    }

    /// Tells every plugin that asked to hear about it.
    pub fn event(&self, h: &Happened) {
        let inner = self.inner();
        for (id, l) in &inner.live {
            let hears = (inner.manifests.get(id)).is_some_and(|m| m.events.contains(&h.event));
            if hears {
                l.running.send(Msg::Event(h.clone()));
            }
        }
    }

    pub fn settings(&self, id: &str) -> Map<String, Value> {
        let m = self.inner().manifests.get(id).cloned();
        m.map(|m| data::settings(&self.data_dir(id), &m))
            .unwrap_or_default()
    }

    /// Keeps one of its settings (null: the default) and tells it.
    pub fn set_setting(&self, id: &str, field: &str, value: &Value) -> Result<(), String> {
        let m = self.inner().manifests.get(id).cloned();
        let m = m.ok_or(t!("It is not installed."))?;
        data::set_setting(&self.data_dir(id), &m, field, value)?;
        self.send(id, Msg::Settings);
        Ok(())
    }

    pub fn log(&self, id: &str) -> String {
        data::read_log(&self.data_dir(id))
    }

    /// The themes of the plugins that are on: each with its plugin's name. Their ids hold two
    /// underscores, which no saved theme's id has (`theme_slug`), and fit the config's 64.
    pub fn themes(&self) -> Vec<(String, AppTheme)> {
        let inner = self.inner();
        let on = |id: &String| inner.saved.plugins.get(id).is_some_and(|s| s.enabled);
        (inner.manifests.iter())
            .filter(|(id, _)| on(id))
            .flat_map(|(id, m)| {
                m.themes.iter().map(move |t| {
                    let mut name = format!("{id}__{}", wraithgrid_themes::theme_slug(&t.name));
                    name.truncate(64);
                    let theme = AppTheme {
                        id: name,
                        built_in: false,
                        theme: t.clone(),
                    };
                    (m.name.clone(), theme)
                })
            })
            .collect()
    }
}

fn read_capped(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let gone = |_| t!("Its files are gone.").to_string();
    if !fs::metadata(path).map_err(gone)?.is_file() {
        return Err(t!("Its files are gone.").into());
    }
    let mut out = Vec::new();
    fs::File::open(path)
        .map_err(gone)?
        .take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(gone)?;
    if out.len() > max {
        return Err(t!("A file is larger than it may be.").into());
    }
    Ok(out)
}

fn write_all(dir: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<(), String> {
    fs::create_dir_all(dir)
        .and_then(|()| {
            // The names are ours (`FILE`, `MODULE`), never the catalog's.
            (files.iter()).try_for_each(|(n, b)| fs::write(dir.join(n), b))
        })
        .map_err(|e| format!("It could not be installed: {e}"))
}
