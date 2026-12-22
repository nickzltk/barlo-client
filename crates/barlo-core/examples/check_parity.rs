//! Compare the candle policy against golden torch outputs.
//! Usage: cargo run -p barlo-core --example check_parity -- <model_dir> <golden.jsonl>

use std::path::Path;

use barlo_core::inference::{Policy, PolicyInput};
use base64::Engine;

fn f32_vec(b64: &str) -> Vec<f32> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .expect("base64");
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: check_parity <model_dir> <golden.jsonl>");
        std::process::exit(2);
    }
    let model_dir = Path::new(&args[1]);
    let policy = Policy::load(model_dir).expect("load model");
    let text = std::fs::read_to_string(&args[2]).expect("read golden");
    let mut total = 0;
    let mut action_ok = 0;
    let mut picks_ok = 0;
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: serde_json::Value = serde_json::from_str(line).expect("line json");
        let input = PolicyInput {
            obs: f32_vec(row["obs"].as_str().unwrap()),
            sel: f32_vec(row["sel"].as_str().unwrap()),
            mask: row["mask"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as u8)
                .collect(),
            specs: row["specs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as i32)
                .collect(),
            hctx: row["hctx"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as i32)
                .collect(),
            reorder_may_matter: false,
        };
        let out = policy.predict(&input).expect("predict");
        let ref_action = row["ref_action"].as_u64().unwrap() as usize;
        let ref_picks: Vec<i32> = row["ref_picks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap() as i32)
            .collect();
        let picks = out.picks_clean();
        let ref_value = row["ref_value"].as_f64().unwrap() as f32;
        let a_ok = out.action == ref_action;
        let p_ok = picks == ref_picks;
        if a_ok {
            action_ok += 1;
        }
        if p_ok {
            picks_ok += 1;
        }
        total += 1;
        println!(
            "state {i}: action {} (ref {}) picks {:?} (ref {:?}) value {:.5} (ref {:.5}) {}",
            out.action,
            ref_action,
            picks,
            ref_picks,
            out.value,
            ref_value,
            if a_ok && p_ok { "OK" } else { "MISMATCH" }
        );
        if let Some(ref_logits) = row.get("ref_logits").and_then(|v| v.as_str()) {
            let rl = f32_vec(ref_logits);
            let mut top = (0..rl.len())
                .filter(|&a| input.mask[a] != 0)
                .collect::<Vec<_>>();
            top.sort_by(|&a, &b| rl[b].partial_cmp(&rl[a]).unwrap());
            let mut mine = (0..out.logits.len())
                .filter(|&a| input.mask[a] != 0)
                .collect::<Vec<_>>();
            mine.sort_by(|&a, &b| out.logits[b].partial_cmp(&out.logits[a]).unwrap());
            let ref_top = rl[top[0]];
            let my_top = out.logits[mine[0]];
            let max_diff = (0..rl.len())
                .map(|a| (rl[a] - out.logits[a]).abs())
                .fold(0.0f32, f32::max);
            println!(
                "   logits top ref={} ({:.5}) mine={} ({:.5}) max_abs_diff={:.6}",
                top[0], ref_top, mine[0], my_top, max_diff
            );
        }
    }
    println!("{action_ok}/{total} actions, {picks_ok}/{total} picks matched");
    if action_ok != total || picks_ok != total {
        std::process::exit(1);
    }
}
