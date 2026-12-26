//! Generate golden inference inputs from the embedded simulator by playing
//! seeded games with a seeded random legal policy.
//!
//! Usage:
//!   cargo run -p barlo-core --example gen_corpus -- <out.jsonl> [max_states_per_seed]
//!
//! The rows have the newest action schema. Random play rarely owns the jokers
//! that make the order of the held cards count, so the last rows are first
//! hands with such jokers, where `REORDER_HAND` is legal.
//!
//! Each line: {"seed","decision","obs"(base64 f32 LE),"sel","mask","specs","hctx"}.
//! `scripts/make_golden.py` feeds these to the upstream torch policy and
//! appends the reference action/picks/value.

use std::io::Write;

use barlo_core::inference::{eval_config, observation_from_game};
use base64::Engine;
use sim::balatro::{ACT_REORDER_HAND, BalEnv, SelSpec, sel_verb_index};
use sim::data::{Back, Joker};
use sim::inject::Inject;
use sim::{Action, Game, Stake};

fn b64_f32(v: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(v.len() * 4);
    for x in v {
        bytes.extend_from_slice(&x.to_le_bytes());
    }
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

fn random_picks(
    env: &BalEnv,
    action: usize,
    specs: &[i32],
    hctx: &[i32],
    rng: &mut Rng,
) -> Vec<i32> {
    let Some(v) = sel_verb_index(action) else {
        return Vec::new();
    };
    let spec = SelSpec {
        lo: specs[v * 3] as usize,
        hi: specs[v * 3 + 1] as usize,
        eligible: specs[v * 3 + 2] as u32,
    };
    let mut prefix: u32 = 0;
    if action != sim::balatro::ACT_REORDER_JOKERS && action != sim::balatro::ACT_REORDER_HAND {
        for (i, &h) in hctx.iter().take(24).enumerate() {
            if (h & (1 << 9)) != 0 {
                prefix |= 1 << i;
            }
        }
    }
    let mut picks = Vec::new();
    for k in 0..5 {
        let rule = env.pick_rule(v, &spec, prefix, k);
        if rule.cards == 0 {
            break;
        }
        if k >= spec.lo && rule.can_stop && (rng.below(2) == 0 || k >= spec.hi) {
            break;
        }
        let mut choices = Vec::new();
        for bit in 0..24 {
            if (rule.cards >> bit) & 1 != 0 {
                choices.push(bit);
            }
        }
        if choices.is_empty() {
            break;
        }
        if k >= spec.lo && rule.can_stop && rng.below(3) == 0 {
            break;
        }
        let pick = choices[rng.below(choices.len() as u64) as usize];
        picks.push(pick);
        prefix |= 1 << pick;
    }
    picks
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args
        .get(1)
        .cloned()
        .unwrap_or_else(|| "corpus.jsonl".into());
    let limit: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(24);
    let mut out = std::fs::File::create(&out_path).expect("create output");
    let seeds = ["BARLO1", "BARLO2", "BARLO3", "GOLDST", "PACKS1", "BOSSE1"];
    let mut total = 0usize;
    for (si, seed) in seeds.iter().enumerate() {
        let cfg = eval_config();
        let mut env = match BalEnv::try_new(cfg) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("config error: {e}");
                return;
            }
        };
        env.reset(seed);
        let mut rng = Rng(0x9e3779b97f4a7c15u64 ^ ((si as u64 + 1) * 0x1234567));
        let mut decision = 0usize;
        let mut written = 0usize;
        for _step in 0..600 {
            let mut obs = vec![0.0f32; sim::balatro::OBS_SIZE];
            let mut sel = vec![0.0f32; sim::balatro::SEL_F];
            let mut mask = vec![0u8; sim::balatro::N_ACTIONS];
            let mut specs = vec![0i32; sim::balatro::N_SEL_VERBS * 3];
            let mut hctx = vec![0i32; sim::balatro::HS_CTX];
            env.write_all_obs(&mut obs, &mut sel, &mut mask, &mut specs, &mut hctx);
            if written < limit {
                let legal: Vec<usize> = mask
                    .iter()
                    .enumerate()
                    .filter(|&(_, &m)| m != 0)
                    .map(|(i, _)| i)
                    .collect();
                if !legal.is_empty() {
                    let line = serde_json::json!({
                        "seed": seed,
                        "decision": decision,
                        "obs": b64_f32(&obs),
                        "sel": b64_f32(&sel),
                        "mask": mask,
                        "specs": specs,
                        "hctx": hctx,
                    });
                    writeln!(out, "{line}").expect("write");
                    total += 1;
                    written += 1;
                }
            }
            // Cross-check that observation_from_game(from_dump) is identical.
            if decision == 0 && si == 0 {
                let dump = env.game().to_dump();
                let game = sim::Game::from_dump(&dump).expect("roundtrip dump");
                let input = observation_from_game(game).expect("observe");
                assert_eq!(input.obs, obs, "obs roundtrip mismatch");
                assert_eq!(input.sel, sel);
                assert_eq!(input.mask, mask);
                assert_eq!(input.specs, specs);
                assert_eq!(input.hctx, hctx);
            }
            let legal: Vec<usize> = mask
                .iter()
                .enumerate()
                .filter(|&(_, &m)| m != 0)
                .map(|(i, _)| i)
                .collect();
            if legal.is_empty() {
                break;
            }
            // Bias toward non-blind transitions sometimes: choose a random legal action.
            let action = legal[rng.below(legal.len() as u64) as usize];
            let picks = random_picks(&env, action, &specs, &hctx, &mut rng);
            let info = env.step_select(action as i32, &picks);
            decision += 1;
            if info.terminated || info.truncated {
                break;
            }
        }
        eprintln!(
            "seed {seed}: wrote {written} states over {decision} decisions (phase {:?})",
            env.game().flow.state
        );
    }
    let mut held = 0usize;
    for i in 0..200 {
        if held == limit {
            break;
        }
        let seed = format!("HELD{i}");
        let mut game = Game::new_run(&seed, Back::Red, Stake::White);
        for joker in [Joker::RaisedFist, Joker::ShootTheMoon, Joker::Baron] {
            game.inject(Inject::joker(joker));
        }
        game.step(Action::SelectBlind).expect("select blind");
        let input = observation_from_game(game).expect("observe");
        if input.mask[ACT_REORDER_HAND] != 0 {
            let line = serde_json::json!({
                "seed": seed,
                "decision": 0,
                "obs": b64_f32(&input.obs),
                "sel": b64_f32(&input.sel),
                "mask": input.mask,
                "specs": input.specs,
                "hctx": input.hctx,
            });
            writeln!(out, "{line}").expect("write");
            held += 1;
        }
    }
    total += held;
    eprintln!("wrote {total} states to {out_path}, {held} with a legal hand reorder");
}
