//! The inference boundary. The UI talks only to an `InferenceEngine`, so the
//! `candle` policy can be swapped for another backend (e.g. a bundled Python
//! sidecar) without touching the app layer.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::actions::{N_ACTIONS, N_SEL_VERBS, action_names, sel_verbs};
use super::decoder::{Card, FriendlyAction, StateSummary, decode_action, decode_state};
use super::observe::{OBS_LEN, PolicyInput, SEL_LEN, SPEC_LEN};
use super::policy::{Policy, PolicyOutput};
use crate::{Error, Result};

/// A model's recommendation for one observed decision point.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recommendation {
    pub action_index: usize,
    pub action: FriendlyAction,
    pub confidence: f32,
    pub value: f32,
    pub state: StateSummary,
    pub model_id: String,
    pub model_display_name: String,
    pub inference_ms: f64,
    pub illegal: bool,
}

pub trait InferenceEngine: Send + Sync {
    fn predict(&self, input: &PolicyInput) -> Result<PolicyOutput>;
}

#[derive(Clone, Debug)]
struct ReorderGuard {
    board_key: String,
    before: Vec<String>,
    after: Vec<String>,
}

/// The CPU `candle` implementation.
pub struct CandleEngine {
    policy: Policy,
    reorder_guard: Mutex<Option<ReorderGuard>>,
}

impl CandleEngine {
    pub fn load(model_dir: &std::path::Path) -> Result<Self> {
        Ok(Self {
            policy: Policy::load(model_dir)?,
            reorder_guard: Mutex::new(None),
        })
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Clear advisor-only state (the reorder ping-pong guard). Used by
    /// offline replay/tests so each state is evaluated independently.
    pub fn reset_advisor_state(&self) {
        if let Ok(mut guard) = self.reorder_guard.lock() {
            *guard = None;
        }
    }

    /// A `REORDER_JOKERS` action that leaves the jokers in their current order.
    fn is_noop_reorder(action: &FriendlyAction) -> bool {
        action.action == "REORDER_JOKERS"
            && action
                .order
                .iter()
                .enumerate()
                .all(|(i, slot)| slot.from == i + 1)
    }

    fn joker_identity(card: &Card) -> String {
        format!(
            "{}|{}|{}|{}",
            card.center,
            card.label,
            card.detail.as_deref().unwrap_or(""),
            card.face_down
        )
    }

    fn joker_order_key(jokers: &[Card]) -> Vec<String> {
        jokers.iter().map(Self::joker_identity).collect()
    }

    /// Board identity ignoring joker order, so following a reorder can be
    /// distinguished from an actual board change.
    fn board_key(summary: &StateSummary) -> String {
        let mut canonical = summary.clone();
        canonical.highlighted.clear();
        canonical
            .jokers
            .sort_by(|a, b| Self::joker_identity(a).cmp(&Self::joker_identity(b)));
        serde_json::to_string(&canonical).unwrap_or_default()
    }

    fn reorder_target_order(action: &FriendlyAction, summary: &StateSummary) -> Vec<String> {
        action
            .order
            .iter()
            .filter_map(|slot| {
                slot.from
                    .checked_sub(1)
                    .and_then(|i| summary.jokers.get(i))
                    .map(Self::joker_identity)
            })
            .collect()
    }

    fn should_suppress_reorder(
        action: &FriendlyAction,
        input: &PolicyInput,
        state: &StateSummary,
        guard: Option<&ReorderGuard>,
    ) -> bool {
        if action.action != "REORDER_JOKERS" {
            return false;
        }
        if Self::is_noop_reorder(action) || !input.reorder_may_matter {
            return true;
        }
        if let Some(guard) = guard {
            let current = Self::joker_order_key(&state.jokers);
            let target = Self::reorder_target_order(action, state);
            if guard.board_key == Self::board_key(state)
                && guard.after == current
                && guard.before == target
            {
                return true;
            }
        }
        false
    }

    /// Run inference and build the plain-language recommendation shown in the
    /// UI. `state` is always decoded from the masked observation.
    pub fn recommend(
        &self,
        input: &PolicyInput,
        model_id: &str,
        model_display_name: &str,
    ) -> Result<Recommendation> {
        validate_input(input)?;
        let t0 = std::time::Instant::now();
        let state = decode_state(input);
        let guard = self.reorder_guard.lock().ok().and_then(|g| g.clone());
        let mut out = self.predict(input)?;
        let mut picks: Vec<i32> = out.picks_clean();
        let mut action = decode_action(out.action, &picks, &state)?;
        if Self::should_suppress_reorder(&action, input, &state, guard.as_ref()) {
            // Suppress a no-op reorder, a reorder when joker order cannot
            // matter, or an immediate swap-back after the user followed our
            // last reorder. Ask for the next-best action once with that action
            // masked; if no other action is legal, keep the result.
            let mut masked = input.clone();
            if let Some(bit) = masked.mask.get_mut(out.action) {
                *bit = 0;
            }
            if masked.mask.iter().any(|&m| m != 0)
                && let Ok(next) = self.predict(&masked)
            {
                out = next;
                picks = out.picks_clean();
                action = decode_action(out.action, &picks, &state)?;
            }
        }
        if action.action == "REORDER_JOKERS" {
            let before = Self::joker_order_key(&state.jokers);
            let after = Self::reorder_target_order(&action, &state);
            if !after.is_empty()
                && after != before
                && let Ok(mut guard) = self.reorder_guard.lock()
            {
                *guard = Some(ReorderGuard {
                    board_key: Self::board_key(&state),
                    before,
                    after,
                });
            }
        }
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let mut state = state;
        state.highlighted = picks.iter().map(|&p| p.max(0) as usize).collect();
        Ok(Recommendation {
            action_index: out.action,
            action,
            confidence: out.action_prob,
            value: out.value,
            state,
            model_id: model_id.to_string(),
            model_display_name: model_display_name.to_string(),
            inference_ms: ms,
            illegal: false,
        })
    }
}

impl InferenceEngine for CandleEngine {
    fn predict(&self, input: &PolicyInput) -> Result<PolicyOutput> {
        self.policy.predict(input)
    }
}

/// Validate the static action/selection schema against this client's decoder.
/// A mismatch means the model/input contract is not action-schema v1.
pub fn validate_action_schema() -> Result<()> {
    use std::collections::HashSet;
    use std::sync::OnceLock;

    static ERROR: OnceLock<Option<String>> = OnceLock::new();
    let msg = ERROR.get_or_init(|| {
        let names = action_names();
        let verbs = sel_verbs();
        if names.len() != N_ACTIONS || N_ACTIONS != sim::balatro::N_ACTIONS {
            return Some(format!(
                "action schema mismatch: client has {} actions, simulator has {}",
                names.len(),
                sim::balatro::N_ACTIONS
            ));
        }
        if verbs.len() != N_SEL_VERBS || N_SEL_VERBS != sim::balatro::N_SEL_VERBS {
            return Some(format!(
                "selection schema mismatch: client has {} verbs, simulator has {}",
                verbs.len(),
                sim::balatro::N_SEL_VERBS
            ));
        }
        let unique: HashSet<&String> = names.iter().collect();
        if unique.len() != names.len() {
            return Some("action schema has duplicate action names".into());
        }
        for verb in &verbs {
            if !names.contains(verb) {
                return Some(format!(
                    "selection verb {verb:?} is missing from the action table"
                ));
            }
        }
        for (index, expected) in [
            (sim::balatro::ACT_PLAY, "PLAY"),
            (sim::balatro::ACT_DISCARD, "DISCARD"),
            (sim::balatro::ACT_SELECT_BLIND, "SELECT_BLIND"),
            (sim::balatro::ACT_SKIP_PACK, "SKIP_PACK"),
            (sim::balatro::ACT_REORDER_JOKERS, "REORDER_JOKERS"),
            (sim::balatro::ACT_PLAY_HAND, "PLAY_FLUSH_FIVE"),
        ] {
            if names.get(index).map(String::as_str) != Some(expected) {
                return Some(format!(
                    "action index {index} is {:?}, expected {expected:?}",
                    names.get(index).map(String::as_str)
                ));
            }
        }
        if OBS_LEN != sim::balatro::OBS_SIZE
            || SEL_LEN != sim::balatro::SEL_F
            || SPEC_LEN != sim::balatro::N_SEL_VERBS * 3
        {
            return Some(
                "observation/selection schema constants disagree with the simulator".into(),
            );
        }
        None
    });
    match msg {
        Some(e) => Err(Error::Inference(e.clone())),
        None => Ok(()),
    }
}

/// Validate an input at the inference boundary: observation/selection/schema
/// sizes, action mask values and selection specs. Fail closed; never pad,
/// truncate or guess.
pub fn validate_input(input: &PolicyInput) -> Result<()> {
    validate_action_schema()?;
    if input.obs.len() != OBS_LEN {
        return Err(Error::Inference(format!(
            "observation has {} floats, expected {OBS_LEN}",
            input.obs.len()
        )));
    }
    if input.sel.len() != SEL_LEN {
        return Err(Error::Inference(format!(
            "selection has {} floats, expected {SEL_LEN}",
            input.sel.len()
        )));
    }
    if input.mask.len() != N_ACTIONS {
        return Err(Error::Inference(format!(
            "mask has {} entries, expected {N_ACTIONS}",
            input.mask.len()
        )));
    }
    if input.specs.len() != SPEC_LEN {
        return Err(Error::Inference(format!(
            "specs has {} entries, expected {SPEC_LEN}",
            input.specs.len()
        )));
    }
    if input.hctx.len() != sim::balatro::HS_CTX {
        return Err(Error::Inference(format!(
            "hctx has {} entries, expected {}",
            input.hctx.len(),
            sim::balatro::HS_CTX
        )));
    }
    if input
        .obs
        .iter()
        .chain(input.sel.iter())
        .any(|v| !v.is_finite())
    {
        return Err(Error::Inference(
            "observation or selection contains a non-finite value".into(),
        ));
    }
    if let Some((i, v)) = input.mask.iter().enumerate().find(|(_, m)| **m > 1) {
        return Err(Error::Inference(format!(
            "action mask entry {i} has invalid value {v} (expected 0 or 1)"
        )));
    }
    if !input.mask.iter().any(|&m| m != 0) {
        return Err(Error::Inference("action mask has no legal actions".into()));
    }
    for v in 0..N_SEL_VERBS {
        let lo = input.specs[v * 3];
        let hi = input.specs[v * 3 + 1];
        let elig = input.specs[v * 3 + 2];
        if lo < 0 || hi < -1 {
            return Err(Error::Inference(format!(
                "selection spec {v} has invalid bounds ({lo}, {hi})"
            )));
        }
        if hi == -1 {
            if lo != 0 || elig != 0 {
                return Err(Error::Inference(format!(
                    "selection spec {v} is unavailable but has non-empty picks/eligibility"
                )));
            }
        } else if lo > hi || hi > 5 {
            return Err(Error::Inference(format!(
                "selection spec {v} has invalid bounds ({lo}, {hi})"
            )));
        } else if elig < 0 {
            return Err(Error::Inference(format!(
                "selection spec {v} has an invalid eligible mask {elig}"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reorder(order: Vec<(usize, &str)>) -> FriendlyAction {
        FriendlyAction {
            action: "REORDER_JOKERS".into(),
            picks: vec![],
            picked: vec![],
            label: "Reorder jokers".into(),
            action_type: "other".into(),
            pick_area: "jokers".into(),
            order: order
                .into_iter()
                .map(|(from, label)| super::super::decoder::OrderSlot {
                    from,
                    label: label.into(),
                })
                .collect(),
        }
    }

    fn synthetic_input() -> PolicyInput {
        let mut mask = vec![0u8; N_ACTIONS];
        mask[sim::balatro::ACT_SELECT_BLIND] = 1;
        PolicyInput {
            obs: vec![0.0; OBS_LEN],
            sel: vec![0.0; SEL_LEN],
            mask,
            specs: [0, -1, 0].repeat(N_SEL_VERBS),
            hctx: vec![0; sim::balatro::HS_CTX],
            reorder_may_matter: false,
        }
    }

    #[test]
    fn validates_input_schema_at_inference_boundary() {
        validate_action_schema().unwrap();
        validate_input(&synthetic_input()).unwrap();

        let mut bad = synthetic_input();
        bad.obs.pop();
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("observation")
        );

        let mut bad = synthetic_input();
        bad.sel.push(0.0);
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("selection")
        );

        let mut bad = synthetic_input();
        bad.mask.pop();
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("mask")
        );

        let mut bad = synthetic_input();
        bad.mask[sim::balatro::ACT_SELECT_BLIND] = 2;
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("invalid value")
        );

        let mut bad = synthetic_input();
        bad.mask.iter_mut().for_each(|m| *m = 0);
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("no legal actions")
        );

        let mut bad = synthetic_input();
        bad.specs.pop();
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("specs")
        );

        let mut bad = synthetic_input();
        bad.hctx.pop();
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("hctx")
        );

        let mut bad = synthetic_input();
        bad.specs[0] = 3;
        bad.specs[1] = 2;
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("invalid bounds")
        );

        let mut bad = synthetic_input();
        bad.specs[0] = 0;
        bad.specs[1] = 6;
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("invalid bounds")
        );

        let mut bad = synthetic_input();
        bad.obs[0] = f32::NAN;
        assert!(
            validate_input(&bad)
                .unwrap_err()
                .to_string()
                .contains("non-finite")
        );
    }

    fn joker_card(label: &str) -> Card {
        Card {
            kind: "card".into(),
            center: "j_test".into(),
            label: label.into(),
            face_down: false,
            debuff: false,
            edition: String::new(),
            seal: String::new(),
            eternal: false,
            perishable: 0,
            rental: false,
            cost: 0.0,
            sell: 0.0,
            rank: None,
            suit: None,
            enhancement: None,
            slot: None,
            detail: None,
        }
    }

    #[test]
    fn suppresses_meaningless_noop_and_pingpong_reorders() {
        let mut input = synthetic_input();
        let mut state = decode_state(&input);
        state.jokers = vec![joker_card("A"), joker_card("B")];
        let swap = reorder(vec![(2, "B"), (1, "A")]);
        let noop = reorder(vec![(1, "A"), (2, "B")]);

        // reorder_may_matter=false suppresses even a real order change.
        input.reorder_may_matter = false;
        assert!(CandleEngine::should_suppress_reorder(
            &swap, &input, &state, None
        ));
        input.reorder_may_matter = true;
        assert!(!CandleEngine::should_suppress_reorder(
            &swap, &input, &state, None
        ));
        // No-op reorder is always suppressed.
        assert!(CandleEngine::should_suppress_reorder(
            &noop, &input, &state, None
        ));

        // Ping-pong: after following A,B -> B,A, suppress an immediate swap
        // back while the board is otherwise unchanged.
        let mut after_state = state.clone();
        after_state.jokers = vec![joker_card("B"), joker_card("A")];
        assert_eq!(
            CandleEngine::board_key(&state),
            CandleEngine::board_key(&after_state)
        );
        let guard = ReorderGuard {
            board_key: CandleEngine::board_key(&state),
            before: CandleEngine::joker_order_key(&state.jokers),
            after: CandleEngine::joker_order_key(&after_state.jokers),
        };
        let reverse = reorder(vec![(2, "A"), (1, "B")]);
        assert!(CandleEngine::should_suppress_reorder(
            &reverse,
            &input,
            &after_state,
            Some(&guard)
        ));
        let mut changed = after_state.clone();
        changed.dollars += 1;
        assert!(!CandleEngine::should_suppress_reorder(
            &reverse,
            &input,
            &changed,
            Some(&guard)
        ));
    }

    #[test]
    fn detects_noop_joker_reorder() {
        assert!(CandleEngine::is_noop_reorder(&reorder(vec![
            (1, "A"),
            (2, "B"),
            (3, "C")
        ])));
        assert!(!CandleEngine::is_noop_reorder(&reorder(vec![
            (2, "B"),
            (1, "A"),
            (3, "C")
        ])));
        let mut other = reorder(vec![(1, "A"), (2, "B")]);
        other.action = "PLAY".into();
        assert!(!CandleEngine::is_noop_reorder(&other));
    }
}
