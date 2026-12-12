//! Byte-for-byte checks against the TS: every expected value below was printed by the TS modules
//! themselves (src/shared/relay/{crypto,messages}.ts, src/renderer/lib/relay/wire.ts, run under
//! vitest on 2026-12-12) for the same inputs. Long outputs are pinned by SHA-256 of their JSON.
//! testdata/ts-items.json is renderer `ChatItem`s; testdata/ts-items.out.json is
//! `JSON.stringify(items.map((i) => wireItem(i, 'files')))`.

use sha2::{Digest, Sha256};

use crate::crypto::{self, tests::desktop, tests::D_P, tests::P_P, NONCE};
use crate::messages::{
    envelope, pairing_link_url, Ack, Counter, PairingLink, ToDesktop, ToWeb, WireModel,
};
use crate::wire::{self, BackgroundTask, ChatItem, Sent, Thread, WebApprovals};

fn sha(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap()
}

fn big(n: usize) -> Vec<ChatItem> {
    (0..n)
        .map(|i| ChatItem::Assistant {
            id: format!("a{i}"),
            text: "😀".repeat(6000),
        })
        .collect()
}

#[test]
fn a_sealed_ack_is_the_same_frame() {
    let ack = ToWeb::Ack(Ack {
        req: "r1".into(),
        ok: false,
        error: Some("That chat is gone.".into()),
        pane_id: None,
    });
    let mut c = Counter::new(1_765_000_000_000_000);
    let env = envelope(&mut c, &ack, 0);
    assert_eq!(
        env,
        r#"{"v":1,"n":1765000000000001,"m":{"kind":"ack","req":"r1","ok":false,"error":"That chat is gone."}}"#
    );
    let d = desktop();
    assert_eq!(
        crypto::seal_with_nonce(&d.send, &d.pairing_id, &env, &[7; NONCE]).unwrap(),
        "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcH9q_ts7YAL0vkHwRcB3_AdmL0INAj0FwwINTHCKKfeaLJNJS7FUpmA8bgCkfEvP0efMi-Nda_1wxVecIjzYWPus-A4oICdke2_o_tHF6mOZ03NgdFOS7JCJXzGD9_pd3I1AKidkXH2tnjCJGsiVR5-Vsq"
    );
}

#[test]
fn the_pairing_link_is_the_same_url() {
    let link = PairingLink {
        v: 1,
        server: "https://api.wraithgrid.cachewraith.com".into(),
        pairing_id: "pair_abc".into(),
        code: D_P.into(),
        desktop_key: P_P.into(),
        device_name: "Work laptop".into(),
    };
    assert_eq!(
        pairing_link_url("https://app.wraithgrid.cachewraith.com/", &link),
        "https://app.wraithgrid.cachewraith.com/pair#eyJ2IjoxLCJzZXJ2ZXIiOiJodHRwczovL2FwaS53cmFpdGhncmlkLmNhY2hld3JhaXRoLmNvbSIsInBhaXJpbmdJZCI6InBhaXJfYWJjIiwiY29kZSI6InBPQ1NrclpSd25pNWR5eFduMS1wdXhQWkJyUnF0b3lkLWR3clJBbjRvZ2siLCJkZXNrdG9wS2V5Ijoiem8wNjBjeTJNLXg3Y01GNEZLWEhiczBDbG9VRkRUUkhSYm9GaHc1WWZWayIsImRldmljZU5hbWUiOiJXb3JrIGxhcHRvcCJ9"
    );
}

#[test]
fn snapshots_and_updates_are_the_same_json() {
    let items = big(50);
    let t = Thread {
        items: &items,
        ..Default::default()
    };
    let snap = ToWeb::ChatSnapshot(wire::snapshot("p", &t, None, 10_000, WebApprovals::Off));
    assert_eq!(
        sha(&json(&snap)),
        "cf570f19a7f2e0be0d102f795c888eefde0ec084e6a8ae93c3ef6ea8d291c723"
    );
    let items = big(3);
    let t = Thread {
        items: &items,
        ..Default::default()
    };
    let mut sent = Sent::new();
    let ups: Vec<ToWeb> = wire::updates("p", &t, &mut sent, Some(false), WebApprovals::Off)
        .into_iter()
        .map(ToWeb::ChatUpdate)
        .collect();
    assert_eq!(
        sha(&json(&ups)),
        "2b491b1661688f23a03589955017a452b73e615e7853268e18958c7df023adf0"
    );
}

#[test]
fn every_kind_of_item_is_the_same_json() {
    let items: Vec<ChatItem> =
        serde_json::from_str(include_str!("testdata/ts-items.json")).unwrap();
    let out: Vec<_> = items
        .iter()
        .map(|i| wire::wire_item(i, WebApprovals::Files))
        .collect();
    assert_eq!(
        json(&out),
        include_str!("testdata/ts-items.out.json").trim_end()
    );
}

/// testdata/ts-to-desktop.txt is one JSON text per line; .out.json is what
/// `ToDesktop.safeParse(JSON.parse(line))` gave for each (its data, or null when refused).
#[test]
fn to_desktop_parses_as_zod_does() {
    let expected: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("testdata/ts-to-desktop.out.json")).unwrap();
    let lines: Vec<&str> = include_str!("testdata/ts-to-desktop.txt")
        .lines()
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(lines.len(), expected.len());
    for (i, (line, want)) in lines.iter().zip(&expected).enumerate() {
        let got = serde_json::from_str(line)
            .ok()
            .and_then(crate::messages::parse::<ToDesktop>)
            .map(|m| serde_json::to_value(m).unwrap())
            .unwrap_or(serde_json::Value::Null);
        assert_eq!(&got, want, "line {}: {line}", i + 1);
    }
}

#[test]
fn thumbs_settings_and_background_are_the_same_json() {
    let png = |n: usize| format!("data:image/png;base64,{}", "A".repeat(n));
    let frames: Vec<ToWeb> = wire::thumb_frames(
        "p1",
        "u1",
        &[png(100), "javascript:alert(1)".into(), png(45_000 * 2)],
    )
    .into_iter()
    .map(ToWeb::ChatThumb)
    .collect();
    assert_eq!(
        sha(&json(&frames)),
        "e1f20e098ffdb7182f4af5212e45c9e18534e970fcb71768a7ce17120ec972e9"
    );
    let models = [WireModel {
        value: "opus".into(),
        label: "Opus".into(),
        description: "d".repeat(400),
        efforts: vec!["low".into(), "high".into()],
    }];
    let s = wire::wire_settings(Some(&"x".repeat(120)), Some("high"), None, &models, None);
    assert_eq!(
        json(&s),
        format!(
            r#"{{"model":"{}","models":[{{"value":"opus","label":"Opus","description":"{}","efforts":["low","high"]}}],"effort":"high","mode":"default","modes":["default","acceptEdits","plan","dontAsk"]}}"#,
            "x".repeat(100),
            "d".repeat(300)
        )
    );
    let bg = [
        BackgroundTask {
            id: "b1".into(),
            kind: crate::messages::TaskKind::Shell,
            label: "dev".into(),
            since: 1000,
        },
        BackgroundTask {
            id: "b2".into(),
            kind: crate::messages::TaskKind::Agent,
            label: "later".into(),
            since: 99_000,
        },
    ];
    assert_eq!(
        json(&wire::wire_background(&bg, 10_000)),
        r#"[{"id":"b1","kind":"shell","label":"dev","ms":9000},{"id":"b2","kind":"agent","label":"later","ms":0}]"#
    );
}
