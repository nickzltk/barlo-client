//! Generate golden-parity inputs by playing seeded games with the candle policy.
//! This is only for building diverse test inputs; reference labels still come
//! from the upstream torch policy in `scripts/make_golden.py`.
//!
//! Usage: cargo run --release -p barlo-core --example gen_corpus_policy -- <model_dir> <out.jsonl> [max_states_per_seed]

use std::io::Write;

use barlo_core::inference::{ActionSchema, Policy, eval_config, observation_from_game};
use base64::Engine;
use sim::balatro::BalEnv;

fn b64_f32(v: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(v.len() * 4);
    for x in v {
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: gen_corpus_policy <model_dir> <out.jsonl> [max_states_per_seed]");
        std::process::exit(2);
    }
    let policy = Policy::load(std::path::Path::new(&args[1])).expect("load policy");
    let out_path = &args[2];
    let limit: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(30);
    let mut out = std::fs::File::create(out_path).expect("create output");
    let seeds = [
        "BARLO1", "BARLO2", "GOLDST", "PACKS1", "BOSSE1", "GREEN1", "GREEN2", "BLUE1",
    ];
    let mut total = 0usize;
    for seed in seeds {
        let mut cfg = eval_config();
        cfg.hand_reorder = policy.schema() == ActionSchema::V2;
        let mut env = BalEnv::try_new(cfg).expect("env");
        env.reset(seed);
        let mut decision = 0usize;
        let mut written = 0usize;
        for _ in 0..900 {
            let mut obs = vec![0.0f32; sim::balatro::OBS_SIZE];
            let mut sel = vec![0.0f32; sim::balatro::SEL_F];
            let mut mask = vec![0u8; sim::balatro::N_ACTIONS];
            let mut specs = vec![0i32; sim::balatro::N_SEL_VERBS * 3];
            let mut hctx = vec![0i32; sim::balatro::HS_CTX];
            env.write_all_obs(&mut obs, &mut sel, &mut mask, &mut specs, &mut hctx);
            if !mask.iter().any(|&m| m != 0) {
                break;
            }
            let input = barlo_core::inference::PolicyInput {
                obs: obs.clone(),
                sel: sel.clone(),
                mask,
                specs,
                hctx: hctx.clone(),
                reorder_may_matter: env.reorder_may_matter(),
            }
            .for_schema(policy.schema())
            .expect("the model's action schema");
            // Ensure our observation helper agrees with the direct env buffer.
            if decision == 0 {
                let check = observation_from_game(env.game().clone()).expect("obs");
                assert_eq!(check.obs, obs);
            }
            if written < limit {
                let line = serde_json::json!({
                    "seed": seed,
                    "decision": decision,
                    "obs": b64_f32(&obs),
                    "sel": b64_f32(&sel),
                    "mask": input.mask,
                    "specs": input.specs,
                    "hctx": hctx,
                });
                writeln!(out, "{line}").expect("write");
                total += 1;
                written += 1;
            }
            let pred = policy.predict(&input).expect("predict");
            let picks: Vec<i32> = pred.picks.iter().copied().filter(|&p| p >= 0).collect();
            let info = env.step_select(pred.action as i32, &picks);
            decision += 1;
            if info.terminated || info.truncated {
                break;
            }
            if written >= limit {
                break;
            }
        }
        eprintln!(
            "seed {seed}: wrote {written} states over {decision} decisions (final ante {}, phase {:?})",
            env.game().run.ante,
            env.game().flow.state
        );
    }
    eprintln!("wrote {total} states to {out_path}");
}
