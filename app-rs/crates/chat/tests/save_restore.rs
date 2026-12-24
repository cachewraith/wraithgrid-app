//! ADR 0006's condition for every adapter: saved and read back at any line, it goes on as if
//! nothing had happened, with the same events and the same lines for the CLI. Against the
//! recordings of the real CLIs, saved after every single line.

mod play;

use play::{play, recording, CLIS};
use serde_json::Value;
use wraithgrid_chat::chat_adapter_for;

#[test]
fn an_adapter_saved_after_any_line_goes_on_the_same() {
    for (cli, file) in CLIS {
        let start = play::adapter(cli).save();
        let fresh = || {
            let mut a = play::adapter(cli);
            assert!(a.restore(&start), "{cli}");
            a
        };
        let whole = play(cli, &recording(file), fresh(), |a| a);
        let mut saves = 0;
        let pieces = play(cli, &recording(file), fresh(), |a| {
            // Through text, as in the saved view.
            let saved: Value = serde_json::from_str(&a.save().to_string()).unwrap();
            let mut b = play::adapter(cli);
            assert!(b.restore(&saved), "{file}: {saved}");
            saves += 1;
            b
        });
        assert!(saves >= recording(file).len());
        play::same(file, &pieces.sent, &whole.sent);
        play::same(file, &pieces.events, &whole.events);
        assert!(whole.events.len() > 5, "{file}");
    }
}

#[test]
fn a_saved_state_of_another_shape_is_refused() {
    for (cli, _) in CLIS {
        let mut a = chat_adapter_for(cli).unwrap();
        assert!(!a.restore(&Value::Null), "{cli}");
        assert!(
            !a.restore(&serde_json::json!({ "seq": "x", "taken": "x" })),
            "{cli}"
        );
    }
}
