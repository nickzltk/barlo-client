//! End-to-end core pipeline smoke test: state file -> watcher -> observation ->
//! candle policy -> friendly recommendation. Skipped without a model directory.

use std::time::{SystemTime, UNIX_EPOCH};

use barlo_core::game::{StateWatcher, WatchEvent, parse_state_bytes};
use barlo_core::inference::{CandleEngine, eval_config};
use sim::balatro::BalEnv;

#[test]
fn state_file_to_friendly_recommendation() {
    let Some(model_dir) = std::env::var_os("BARLO_TEST_MODEL_DIR") else {
        eprintln!("BARLO_TEST_MODEL_DIR not set — skipping core e2e smoke test");
        return;
    };
    let engine = CandleEngine::load(std::path::Path::new(&model_dir)).expect("load model");

    let mut env = BalEnv::try_new(eval_config()).expect("env");
    env.reset("BARLO1");
    if env.game().flow.state == sim::State::BlindSelect {
        env.step_select(sim::balatro::ACT_SELECT_BLIND as i32, &[]);
    }
    let dump = env.game().to_dump();
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let wrapper = serde_json::json!({
        "seq": 42,
        "ts": now_ms,
        "profile": "1",
        "game_version": "1.0.1o",
        "state": dump,
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("barlo_state.json");
    std::fs::write(&path, serde_json::to_vec(&wrapper).unwrap()).unwrap();

    let mut watcher = StateWatcher::new(&path);
    let (_, input, stale) = match watcher.poll() {
        WatchEvent::New {
            envelope,
            input,
            stale,
        } => {
            assert_eq!(envelope.seq, 42);
            assert_eq!(envelope.game_version.as_deref(), Some("1.0.1o"));
            (envelope, input.expect("observation"), stale)
        }
        other => panic!("expected New, got {other:?}"),
    };
    assert!(!stale);

    let rec = engine
        .recommend(
            &input,
            "barlo-green",
            "Barlo Green — Green Deck / Gold Stake",
        )
        .expect("recommend");
    assert_eq!(rec.state.phase, "selecting_hand");
    assert!(!rec.action.label.is_empty());
    assert!(rec.confidence > 0.0 && rec.confidence <= 1.0);
    assert!(rec.value.expect("model value").is_finite());
    assert!(!rec.state.highlighted.is_empty());
    // Every highlighted index points into the action's pick area.
    let pick_len = if rec.action.pick_area == "jokers" {
        rec.state.jokers.len()
    } else {
        rec.state.hand.len()
    };
    for &i in &rec.state.highlighted {
        assert!(
            i < pick_len,
            "highlight index {i} out of range for pick_area {}",
            rec.action.pick_area
        );
    }
    // The recommendation never leaks face-down cards.
    for card in &rec.state.hand {
        if card.face_down {
            assert_eq!(card.label, "?");
        }
    }
    println!(
        "recommendation: {} (confidence {:.1}%, value {:.2}, {:.1} ms)",
        rec.action.label,
        rec.confidence * 100.0,
        rec.value.expect("model value"),
        rec.inference_ms
    );
}

#[test]
fn real_t1_reorders_offer_non_reorder_alternative_or_are_replaced() {
    let Some(model_dir) = std::env::var_os("BARLO_TEST_MODEL_DIR") else {
        eprintln!("BARLO_TEST_MODEL_DIR not set — skipping real T1 reorder test");
        return;
    };
    let engine = CandleEngine::load(std::path::Path::new(&model_dir)).expect("load model");
    for name in ["shop_2_jokers.json", "standard_pack.json"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/data/t1")
            .join(name);
        let bytes = std::fs::read(&path).expect("read T1 fixture");
        let input = parse_state_bytes(&bytes)
            .expect("parse T1 fixture")
            .1
            .expect("observation");
        let rec = engine
            .recommend(&input, "barlo-green", "Barlo Green")
            .expect("recommend");
        if rec.action.action == "REORDER_JOKERS" {
            let alt = rec
                .alternate_action
                .as_ref()
                .expect("reorder should include a non-reorder alternate");
            assert_ne!(alt.action.action, "REORDER_JOKERS");
            println!("{name}: reorder + alternate: {}", alt.action.label);
        } else {
            assert!(
                rec.alternate_action.is_none(),
                "non-reorder primary should not have an alternate"
            );
            println!("{name}: replaced no-op reorder with {}", rec.action.label);
        }
    }
}
