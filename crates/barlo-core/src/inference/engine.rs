//! The inference boundary. The UI talks only to an `InferenceEngine`, so the
//! `candle` policy can be swapped for another backend (e.g. a bundled Python
//! sidecar) without touching the app layer.

use serde::{Deserialize, Serialize};

use super::decoder::{FriendlyAction, StateSummary, decode_action, decode_state};
use super::observe::PolicyInput;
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

/// The CPU `candle` implementation.
pub struct CandleEngine {
    policy: Policy,
}

impl CandleEngine {
    pub fn load(model_dir: &std::path::Path) -> Result<Self> {
        Ok(Self {
            policy: Policy::load(model_dir)?,
        })
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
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

    /// Run inference and build the plain-language recommendation shown in the
    /// UI. `state` is always decoded from the masked observation.
    pub fn recommend(
        &self,
        input: &PolicyInput,
        model_id: &str,
        model_display_name: &str,
    ) -> Result<Recommendation> {
        let t0 = std::time::Instant::now();
        let mut out = self.predict(input)?;
        let state = decode_state(input);
        let mut picks: Vec<i32> = out.picks_clean();
        let mut action = decode_action(out.action, &picks, &state);
        if Self::is_noop_reorder(&action) {
            // The model picked REORDER_JOKERS but the resulting order is the
            // current one. Skip that no-op and ask for its next-best action,
            // as if the reorder had been taken (the sim masks reorder until
            // the next action). If no other action is legal, keep the result.
            let mut masked = input.clone();
            if let Some(bit) = masked.mask.get_mut(out.action) {
                *bit = 0;
            }
            if masked.mask.iter().any(|&m| m != 0)
                && let Ok(next) = self.predict(&masked)
            {
                out = next;
                picks = out.picks_clean();
                action = decode_action(out.action, &picks, &state);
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

/// Validate that an input has the expected dimensions before loading a large
/// model or panicking inside the policy.
pub fn validate_input(input: &PolicyInput) -> Result<()> {
    if input.obs.len() != sim::balatro::OBS_SIZE {
        return Err(Error::Inference(format!(
            "observation has {} floats, expected {}",
            input.obs.len(),
            sim::balatro::OBS_SIZE
        )));
    }
    if input.sel.len() != sim::balatro::SEL_F {
        return Err(Error::Inference(format!(
            "selection has {} floats, expected {}",
            input.sel.len(),
            sim::balatro::SEL_F
        )));
    }
    if input.mask.len() != sim::balatro::N_ACTIONS {
        return Err(Error::Inference(format!(
            "mask has {} entries, expected {}",
            input.mask.len(),
            sim::balatro::N_ACTIONS
        )));
    }
    if input.specs.len() != sim::balatro::N_SEL_VERBS * 3 {
        return Err(Error::Inference(format!(
            "specs has {} entries, expected {}",
            input.specs.len(),
            sim::balatro::N_SEL_VERBS * 3
        )));
    }
    if input.hctx.len() != sim::balatro::HS_CTX {
        return Err(Error::Inference(format!(
            "hctx has {} entries, expected {}",
            input.hctx.len(),
            sim::balatro::HS_CTX
        )));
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
