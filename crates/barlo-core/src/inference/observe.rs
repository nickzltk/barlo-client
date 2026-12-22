//! State dump -> AnteZero master observation (8,282 floats + 44 selection
//! floats + legal mask + selection specs + hand context).
//!
//! We never re-derive the observation: the vendored upstream `sim` crate's
//! `BalEnv::write_all_obs` produces it. The only patch to the vendored crate is
//! `BalEnv::from_game`, which wraps a dumped `Game` without taking an action.

use serde::{Deserialize, Serialize};
use sim::Game as SimGame;
use sim::balatro::{
    BalConfig, BalEnv, HCTX_FORCED, HS_CTX, N_ACTIONS, N_SEL_VERBS, OBS_GROUPS, OBS_SIZE, SEL_F,
};
use sim::game::Game;

use crate::{Error, Result};

pub const OBS_LEN: usize = OBS_SIZE;
pub const SEL_LEN: usize = SEL_F;
pub const SPEC_LEN: usize = N_SEL_VERBS * 3;

/// The exact inputs the policy consumes for one decision.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PolicyInput {
    pub obs: Vec<f32>,
    pub sel: Vec<f32>,
    pub mask: Vec<u8>,
    pub specs: Vec<i32>,
    pub hctx: Vec<i32>,
    /// Simulator verdict: whether joker order can change what the next action
    /// does (used by advisor-mode reorder filtering).
    #[serde(default)]
    pub reorder_may_matter: bool,
}

impl PolicyInput {
    /// The 8,326-float model input vector: observation followed by selection.
    pub fn x(&self) -> Vec<f32> {
        let mut x = Vec::with_capacity(self.obs.len() + self.sel.len());
        x.extend_from_slice(&self.obs);
        x.extend_from_slice(&self.sel);
        x
    }
}

/// The observation configuration used by published Barlo evaluation:
/// hide face-down cards, no softlocks, no joker-reorder mask.
pub fn eval_config() -> BalConfig {
    BalConfig {
        max_steps: 3000,
        endless_ante: 8,
        disable_softlocks: true,
        hide_face_down: true,
        reorder_mask: false,
        reward_win_log: true,
        reward_skip_deferred: true,
        reward_money: false,
        money_per_reward: 15.0,
        reward_best_score: false,
        reward_blind: 1.0,
        reward_win: 10.0,
        reward_deckfix: 0.0,
        step_cost: 0.0,
        toggle_cost: 0.0,
        reward_lose: 0.0,
        reward_lose_partial: true,
        record: false,
        ..BalConfig::default()
    }
}

/// Build the policy inputs from an `az_state` dump (the value inside the
/// watcher's wrapper, or the upstream AnteZero dump itself).
pub fn observation_from_dump(dump: &serde_json::Value) -> Result<PolicyInput> {
    let game = SimGame::from_dump(dump)?;
    observation_from_game(game)
}

/// Build the policy inputs from an already parsed simulator game.
pub fn observation_from_game(game: Game) -> Result<PolicyInput> {
    let mut env = BalEnv::from_game(game, eval_config()).map_err(|e| Error::Sim(e.to_string()))?;
    let mut obs = vec![0.0f32; OBS_LEN];
    let mut sel = vec![0.0f32; SEL_LEN];
    let mut mask = vec![0u8; N_ACTIONS];
    let mut specs = vec![0i32; SPEC_LEN];
    let mut hctx = vec![0i32; HS_CTX];
    env.write_all_obs(&mut obs, &mut sel, &mut mask, &mut specs, &mut hctx);
    let reorder_may_matter = env.reorder_may_matter();
    Ok(PolicyInput {
        obs,
        sel,
        mask,
        specs,
        hctx,
        reorder_may_matter,
    })
}

/// An observation group's offset and shape in the flat buffer.
#[derive(Clone, Copy, Debug)]
pub struct Group {
    pub name: &'static str,
    pub offset: usize,
    pub rows: usize,
    pub cols: usize,
}

pub fn groups() -> Vec<Group> {
    let mut out = Vec::with_capacity(OBS_GROUPS.len());
    let mut off = 0usize;
    for g in OBS_GROUPS {
        out.push(Group {
            name: g.name,
            offset: off,
            rows: g.rows,
            cols: g.columns,
        });
        off += g.rows * g.columns;
    }
    out
}

pub fn group(name: &str) -> Option<Group> {
    groups().into_iter().find(|g| g.name == name)
}

/// Whether a card is forced into the selection by a boss blind.
pub fn is_forced(hctx: &[i32], slot: usize) -> bool {
    hctx.get(slot).is_some_and(|v| (v & HCTX_FORCED) != 0)
}

/// Fingerprint of the policy input ignoring the order of cards in the hand.
/// Rearranging hand cards does not change the decision problem, so the client
/// can reuse the previous recommendation (and only re-run on explicit refresh
/// or when something else in the state changes).
pub fn decision_fingerprint(input: &PolicyInput) -> String {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if let Some(hand) = group("hand") {
        let end = hand.offset + hand.rows * hand.cols;
        let n_verbs = input.specs.len() / 3;
        // Selection verbs whose eligible bitmask indexes hand slots. The
        // REORDER_JOKERS verb (index 20) indexes jokers instead.
        const REORDER_VERB: usize = 20;
        let mut per_slot_elig = vec![0u32; hand.rows];
        for v in 0..n_verbs {
            if v == REORDER_VERB {
                continue;
            }
            let mask = input.specs.get(v * 3 + 2).copied().unwrap_or(0) as u32;
            for (slot, bits) in per_slot_elig.iter_mut().enumerate() {
                if (mask >> slot) & 1 != 0 {
                    *bits |= 1u32 << v;
                }
            }
        }
        let mut pairs: Vec<(Vec<u32>, i32, u32, usize)> = (0..hand.rows)
            .map(|r| {
                let start = hand.offset + r * hand.cols;
                let row = input.obs[start..start + hand.cols]
                    .iter()
                    .map(|v| v.to_bits())
                    .collect();
                let ctx = input.hctx.get(r).copied().unwrap_or(0);
                (row, ctx, per_slot_elig[r], r)
            })
            .collect();
        pairs.sort_unstable();
        let mut old_to_new = vec![0usize; hand.rows];
        for (new_idx, (_, _, _, old_idx)) in pairs.iter().enumerate() {
            old_to_new[*old_idx] = new_idx;
        }

        for v in &input.obs[..hand.offset] {
            v.to_bits().hash(&mut hasher);
        }
        for (row, _, _, _) in &pairs {
            row.hash(&mut hasher);
        }
        if end <= input.obs.len() {
            for v in &input.obs[end..] {
                v.to_bits().hash(&mut hasher);
            }
        }
        for v in &input.sel {
            v.to_bits().hash(&mut hasher);
        }
        input.mask.hash(&mut hasher);
        for v in 0..n_verbs {
            input.specs[v * 3].hash(&mut hasher);
            input.specs[v * 3 + 1].hash(&mut hasher);
            let mask = input.specs[v * 3 + 2] as u32;
            let canonical = if v == REORDER_VERB || mask == 0 {
                mask
            } else {
                let mut out = 0u32;
                for (old_slot, new_slot) in old_to_new.iter().enumerate() {
                    if (mask >> old_slot) & 1 != 0 {
                        out |= 1u32 << new_slot;
                    }
                }
                let beyond = if hand.rows < 32 {
                    mask & !((1u32 << hand.rows) - 1)
                } else {
                    0
                };
                out | beyond
            };
            canonical.hash(&mut hasher);
        }
        for (_, ctx, _, _) in &pairs {
            ctx.hash(&mut hasher);
        }
        if hand.rows < input.hctx.len() {
            input.hctx[hand.rows..].hash(&mut hasher);
        }
    } else {
        for v in &input.obs {
            v.to_bits().hash(&mut hasher);
        }
        for v in &input.sel {
            v.to_bits().hash(&mut hasher);
        }
        input.mask.hash(&mut hasher);
        input.specs.hash(&mut hasher);
        input.hctx.hash(&mut hasher);
    }
    input.reorder_may_matter.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
