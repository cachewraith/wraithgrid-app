//! A window made of a real `Config` and chats in memory, and a small HTTP server, for the bots'
//! tests. No real service is ever asked.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use wraithgrid_bots::*;
use wraithgrid_chat::{ApprovalDecision, ChatItem, ToolApproval, ToolItem, ToolKind, ToolPreview};
use wraithgrid_core::chats;
use wraithgrid_core::config::{parse_config, Config, Pane};

/// Waits for something the bot's threads do.
pub fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(t) = f() {
            return t;
        }
        assert!(Instant::now() < end, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[derive(Default)]
pub struct Chat {
    pub items: Vec<ChatItem>,
    pub busy: bool,
    pub seq: usize,
}

impl Chat {
    pub fn id(&mut self, p: &str) -> String {
        self.seq += 1;
        format!("{p}-{}", self.seq)
    }
    pub fn user(&mut self, text: &str) -> String {
        let id = self.id("u");
        self.items.push(ChatItem::User {
            id: id.clone(),
            text: text.into(),
            images: 0,
            thumbs: None,
            at: None,
        });
        self.busy = true;
        id
    }
    pub fn end(&mut self, answer: &str) {
        let id = self.id("a");
        self.items.push(ChatItem::Assistant {
            id,
            text: answer.into(),
            at: None,
        });
        let id = self.id("t");
        self.items.push(ChatItem::Turn {
            id,
            cost_usd: None,
            duration_ms: None,
            error: None,
        });
        self.busy = false;
    }
    pub fn ask(&mut self, command: &str) {
        let id = self.id("tool");
        self.items.push(ChatItem::Tool(ToolItem {
            id: id.clone(),
            name: "Bash".into(),
            tool_kind: ToolKind::Shell,
            subtitle: "Runs it".into(),
            preview: Some(ToolPreview::Code {
                text: command.into(),
            }),
            output: None,
            is_error: false,
            approval: Some(ToolApproval {
                req_id: format!("req-{id}"),
                can_always: false,
                decided: None,
                questions: None,
                answers: None,
            }),
            result: None,
            at: Some(9),
            end_at: None,
        }));
        self.busy = true;
    }
}

pub struct World {
    pub config: Config,
    pub chats: BTreeMap<String, Chat>,
    /// Every message an agent got: account, text, files.
    pub got: Vec<(String, String, Vec<PathBuf>)>,
    /// Turns end by themselves, answering "Answer to: …".
    pub answers: bool,
    /// No window now.
    pub away: bool,
    /// The chats are still being read from the host.
    pub behind: bool,
    /// A running turn takes no more messages.
    pub one_at_a_time: bool,
    pub stopped: usize,
    pub strangers: Vec<Attempt>,
    pub setup: Vec<Setup>,
    next: usize,
}

pub struct Window {
    pub w: Mutex<World>,
    /// Called as a message is handed over, before the window answers.
    pub on_send: Mutex<Option<Box<dyn Fn() + Send>>>,
}

pub fn window(folder: &str) -> Arc<Window> {
    let account = |id: &str, name: &str, cli: &str| {
        json!({ "id": id, "name": name, "cli": cli, "configDir": format!("~/{id}"),
                "color": "#7c5cff", "signedIn": true })
    };
    let config = parse_config(
        &json!({
            "version": 1,
            "accounts": [account("a1", "Work", "claude"), account("a2", "Home", "claude"), account("a3", "Cody", "codex")],
            "workspaces": [
                { "id": "w1", "name": "App", "folder": folder, "panes": [], "layout": null },
                { "id": "w2", "name": "Docs", "folder": folder, "panes": [], "layout": null }
            ],
            "activeWorkspace": "w1"
        }),
        true,
    )
    .unwrap();
    Arc::new(Window {
        w: Mutex::new(World {
            config,
            chats: BTreeMap::new(),
            got: vec![],
            answers: true,
            away: false,
            behind: false,
            one_at_a_time: false,
            stopped: 0,
            strangers: vec![],
            setup: vec![],
            next: 0,
        }),
        on_send: Mutex::default(),
    })
}

impl World {
    pub fn pane(&self, chat: &str) -> Option<Pane> {
        chats::find(&self.config, chat).map(|(_, p)| p.clone())
    }
    /// The one chat there is.
    pub fn only(&mut self) -> &mut Chat {
        self.chats.values_mut().last().unwrap()
    }
    fn add(&mut self, ws: &str, account: &str) -> String {
        self.next += 1;
        let id = format!("p{}", self.next);
        let pane = json!({ "id": id, "accountId": account, "cwd": "~", "view": "chat" });
        let mut raw: serde_json::Value = serde_json::from_str(&self.config.to_json()).unwrap();
        for w in raw["workspaces"].as_array_mut().unwrap() {
            if w["id"] == ws {
                w["panes"].as_array_mut().unwrap().push(pane.clone());
            }
        }
        self.config = parse_config(&raw, true).unwrap();
        self.chats.insert(id.clone(), Chat::default());
        id
    }
}

impl Desk for Window {
    fn projects(&self) -> Result<Vec<(String, String)>, Refused> {
        let w = self.w.lock().unwrap();
        Ok(w.config
            .workspaces
            .iter()
            .map(|w| (w.id.clone(), w.name.clone()))
            .collect())
    }

    fn accounts(
        &self,
        chat: Option<&str>,
    ) -> Result<(Vec<(String, String)>, Option<String>), Refused> {
        let w = self.w.lock().unwrap();
        let runs = chat.and_then(|c| w.pane(c)).and_then(|p| p.account_id);
        let all = w.config.accounts.iter();
        Ok((all.map(|a| (a.id.clone(), a.name.clone())).collect(), runs))
    }

    fn open(&self, project: &str, account: Option<&str>, setup: &Setup) -> Result<String, Refused> {
        let mut w = self.w.lock().unwrap();
        if w.away {
            return Err(Refused::NotNow);
        }
        if !w.config.workspaces.iter().any(|x| x.id == project) {
            return Err(Refused::No("Choose a project in Settings first.".into()));
        }
        w.setup.push(setup.clone());
        Ok(w.add(project, account.unwrap_or("a1")))
    }

    fn send(&self, chat: &str, text: &str, files: &[PathBuf]) -> Result<String, Refused> {
        if let Some(f) = &*self.on_send.lock().unwrap() {
            f();
        }
        let mut w = self.w.lock().unwrap();
        if w.away {
            return Err(Refused::NotNow);
        }
        let pane = w.pane(chat).ok_or(Refused::No("It is gone.".into()))?;
        if w.one_at_a_time && w.chats[&pane.id].busy {
            return Err(Refused::Busy);
        }
        w.got.push((
            pane.account_id.clone().unwrap_or_default(),
            text.into(),
            files.to_vec(),
        ));
        let answers = w.answers;
        let c = w.chats.get_mut(&pane.id).unwrap();
        let id = c.user(text);
        if answers {
            c.end(&format!("Answer to: {text}"));
        }
        Ok(id)
    }

    fn look(&self, chat: &str, want: Want) -> Result<Option<Look>, Refused> {
        let w = self.w.lock().unwrap();
        let Some((ws, pane)) = chats::find(&w.config, chat) else {
            return Ok(None);
        };
        let c = &w.chats[&pane.id];
        let mut look = Look {
            pane: pane.id.clone(),
            title: pane.title.clone(),
            project: ws.name.clone(),
            account: pane.account_id.clone().unwrap_or_default(),
            cli: "claude".into(),
            folder: PathBuf::from(ws.project_folder().unwrap_or_default()),
            busy: c.busy,
            ..Look::default()
        };
        if w.behind {
            look.busy = true;
            look.behind = true;
            return Ok(Some(look));
        }
        look.take(&c.items, want);
        Ok(Some(look))
    }

    fn stop(&self, chat: &str) -> Result<(), Refused> {
        let mut w = self.w.lock().unwrap();
        w.stopped += 1;
        let id = w.pane(chat).unwrap().id;
        w.chats.get_mut(&id).unwrap().busy = false;
        Ok(())
    }

    /// As `Shell::continue_as`: the same pane for the same CLI, else a new one that carries the
    /// chat's id on (`continue_in_cli`).
    fn switch(&self, chat: &str, account: &str, _: &Setup) -> Result<(), Refused> {
        let mut w = self.w.lock().unwrap();
        let old = w.pane(chat).unwrap();
        if w.chats[&old.id].busy {
            return Err(Refused::Busy);
        }
        let cli = |id: &str| w.config.account(id).unwrap().cli;
        if cli(account) == cli(old.account_id.as_deref().unwrap()) {
            for p in w.config.workspaces.iter_mut().flat_map(|x| &mut x.panes) {
                if p.id == old.id {
                    p.account_id = Some(account.into());
                }
            }
            return Ok(());
        }
        w.next += 1;
        let mut next = old.clone();
        next.id = format!("p{}", w.next);
        next.account_id = Some(account.into());
        let mut left = old.clone();
        chats::carry_id(&mut left, &mut next);
        let id = next.id.clone();
        for p in w.config.workspaces.iter_mut().flat_map(|x| &mut x.panes) {
            if p.id == old.id {
                *p = next.clone();
            }
        }
        chats::claim_id(&mut w.config, &id);
        let mut c = Chat::default();
        let h = c.id("h");
        c.items.push(ChatItem::Handoff {
            id: h,
            text: "what was said".into(),
            messages: 2,
            from_cli: "claude".into(),
            to_cli: "codex".into(),
            divider: String::new(),
        });
        c.end("I have read the conversation.");
        w.chats.insert(id, c);
        Ok(())
    }

    fn approve(
        &self,
        chat: &str,
        req: &str,
        at: i64,
        allow: bool,
        may: Approvals,
    ) -> Result<(), Refused> {
        assert_eq!((may, at), (Approvals::All, 9));
        let mut w = self.w.lock().unwrap();
        if w.behind {
            return Err(Refused::NotNow);
        }
        let id = w.pane(chat).unwrap().id;
        let c = w.chats.get_mut(&id).unwrap();
        for i in &mut c.items {
            if let ChatItem::Tool(t) = i {
                let a = t.approval.as_mut().unwrap();
                if a.req_id == req && a.decided.is_none() {
                    a.decided = Some(if allow {
                        ApprovalDecision::Allow
                    } else {
                        ApprovalDecision::Deny
                    });
                    c.end(if allow { "Ran it." } else { "Left it." });
                    return Ok(());
                }
            }
        }
        Err(Refused::No("That request isn't waiting any more.".into()))
    }

    fn answer(&self, _: &str, _: &str, _: Vec<(String, String)>) -> Result<(), Refused> {
        Ok(())
    }

    fn stranger(&self, _: Platform, who: &Attempt) {
        self.w.lock().unwrap().strangers.push(who.clone());
    }
}

/// One request as the server read it.
pub struct Req {
    pub path: String,
    pub headers: String,
    pub body: Vec<u8>,
}

type Answer = dyn Fn(&Req) -> Option<(u16, Vec<u8>)> + Send + Sync;

/// Serves `answer` on this computer; None closes the connection without one. `down` refuses
/// everything, as a network that is gone.
pub fn serve(
    answer: impl Fn(&Req) -> Option<(u16, Vec<u8>)> + Send + Sync + 'static,
) -> (String, Arc<AtomicBool>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let down = Arc::new(AtomicBool::new(false));
    let (gone, answer) = (down.clone(), Arc::new(answer));
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (gone, answer) = (gone.clone(), answer.clone());
            std::thread::spawn(move || {
                if gone.load(Ordering::SeqCst) {
                    return;
                }
                let _ = one(s, &*answer, &gone);
            });
        }
    });
    (base, down)
}

fn one(mut s: TcpStream, answer: &Answer, gone: &AtomicBool) -> std::io::Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let mut first = String::new();
    r.read_line(&mut first)?;
    let (mut headers, mut len) = (String::new(), 0);
    loop {
        let mut line = String::new();
        r.read_line(&mut line)?;
        if line.trim().is_empty() {
            break;
        }
        let low = line.to_lowercase();
        if let Some(n) = low.strip_prefix("content-length:") {
            len = n.trim().parse().unwrap_or(0);
        }
        headers += &line;
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    let req = Req {
        path: first.split(' ').nth(1).unwrap_or_default().into(),
        headers,
        body,
    };
    let Some((status, body)) = answer(&req) else {
        return Ok(());
    };
    // Answered, but the network went before it got here.
    if gone.load(Ordering::SeqCst) {
        return Ok(());
    }
    write!(
        s,
        "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )?;
    s.write_all(&body)
}
