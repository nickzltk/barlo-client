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
