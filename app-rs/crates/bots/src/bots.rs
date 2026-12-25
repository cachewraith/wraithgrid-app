//! The connected bots: made from their files and tokens at a start, connected and disconnected
//! in Settings. Each has four threads of its own: one listens, one sends, one fetches files,
//! one is the `Brain`. The network's troubles stay out of that one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use wraithgrid_i18n::t;

use wraithgrid_secrets::{Place as TokenPlace, Secret, Store};

use crate::book::{Arrived, Attempt, Book, Heard, Out, Setup, What};
use crate::brain::Brain;
use crate::net::{Fail, NoAnswer};
use crate::{backoff, files, now_ms, Desk, Messenger, Platform, Stop, Who, FILE_MAX};

/// Chats are looked at this often while a conversation has one.
const LOOK_EVERY: Duration = Duration::from_secs(1);
const IDLE: Duration = Duration::from_secs(30);
/// The keyring may be locked at a login: asked again after this.
const KEYRING_AGAIN: Duration = Duration::from_secs(30);
/// Tries again what only the user can put right.
const USERS_TURN: Duration = Duration::from_secs(60);
/// A file too slow this often is given up.
const SLOW_TRIES: u32 = 3;

/// What the user pasted to connect.
#[derive(Clone, Debug)]
pub struct Tokens {
    pub bot: Secret,
    /// Slack's app-level token.
    pub app: Option<Secret>,
}

/// A bot as Settings → Bots shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub who: Who,
    pub setup: Setup,
    pub attempts: Vec<Attempt>,
    pub up: bool,
    pub problem: Option<String>,
    /// Where the token is, in words.
    pub token: &'static str,
}

#[derive(Default)]
struct State {
    up: bool,
    listening: Option<String>,
    sending: Option<String>,
}

struct Running {
    book: Arc<Book>,
    stop: Arc<Stop>,
    state: Arc<Mutex<State>>,
    wire: Arc<dyn Messenger>,
}

type Make = dyn Fn(Platform, &Tokens) -> Arc<dyn Messenger> + Send + Sync;
type OpenStore = dyn Fn() -> Store + Send + Sync;

pub struct Bots {
    dir: PathBuf,
    store: Box<OpenStore>,
    make: Box<Make>,
    desk: OnceLock<Arc<dyn Desk>>,
    running: Mutex<BTreeMap<Platform, Running>>,
    /// Connected, but it can't start: why.
    broken: Mutex<BTreeMap<Platform, String>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The secrets' names: the bot's token and, for Slack, the app's own.
fn secret_names(p: Platform) -> (String, Option<String>) {
    let app = (p == Platform::Slack).then(|| format!("{}-app", p.id()));
    (format!("{}-bot", p.id()), app)
}

impl Bots {
    /// The bots of this process's user-data folder, with the real services.
    pub fn open() -> Bots {
        Bots::with(
            &wraithgrid_core::paths::current_user_data_dir(),
            Box::new(Store::open),
            Box::new(real),
        )
    }

    pub fn with(user_data: &Path, store: Box<OpenStore>, make: Box<Make>) -> Bots {
        Bots {
            dir: user_data.join("bots"),
            store,
            make,
            desk: OnceLock::new(),
            running: Mutex::default(),
            broken: Mutex::default(),
        }
    }

    fn file(&self, p: Platform) -> PathBuf {
        self.dir.join(format!("{}.json", p.id()))
    }

    fn files(&self, p: Platform) -> PathBuf {
        self.dir.join("files").join(p.id())
    }

    /// Whether any is connected (the app stays in the tray for it).
    pub fn any(&self) -> bool {
        !lock(&self.running).is_empty() || !lock(&self.broken).is_empty()
    }

    /// Starts what is connected. Blocks on the keyring; while that refuses, it is asked again.
    pub fn start(&self, desk: Arc<dyn Desk>) {
        let _ = self.desk.set(desk);
        let mut left: Vec<Platform> = Platform::ALL.into();
        loop {
            left.retain(|p| !self.start_one(*p));
            if left.is_empty() {
                return;
            }
            std::thread::sleep(KEYRING_AGAIN);
        }
    }

    /// False: worth trying again.
    fn start_one(&self, p: Platform) -> bool {
        if lock(&self.running).contains_key(&p) || !self.file(p).exists() {
            return true;
        }
        let (why, over) = match Book::open(&self.file(p)) {
            Ok(None) => return true,
            Err(e) => (e, true),
            Ok(Some(book)) => match self.tokens(p) {
                Ok(Some(t)) => {
                    lock(&self.broken).remove(&p);
                    self.run(p, book, (self.make)(p, &t));
                    return true;
                }
                Ok(None) => (
                    t!("The token is gone from this computer. Disconnect, then connect again.")
                        .into(),
                    true,
                ),
                Err(e) => (e, false),
            },
        };
        lock(&self.broken).insert(p, why);
        over
    }

    fn tokens(&self, p: Platform) -> Result<Option<Tokens>, String> {
        let store = (self.store)();
        let (bot, app) = secret_names(p);
        let Some(bot) = store.get(&bot)? else {
            return Ok(None);
        };
        let app = match app {
            None => None,
            Some(name) => match store.get(&name)? {
                None => return Ok(None),
                app => app,
            },
        };
        Ok(Some(Tokens { bot, app }))
    }

    fn forget(&self, p: Platform) -> Result<(), String> {
        let store = (self.store)();
        let (bot, app) = secret_names(p);
        let app = app.map_or(Ok(()), |name| store.delete(&name));
        store.delete(&bot).and(app)
    }

    /// Both or none; the place of the bot's.
    fn keep(&self, p: Platform, tokens: &Tokens) -> Result<TokenPlace, String> {
        let store = (self.store)();
        let (bot, app) = secret_names(p);
        if let (Some(name), Some(t)) = (app, &tokens.app) {
            store.set(&name, t)?;
        }
        store.set(&bot, &tokens.bot)
    }

    /// Tries the token, keeps it, and starts the bot. Nobody may use it until the user says who.
    pub fn connect(&self, p: Platform, tokens: Tokens, setup: Setup) -> Result<(), String> {
        let wire = (self.make)(p, &tokens);
        let who = wire.check().map_err(|e| e.say(p.label()))?;
        self.disconnect(p)?;
        let place = self.keep(p, &tokens).inspect_err(|_| {
            let _ = self.forget(p);
        })?;
        let book = Book::create(&self.file(p), who, setup, now_ms()).and_then(|b| {
            b.change(|s| s.token_in_file = place == TokenPlace::File)?;
            Ok(b)
        });
        match book {
            Ok(book) => {
                self.run(p, book, wire);
                Ok(())
            }
            Err(e) => {
                let _ = self.forget(p);
                Err(e)
            }
        }
    }

    /// Asks the service who the bot is.
    pub fn test(&self, p: Platform) -> Result<String, String> {
        let wire = lock(&self.running).get(&p).map(|r| r.wire.clone());
        let wire = wire.ok_or(t!("It isn\u{2019}t connected."))?;
        let who = wire.check().map_err(|e| e.say(p.label()))?;
        Ok(who.name)
    }

    /// Stops it and forgets the token, the list, what is on its way and the files it got.
    pub fn disconnect(&self, p: Platform) -> Result<(), String> {
        let was = lock(&self.running).remove(&p);
        if let Some(r) = was {
            r.stop.stop();
            r.book.erase()?;
        }
        lock(&self.broken).remove(&p);
        for gone in [
            std::fs::remove_file(self.file(p)),
            std::fs::remove_dir_all(self.files(p)),
        ] {
            match gone {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(t!("Could not delete the bot\u{2019}s files ({e}).", e = e));
                }
                _ => {}
            }
        }
        self.forget(p)
    }

    /// Changes who may use it and what it starts.
    pub fn set_up(&self, p: Platform, f: impl FnOnce(&mut Setup)) -> Result<(), String> {
        let r = lock(&self.running)
            .get(&p)
            .map(|r| (r.book.clone(), r.stop.clone()));
        let (book, stop) = r.ok_or(t!("It isn\u{2019}t connected."))?;
        book.set_up(f)?;
        stop.ring();
        Ok(())
    }

    /// Takes an attempt off the list, without letting anyone in.
    pub fn dismiss(&self, p: Platform, id: &str) -> Result<(), String> {
        let book = lock(&self.running).get(&p).map(|r| r.book.clone());
        book.ok_or(t!("It isn\u{2019}t connected."))?
            .change(|s| s.attempts.retain(|a| a.id != id))
    }

    /// None: not connected.
    pub fn view(&self, p: Platform) -> Option<View> {
        if let Some(r) = lock(&self.running).get(&p) {
            let st = lock(&r.state);
            return Some(r.book.read(|s| View {
                who: s.me.clone(),
                setup: s.setup.clone(),
                attempts: s.attempts.clone(),
                up: st.up,
                problem: st.listening.clone().or(st.sending.clone()),
                token: if s.token_in_file {
                    TokenPlace::File.words()
                } else {
                    TokenPlace::Keyring.words()
                },
            }));
        }
        lock(&self.broken).get(&p).map(|e| View {
            problem: Some(e.clone()),
            ..View::default()
        })
    }

    fn run(&self, p: Platform, book: Book, wire: Arc<dyn Messenger>) {
        let Some(desk) = self.desk.get().cloned() else {
            return;
        };
        let r = Running {
            book: Arc::new(book),
            stop: Arc::default(),
            state: Arc::default(),
            wire,
        };
        let typing: Arc<Mutex<BTreeSet<String>>> = Arc::default();
        let thread = |what: &str, f: Box<dyn FnOnce() + Send>| {
            let _ = std::thread::Builder::new()
                .name(format!("wg-{}-{what}", p.id()))
                .spawn(f);
        };
        let (book, stop, state, wire) = (
            r.book.clone(),
            r.stop.clone(),
            r.state.clone(),
            r.wire.clone(),
        );
        let ears = Ears {
            book: book.clone(),
            stop: stop.clone(),
            state: state.clone(),
            desk: desk.clone(),
            platform: p,
        };
        thread("in", Box::new(move || listen(&*wire, &ears)));
        let (book, stop, state, wire) = (
            r.book.clone(),
            r.stop.clone(),
            r.state.clone(),
            r.wire.clone(),
        );
        let typed = typing.clone();
        thread(
            "out",
            Box::new(move || {
                let mut sender = Sender {
                    book: &book,
                    state: &state,
                    wire: &*wire,
                    sent: None,
                    slow: 0,
                };
                work(&stop, || {
                    if sender.send()? {
                        return Ok(true);
                    }
                    for place in std::mem::take(&mut *lock(&typed)) {
                        wire.typing(&place);
                    }
                    Ok(false)
                });
            }),
        );
        // On its own, so a large file holds no answer back.
        let (book, stop, state, wire) = (
            r.book.clone(),
            r.stop.clone(),
            r.state.clone(),
            r.wire.clone(),
        );
        let dir = self.files(p);
        thread(
            "files",
            Box::new(move || {
                let mut slow = 0;
                work(&stop, || {
                    let got = fetch(&book, &*wire, &state, &dir, &mut slow)?;
                    if got {
                        stop.ring();
                    }
                    Ok(got)
                });
            }),
        );
        let (book, stop) = (r.book.clone(), r.stop.clone());
        thread(
            "brain",
            Box::new(move || {
                let type_in = |place: &str| {
                    lock(&typing).insert(place.into());
                    stop.ring();
                };
                think(Brain::new(p, &book, &*desk, &type_in), &stop);
            }),
        );
        if let Some(old) = lock(&self.running).insert(p, r) {
            old.stop.stop();
        }
    }
}

impl Drop for Bots {
    fn drop(&mut self) {
        for r in lock(&self.running).values() {
            r.stop.stop();
            r.book.close();
        }
    }
}

/// The real services; a debug build can be pointed at a fake one on this computer.
fn real(p: Platform, t: &Tokens) -> Arc<dyn Messenger> {
    let base = |var: &str, real: &str| {
        std::env::var(var)
            .ok()
            .filter(|u| cfg!(debug_assertions) && crate::net::local(u))
            .unwrap_or_else(|| real.to_string())
    };
    let http: crate::Http = Arc::new(crate::ureq_http);
    match p {
        Platform::Telegram => Arc::new(crate::Telegram::new(
            t.bot.clone(),
            &base("WRAITHGRID_TELEGRAM_API", crate::telegram::API),
            http,
        )),
        Platform::Slack => Arc::new(crate::Slack::new(
            t.bot.clone(),
            t.app.clone().unwrap_or_else(|| t.bot.clone()),
            &base("WRAITHGRID_SLACK_API", crate::slack::API),
            http,
        )),
    }
}

/// Writes down what comes in.
struct Ears {
    book: Arc<Book>,
    stop: Arc<Stop>,
    state: Arc<Mutex<State>>,
    desk: Arc<dyn Desk>,
    platform: Platform,
}

impl Heard for Ears {
    fn arrived(&self, batch: Vec<Arrived>, next: Option<i64>) -> Result<(), String> {
        let strangers: Vec<Attempt> = self.book.change(|s| {
            if let Some(n) = next {
                s.next = n;
                s.last_at = now_ms();
                s.confirmed = false;
            }
            batch.into_iter().filter_map(|a| s.take(a)).collect()
        })?;
        self.stop.ring();
        for a in &strangers {
            self.desk.stranger(self.platform, a);
        }
        Ok(())
    }

    fn up(&self) {
        let mut s = lock(&self.state);
        s.up = true;
        s.listening = None;
    }
}

fn listen(wire: &dyn Messenger, ears: &Ears) {
    let mut tries = 0;
    while !ears.stop.stopped() {
        let end = wire.listen(&ears.book, &ears.stop, ears);
        let was_up = std::mem::take(&mut lock(&ears.state).up);
        if was_up {
            tries = 0;
        }
        let wait = match end {
            Ok(()) => Duration::from_secs(1),
            Err(f) => {
                let wait = match &f {
                    Fail::Token | Fail::Scope(_) => USERS_TURN,
                    Fail::Taken => backoff(tries + 3),
                    Fail::Busy(s) => Duration::from_secs(*s),
                    _ => backoff(tries),
                };
                // Connected again right away: the old connection may still be read once.
                if f != Fail::Taken || tries > 0 {
                    lock(&ears.state).listening = Some(f.say(ears.platform.label()));
                }
                tries += 1;
                wait
            }
        };
        ears.stop.sleep(wait);
    }
}

fn think(mut brain: Brain, stop: &Stop) {
    brain.recover();
    let mut out = 0;
    while !stop.stopped() {
        let seen = stop.rings();
        brain.step(now_ms());
        let (now, busy) = brain.book.read(|s| {
            let busy = !s.inbox.is_empty() || s.talks.values().any(|t| t.chat.is_some());
            (s.out_id, busy)
        });
        if now != out {
            out = now;
            stop.ring();
        }
        stop.rest(if busy { LOOK_EVERY } else { IDLE }, seen);
    }
}

/// Does `step` until it says there is nothing (false), then waits for a ring; after a failure
/// it waits as that asks.
fn work(stop: &Stop, mut step: impl FnMut() -> Result<bool, Fail>) {
    let mut tries = 0;
    while !stop.stopped() {
        let seen = stop.rings();
        let wait = match step() {
            Ok(true) => {
                tries = 0;
                continue;
            }
            Ok(false) => {
                stop.rest(IDLE, seen);
                continue;
            }
            Err(Fail::Busy(s)) => Duration::from_secs(s.clamp(1, 3600)),
            Err(Fail::Token | Fail::Scope(_)) => USERS_TURN,
            Err(_) => backoff(tries),
        };
        tries += 1;
        stop.sleep(wait);
    }
}

/// Whether a file that failed with `e` is tried again: a connection too slow for it is, but not
/// for ever.
fn again(e: &Fail, slow: &mut u32) -> bool {
    if *e == Fail::Network(NoAnswer::Slow) {
        *slow += 1;
        return *slow < SLOW_TRIES;
    }
    e.passes()
}

/// Fetches the next file someone sent; false when there is none.
fn fetch(
    book: &Book,
    wire: &dyn Messenger,
    state: &Mutex<State>,
    dir: &Path,
    slow: &mut u32,
) -> Result<bool, Fail> {
    let next = book.read(|s| {
        (s.inbox.iter()).find_map(|l| {
            let f = (l.files.iter()).find(|f| f.path.is_none() && f.problem.is_none())?;
            Some((l.key.clone(), f.clone()))
        })
    });
    let Some((key, f)) = next else {
        return Ok(false);
    };
    let service = wire.platform().label();
    let large = || Err("it is over 20 MB".to_string());
    let got = if f.size.is_some_and(|s| s > FILE_MAX) {
        large()
    } else {
        match wire.fetch(&f.id) {
            Ok(b) => {
                files::keep(dir, &f.name, &b).map_err(|e| format!("it could not be saved ({e})"))
            }
            Err(e) if crate::telegram::too_large(&e) => large(),
            Err(e) if again(&e, slow) => {
                lock(state).sending = Some(e.say(service));
                return Err(e);
            }
            Err(e) => Err(e.say(service)),
        }
    };
    *slow = 0;
    lock(state).sending = None;
    let saved = book.change(|s| {
        let file = (s.inbox.iter_mut())
            .filter(|l| l.key == key)
            .flat_map(|l| l.files.iter_mut())
            .find(|x| x.id == f.id && x.path.is_none() && x.problem.is_none());
        if let Some(x) = file {
            match got {
                Ok(p) => x.path = Some(p),
                Err(e) => x.problem = Some(e),
            }
        }
    });
    saved.map(|_| true).map_err(Fail::Said)
}

struct Sender<'a> {
    book: &'a Book,
    state: &'a Mutex<State>,
    wire: &'a dyn Messenger,
    /// Sent, but the disk didn't take that it was: not sent again.
    sent: Option<u64>,
    /// How often the file at the front was too slow.
    slow: u32,
}

impl Sender<'_> {
    fn note(&self, e: Option<String>) {
        lock(self.state).sending = e;
    }

    /// Sends the next message; false when there is none.
    fn send(&mut self) -> Result<bool, Fail> {
        let next =
            (self.book).read(|s| s.outbox.front().map(|o| (o.clone(), s.may_reach(&o.place))));
        let Some((o, may)) = next else {
            return Ok(false);
        };
        let mut left_out = None;
        if may && self.sent != Some(o.id) {
            match self.one(&o) {
                Ok(()) => self.note(None),
                Err(e) => {
                    let why = e.say(self.wire.platform().label());
                    self.note(Some(why.clone()));
                    let more = match &o.what {
                        What::File { .. } => again(&e, &mut self.slow),
                        _ => e.passes(),
                    };
                    if more {
                        return Err(e);
                    }
                    if let What::File { path } = &o.what {
                        let name = files::safe_name(&path.to_string_lossy());
                        left_out = Some(format!("The file {name} was not sent. {why}"));
                    }
                }
            }
            self.sent = Some(o.id);
            self.slow = 0;
        }
        self.book
            .change(|s| {
                s.outbox.retain(|x| x.id != o.id);
                if let Some(text) = left_out {
                    let buttons = vec![];
                    s.put(&o.place, What::Text { text, buttons });
                }
            })
            .map(|()| true)
            .map_err(Fail::Said)
    }

    fn one(&self, o: &Out) -> Result<(), Fail> {
        match &o.what {
            What::Text { text, buttons } => self.wire.send_text(&o.place, text, buttons),
            What::File { path } => {
                let gone = || Fail::Undeliverable("the file is gone or too large".into());
                let size = std::fs::metadata(path).map_err(|_| gone())?.len();
                if size > FILE_MAX {
                    return Err(gone());
                }
                let bytes = std::fs::read(path).map_err(|_| gone())?;
                let name = path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                self.wire.send_file(&o.place, &name, &bytes)
            }
            // Only the look of a message that was already heard.
            What::Pressed { press, text } => {
                let _ = self.wire.pressed(&o.place, press, text);
                Ok(())
            }
        }
    }
}
