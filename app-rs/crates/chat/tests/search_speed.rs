//! How long the search over all chats (#278) takes with 1,000 saved chats. Prints, and holds the
//! 200 ms a search may take; run by hand (it writes about 300 MB to a temp folder):
//! `cargo test --release -p wraithgrid-chat --test search_speed -- --ignored --nocapture`

use std::time::Instant;

use serde_json::json;
use wraithgrid_chat::search::{Index, Target};
use wraithgrid_chat::views::save_view;

const CHATS: usize = 1000;
const TURNS: usize = 40;
const WORDS: &[&str] = &[
    "deploy",
    "the",
    "server",
    "with",
    "a",
    "fix",
    "for",
    "Login",
    "page",
    "and",
    "Docker",
    "image",
    "test",
    "fails",
    "because",
    "config",
    "is",
    "missing",
    "សិក្សា",
    "សាកលវិទ្យាល័យ",
    "ភ្នំពេញ",
    "ការងារ",
];

fn text(seed: &mut u64, words: usize) -> String {
    let mut out = String::new();
    for i in 0..words {
        *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        out.push_str(WORDS[(*seed >> 33) as usize % WORDS.len()]);
        out.push(if i % 14 == 13 { '\n' } else { ' ' });
    }
    out
}

#[test]
#[ignore = "a measurement, run by hand"]
fn a_thousand_chats() {
    let dir = tempfile::tempdir().unwrap();
    let mut seed = 7;
    let mut bytes = 0;
    let targets: Vec<Target> = (0..CHATS)
        .map(|n| {
            let mut items = vec![];
            for t in 0..TURNS {
                items.push(json!({"kind": "user", "id": format!("u{t}"), "images": 0,
                    "text": text(&mut seed, 30), "at": n * 1000 + t}));
                for k in 0..3 {
                    items.push(
                        json!({"kind": "tool", "id": format!("t{t}-{k}"), "name": "Bash",
                        "output": text(&mut seed, 250)}),
                    );
                }
                items.push(json!({"kind": "assistant", "id": format!("a{t}"),
                    "text": text(&mut seed, 180), "at": n * 1000 + t}));
            }
            // One chat, the oldest, has the word a search has to go through all of them for.
            if n == 0 {
                items.push(json!({"kind": "assistant", "id": "z", "text": "the zebra ស្វាយរៀង"}));
            }
            let raw = json!({"v": 1, "items": items}).to_string();
            bytes += raw.len();
            save_view(dir.path(), &format!("p{n}"), &raw).unwrap();
            Target {
                views: vec![format!("p{n}")],
                title: format!("Chat {n}"),
                used_at: n as i64,
            }
        })
        .collect();
    let ids: Vec<String> = targets.iter().map(|t| t.views[0].clone()).collect();
    println!("{CHATS} chats, {} MB on disk", bytes / 1_000_000);
    let index = Index::default();
    let t = Instant::now();
    index.refresh(dir.path(), &ids);
    println!("read all: {:?}", t.elapsed());
    let t = Instant::now();
    index.refresh(dir.path(), &ids);
    println!("nothing changed: {:?}", t.elapsed());
    for q in [
        "zebra",
        "ស្វាយរៀង",
        "docker",
        "សាកល",
        "z",
        "e",
        "not in any chat",
        "",
    ] {
        let t = Instant::now();
        let r = index.search(&targets, q, None, 100, || false).unwrap();
        let took = t.elapsed();
        println!("{q:?}: {} rows in {took:?}", r.hits.len());
        if !cfg!(debug_assertions) {
            assert!(took.as_millis() < 200, "{q:?} took {took:?}");
        }
    }
}
