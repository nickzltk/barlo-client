//! Offline T1 replay: replay captured real-game dumps with a real model and
//! verify advisor-mode reorder filtering.
//!
//! Usage:
//!   cargo run --release -p barlo-core --example replay_t1 -- <model_dir> <dump_dir>...

use std::collections::BTreeMap;
use std::path::Path;

use barlo_core::game::parse_state_bytes;
use barlo_core::inference::{CandleEngine, action_names, decode_action, decode_state};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: replay_t1 <model_dir> <dump_dir>...");
        std::process::exit(2);
    }
    let engine = CandleEngine::load(Path::new(&args[1])).expect("load model");
    let names = action_names();
    let mut files = Vec::new();
    for dir in &args[2..] {
        let mut stack = vec![Path::new(dir).to_path_buf()];
        while let Some(p) = stack.pop() {
            if p.is_dir() {
                for entry in std::fs::read_dir(&p).expect("read dir") {
                    stack.push(entry.expect("dir entry").path());
                }
            } else if p.extension().and_then(|s| s.to_str()) == Some("json") {
                files.push(p);
            }
        }
    }
    files.sort();
    let mut total = 0usize;
    let mut raw_reorder = 0usize;
    let mut filtered_reorder = 0usize;
    let mut kept_reorder = 0usize;
    let mut changed_non_reorder = 0usize;
    let mut pack_reorders = 0usize;
    let mut pack_filtered = 0usize;
    let mut raw_by_phase: BTreeMap<String, usize> = BTreeMap::new();
    let mut filtered_actions: BTreeMap<String, usize> = BTreeMap::new();
    let mut errors = Vec::new();
    for path in &files {
        let bytes = std::fs::read(path).expect("read dump");
        let (_env, input) = match parse_state_bytes(&bytes) {
            Ok((env, Some(input))) => (env, input),
            Ok((_, None)) => {
                eprintln!("{}: control screen without observation", path.display());
                continue;
            }
            Err(e) => {
                errors.push(format!("{}: parse: {e}", path.display()));
                continue;
            }
        };
        total += 1;
        let state = decode_state(&input);
        let phase = state.phase.clone();
        let raw = match engine.policy().predict(&input) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{}: raw predict: {e}", path.display()));
                continue;
            }
        };
        let raw_picks = raw.picks_clean();
        let raw_action = match decode_action(raw.action, &raw_picks, &state) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{}: raw decode: {e}", path.display()));
                continue;
            }
        };
        let rec = match engine.recommend(&input, "replay", "Replay") {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{}: recommend: {e}", path.display()));
                continue;
            }
        };
        if raw_action.action == "REORDER_JOKERS" {
            raw_reorder += 1;
            *raw_by_phase.entry(phase.clone()).or_default() += 1;
            if phase.ends_with("_pack") {
                pack_reorders += 1;
            }
            let noop = raw_action
                .order
                .iter()
                .enumerate()
                .all(|(i, s)| s.from == i + 1);
            if noop {
                if rec.action.action == "REORDER_JOKERS" {
                    errors.push(format!(
                        "{}: no-op reorder was not replaced",
                        path.display()
                    ));
                } else {
                    filtered_reorder += 1;
                    *filtered_actions
                        .entry(rec.action.action.clone())
                        .or_default() += 1;
                    if phase.ends_with("_pack") {
                        pack_filtered += 1;
                    }
                }
            } else {
                kept_reorder += 1;
                match &rec.alternate_action {
                    Some(alt) if alt.action.action != "REORDER_JOKERS" => {
                        *filtered_actions
                            .entry(format!("alt:{}", alt.action.action))
                            .or_default() += 1;
                    }
                    _ => errors.push(format!(
                        "{}: meaningful reorder missing non-reorder alternate",
                        path.display()
                    )),
                }
            }
        } else if rec.action.action != raw_action.action {
            changed_non_reorder += 1;
            errors.push(format!(
                "{}: non-reorder recommendation changed: {} -> {}",
                path.display(),
                raw_action.action,
                rec.action.action
            ));
        }
    }
    println!("replayed {total} dumps");
    println!("raw REORDER_JOKERS: {raw_reorder} {raw_by_phase:?}");
    println!("filtered: {filtered_reorder}, kept real reorders: {kept_reorder}");
    println!("pack raw reorders: {pack_reorders}, filtered: {pack_filtered}");
    println!("filtered-to actions: {filtered_actions:?}");
    println!("non-reorder changes: {changed_non_reorder}");
    println!("errors: {}", errors.len());
    for e in errors.iter().take(20) {
        eprintln!("ERROR {e}");
    }
    assert_eq!(changed_non_reorder, 0);
    assert!(errors.is_empty());
    // Sanity: no action names unknown.
    assert!(names.len() == 152);
}
