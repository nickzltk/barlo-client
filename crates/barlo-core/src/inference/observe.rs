//! State dump -> AnteZero master observation (8,282 floats + 44 selection
//! floats + legal mask + selection specs + hand context).
//!
//! We never re-derive the observation: the vendored `sim` crate's
//! `BalEnv::write_all_obs` produces it. The vendored crate is the pinned
//! upstream commit with the `barlo-env-v2` patch (the hand reorder) and
//! `BalEnv::from_game`, which wraps a dumped `Game` without taking an action.

use serde::{Deserialize, Serialize};
use sim::Game as SimGame;
use sim::balatro::{
    BalConfig, BalEnv, HCTX_FORCED, HS_CTX, N_ACTIONS, N_SEL_VERBS, OBS_GROUPS, OBS_SIZE, SEL_F,
};
use sim::game::Game;

use super::actions::ActionSchema;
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

    /// The action schema this input is laid out for: the one whose mask and
    /// specs have exactly these lengths.
    pub fn schema(&self) -> Result<ActionSchema> {
        ActionSchema::ALL
            .into_iter()
            .find(|s| self.mask.len() == s.n_actions() && self.specs.len() == s.n_sel_verbs() * 3)
            .ok_or_else(|| {
                Error::Inference(format!(
                    "action mask ({}) and selection specs ({}) match no supported action schema",
                    self.mask.len(),
                    self.specs.len()
                ))
            })
    }

    /// The input of the same decision for a model of action schema `schema`.
    ///
    /// The schemas are append-only and an added action changes nothing about
    /// the others, so an older schema's input is this one without the actions
    /// it does not have. An input cannot be made for a newer schema: the
    /// legality of its added actions is not in it.
    pub fn for_schema(&self, schema: ActionSchema) -> Result<PolicyInput> {
        let own = self.schema()?;
        if schema.n_actions() > own.n_actions() {
            return Err(Error::Inference(format!(
                "an input of action schema {} cannot be used for {}",
                own.name(),
                schema.name()
            )));
        }
        let mut input = self.clone();
        input.mask.truncate(schema.n_actions());
        input.specs.truncate(schema.n_sel_verbs() * 3);
        Ok(input)
    }
}

/// The observation configuration used by published Barlo evaluation:
/// hide face-down cards, no softlocks, no joker-reorder mask. The hand reorder
/// is on (`barlo-env-v2`); [`PolicyInput::for_schema`] leaves it out for models
/// of action schema v1.
fn observation_config(endless_ante: i32) -> BalConfig {
    BalConfig {
        max_steps: 3000,
        endless_ante,
        disable_softlocks: true,
        hide_face_down: true,
        reorder_mask: false,
        hand_reorder: true,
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

/// Published evaluation config (stops at the ante-8 win).
pub fn eval_config() -> BalConfig {
    observation_config(8)
}

/// Live-game config: the published models were trained with endless_ante=16
/// and the observation/legal mask is identical before the win; keeping the
/// environment non-terminal at the win screen lets the client cash out and
/// continue into Endless Mode.
pub fn live_config() -> BalConfig {
    observation_config(16)
}

/// Build the policy inputs from an `az_state` dump (the value inside the
/// watcher's wrapper, or the upstream AnteZero dump itself).
pub fn observation_from_dump(dump: &serde_json::Value) -> Result<PolicyInput> {
    observation_from_dump_with_config(dump, eval_config())
}

pub fn observation_from_dump_with_config(
    dump: &serde_json::Value,
    cfg: BalConfig,
) -> Result<PolicyInput> {
    let game = SimGame::from_dump(dump)?;
    observation_from_game_with_config(game, cfg)
}

/// Build the policy inputs from an already parsed simulator game.
pub fn observation_from_game(game: Game) -> Result<PolicyInput> {
    observation_from_game_with_config(game, eval_config())
}

pub fn observation_from_game_with_config(game: Game, cfg: BalConfig) -> Result<PolicyInput> {
    let mut env = BalEnv::from_game(game, cfg).map_err(|e| Error::Sim(e.to_string()))?;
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
/// Rearranging hand cards does not change which decision it is, so the client
/// can reuse the previous recommendation (and only re-run on explicit refresh
/// or when something else in the state changes).
pub fn decision_fingerprint(input: &PolicyInput) -> String {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let n_verbs = input.specs.len() / 3;
    let reorder_verb = super::actions::sel_verbs()
        .iter()
        .position(|v| v == "REORDER_JOKERS")
        .unwrap_or(usize::MAX);

    // Work on a copy of the observation words so hand rows and joker rows can
    // be sorted canonically (order within the hand / joker row does not change
    // the decision problem; moving cards/jokers still changes the raw state,
    // which the UI uses to show a refresh button on the relevant rec).
    let mut words: Vec<u32> = input.obs.iter().map(|v| v.to_bits()).collect();

    let mut hand_perm: Option<Vec<usize>> = None;
    let mut hand_ctx: Option<Vec<i32>> = None;
    if let Some(hand) = group("hand") {
        let end = hand.offset + hand.rows * hand.cols;
        if end <= words.len() {
            let mut per_slot_elig = vec![0u64; hand.rows];
            for v in 0..n_verbs {
                if v == reorder_verb {
                    continue;
                }
                let mask = input.specs.get(v * 3 + 2).copied().unwrap_or(0) as u32;
                for (slot, bits) in per_slot_elig.iter_mut().enumerate() {
                    if (mask >> slot) & 1 != 0 {
                        *bits |= 1u64 << v;
                    }
                }
            }
            let mut pairs: Vec<(Vec<u32>, i32, u64, usize)> = (0..hand.rows)
                .map(|r| {
                    let start = hand.offset + r * hand.cols;
                    let row = words[start..start + hand.cols].to_vec();
                    let ctx = input.hctx.get(r).copied().unwrap_or(0);
                    (row, ctx, per_slot_elig[r], r)
                })
                .collect();
            pairs.sort_unstable();
            let mut perm = vec![0usize; hand.rows];
            let mut sorted_ctx = Vec::with_capacity(hand.rows);
            for (new_idx, (row, ctx, _, old_idx)) in pairs.iter().enumerate() {
                perm[*old_idx] = new_idx;
                sorted_ctx.push(*ctx);
                let start = hand.offset + new_idx * hand.cols;
                words[start..start + hand.cols].copy_from_slice(row);
            }
            hand_perm = Some(perm);
            hand_ctx = Some(sorted_ctx);
        }
    }

    let mut joker_perm: Option<Vec<usize>> = None;
    if let Some(jokers) = group("jokers") {
        let end = jokers.offset + jokers.rows * jokers.cols;
        if end <= words.len() {
            let mut rows: Vec<(Vec<u32>, usize)> = (0..jokers.rows)
                .map(|r| {
                    let start = jokers.offset + r * jokers.cols;
                    (words[start..start + jokers.cols].to_vec(), r)
                })
                .collect();
            rows.sort_unstable();
            let mut perm = vec![0usize; jokers.rows];
            for (new_idx, (row, old_idx)) in rows.iter().enumerate() {
                perm[*old_idx] = new_idx;
                let start = jokers.offset + new_idx * jokers.cols;
                words[start..start + jokers.cols].copy_from_slice(row);
            }
            joker_perm = Some(perm);
        }
    }

    words.hash(&mut hasher);
    for v in &input.sel {
        v.to_bits().hash(&mut hasher);
    }

    // Canonicalize the legal-action mask for joker-indexed actions.
    let mut mask = input.mask.clone();
    if let Some(perm) = &joker_perm {
        let base = sim::balatro::ACT_SELL_JOKER;
        for (old_i, &new_i) in perm.iter().enumerate() {
            if let Some(bit) = input.mask.get(base + old_i)
                && let Some(dst) = mask.get_mut(base + new_i)
            {
                *dst = *bit;
            }
        }
    }
    mask.hash(&mut hasher);

    // Canonicalize selection specs eligible bitsets for hand/joker slots.
    let map_bits = |mask: u32, perm: &[usize]| -> u32 {
        let mut out = 0u32;
        for (old_slot, &new_slot) in perm.iter().enumerate() {
            if (mask >> old_slot) & 1 != 0 {
                out |= 1u32 << new_slot;
            }
        }
        let beyond = if perm.len() < 32 {
            mask & !((1u32 << perm.len()) - 1)
        } else {
            0
        };
        out | beyond
    };
    for v in 0..n_verbs {
        input.specs[v * 3].hash(&mut hasher);
        input.specs[v * 3 + 1].hash(&mut hasher);
        let raw = input.specs[v * 3 + 2] as u32;
        let canonical = if raw == 0 {
            raw
        } else if v == reorder_verb {
            if let Some(perm) = &joker_perm {
                map_bits(raw, perm)
            } else {
                raw
            }
        } else if let Some(perm) = &hand_perm {
            map_bits(raw, perm)
        } else {
            raw
        };
        canonical.hash(&mut hasher);
    }

    if let Some(ctx) = &hand_ctx {
        ctx.hash(&mut hasher);
        if let Some(hand) = group("hand")
            && hand.rows < input.hctx.len()
        {
            input.hctx[hand.rows..].hash(&mut hasher);
        }
    } else {
        input.hctx.hash(&mut hasher);
    }
    // `reorder_may_matter` is intentionally not hashed: it is derived from
    // joker order, and a joker-order-only change must reuse the current
    // recommendation (with a refresh button on the reorder rec).
    format!("{:016x}", hasher.finish())
}
