use std::time::{Duration, SystemTime, UNIX_EPOCH};

use barlo_core::game::{
    MAX_STATE_BYTES, StateWatcher, WatchEvent, is_supported_version, parse_state_bytes,
};
use barlo_core::inference::eval_config;
use sim::balatro::BalEnv;

fn state_dump() -> serde_json::Value {
    let mut env = BalEnv::try_new(eval_config()).expect("env");
    env.reset("BARLO1");
    env.game().to_dump()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

#[test]
fn parses_wrapper_and_raw_dump() {
    let state = state_dump();
    let wrapper = serde_json::json!({
        "seq": 7,
        "ts": now_ms(),
        "profile": "1",
        "game_version": "1.0.1o",
        "state": state,
    });
    let bytes = serde_json::to_vec(&wrapper).unwrap();
    let (env, input) = parse_state_bytes(&bytes).unwrap();
    let input = input.expect("observation input");
    assert_eq!(env.seq, 7);
    assert_eq!(env.profile.as_deref(), Some("1"));
    assert_eq!(env.game_version.as_deref(), Some("1.0.1o"));
    assert_eq!(input.obs.len(), 8282);
    assert_eq!(input.mask.len(), 153);
    assert!(input.mask.iter().any(|&m| m != 0));

    // Raw upstream az_state dump is accepted too.
    let raw = serde_json::to_vec(&state).unwrap();
    let (env2, input2) = parse_state_bytes(&raw).unwrap();
    assert_eq!(env2.seq, 0);
    assert_eq!(input2, Some(input));

    // Control screens (win screen / game over) carry no observation.
    let control = serde_json::json!({
        "seq": 8,
        "ts": now_ms(),
        "screen": "win_screen",
        "control": {"screen": "win_screen", "back": "b_red", "stake": 8, "won": true},
        "state": serde_json::Value::Null,
    });
    let bytes = serde_json::to_vec(&control).unwrap();
    let (env, input) = parse_state_bytes(&bytes).unwrap();
    assert_eq!(env.screen.as_deref(), Some("win_screen"));
    assert!(input.is_none());
    assert_eq!(env.control.unwrap()["back"], "b_red");

    // Oversized payloads are rejected.
    let big = vec![b' '; MAX_STATE_BYTES as usize + 1];
    assert!(parse_state_bytes(&big).is_err());
}

#[test]
fn watcher_tracks_seq_lock_retries_and_staleness() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("barlo_state.json");
    let lock = dir.path().join("barlo_state.lock");
    let state = state_dump();
    let wrapper = serde_json::json!({"seq": 1, "ts": now_ms(), "state": state});
    std::fs::write(&path, serde_json::to_vec(&wrapper).unwrap()).unwrap();

    let mut w = StateWatcher::new(&path);
    let now = SystemTime::now();
    match w.poll_at(now) {
        WatchEvent::New {
            envelope, stale, ..
        } => {
            assert_eq!(envelope.seq, 1);
            assert!(!stale);
        }
        other => panic!("expected New, got {other:?}"),
    }
    assert!(matches!(w.poll_at(now), WatchEvent::Unchanged));

    // Lock file skips the poll without forgetting the last signature.
    std::fs::write(&lock, "1").unwrap();
    assert!(matches!(w.poll_at(now), WatchEvent::Locked));
    std::fs::remove_file(&lock).unwrap();
    assert!(matches!(w.poll_at(now), WatchEvent::Unchanged));

    // A new seq produces a New event.
    let wrapper2 = serde_json::json!({"seq": 2, "ts": now_ms(), "state": state});
    std::fs::write(&path, serde_json::to_vec(&wrapper2).unwrap()).unwrap();
    match w.poll_at(now) {
        WatchEvent::New { envelope, .. } => assert_eq!(envelope.seq, 2),
        other => panic!("expected New seq 2, got {other:?}"),
    }

    // Corrupt writes retry a few times, then fall back to Missing.
    std::fs::write(&path, b"{not json").unwrap();
    assert!(matches!(w.poll_at(now), WatchEvent::Error(_)));
    assert!(matches!(w.poll_at(now), WatchEvent::Error(_)));
    assert!(matches!(w.poll_at(now), WatchEvent::Error(_)));
    assert!(matches!(w.poll_at(now), WatchEvent::Missing));

    // Recovery on a valid file.
    std::fs::write(&path, serde_json::to_vec(&wrapper).unwrap()).unwrap();
    assert!(matches!(w.poll_at(now), WatchEvent::New { .. }));

    // Stale timestamp (older than 10s) is flagged.
    let old = now_ms().saturating_sub(30_000);
    let old_wrapper = serde_json::json!({"seq": 3, "ts": old, "state": state});
    std::fs::write(&path, serde_json::to_vec(&old_wrapper).unwrap()).unwrap();
    match w.poll_at(SystemTime::now()) {
        WatchEvent::New { stale, .. } => assert!(stale),
        other => panic!("expected New stale, got {other:?}"),
    }
}

#[test]
fn recreated_state_file_with_same_bytes_is_new_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("barlo_state.json");
    let wrapper = serde_json::json!({"seq": 1, "ts": now_ms(), "state": state_dump()});
    let bytes = serde_json::to_vec(&wrapper).unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let mut w = StateWatcher::new(&path);
    let now = SystemTime::now();
    assert!(matches!(w.poll_at(now), WatchEvent::New { .. }));
    assert!(matches!(w.poll_at(now), WatchEvent::Unchanged));

    // Uninstall/reinstall can remove and recreate the exact same snapshot.
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(w.poll_at(now), WatchEvent::Missing));
    std::fs::write(&path, &bytes).unwrap();
    assert!(matches!(w.poll_at(now), WatchEvent::New { .. }));
}

#[test]
fn version_check_is_soft() {
    assert!(is_supported_version(None));
    assert!(is_supported_version(Some("1.0.1o")));
    assert!(is_supported_version(Some("1.0.1o-FULL")));
    assert!(!is_supported_version(Some("1.1.0")));
    assert!(!is_supported_version(Some("2.0")));
}

#[test]
fn missing_file_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = StateWatcher::new(dir.path().join("nope.json"));
    assert!(matches!(w.poll(), WatchEvent::Missing));
    let _ = Duration::from_secs(1);
}
