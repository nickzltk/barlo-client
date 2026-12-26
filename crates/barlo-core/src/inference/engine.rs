//! The inference boundary. The UI talks only to an `InferenceEngine`, so the
//! `candle` policy can be swapped for another backend (e.g. a bundled Python
//! sidecar) without touching the app layer.

use serde::{Deserialize, Serialize};

use super::actions::{N_ACTIONS, N_SEL_VERBS, action_names, is_reorder, sel_verbs};
use super::decoder::{FriendlyAction, StateSummary, decode_action, decode_state};
use super::entity::{EntityConfig, EntityInput, EntityPolicy, decode_entity_action};
use super::observe::{OBS_LEN, PolicyInput, SEL_LEN};
use super::policy::{Policy, PolicyOutput};
use crate::autoplay::ReorderMemory;
use crate::compat::ModelManifest;
use crate::{Error, Result};

/// The best action that is not a reorder, shown alongside a meaningful
/// reorder recommendation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AlternateAction {
    pub action_index: usize,
    pub action: FriendlyAction,
    pub confidence: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f32>,
}

/// A model's recommendation for one observed decision point.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EntityActionInfo {
    pub play: crate::autoplay::PlayAction,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recommendation {
    pub action_index: usize,
    pub action: FriendlyAction,
    pub confidence: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f32>,
    pub state: StateSummary,
    pub model_id: String,
    pub model_display_name: String,
    pub inference_ms: f64,
    pub illegal: bool,
    /// Best action that is not a reorder, when the primary action is a
    /// meaningful `REORDER_JOKERS` or `REORDER_HAND`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternate_action: Option<AlternateAction>,
    /// Validated executable action for factored/entity policy families.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_action: Option<EntityActionInfo>,
}

pub trait InferenceEngine: Send + Sync {
    fn predict(&self, input: &PolicyInput) -> Result<PolicyOutput>;
}

/// The CPU `candle` implementation, dispatching by manifest architecture.
enum EngineKind {
    Flat(Box<Policy>),
    Entity(Box<EntityPolicy>),
}

pub struct CandleEngine {
    kind: EngineKind,
}

impl CandleEngine {
    pub fn load(model_dir: &std::path::Path) -> Result<Self> {
        let manifest_bytes = std::fs::read(model_dir.join("model.json"))?;
        let manifest = ModelManifest::parse_bytes(&manifest_bytes)?;
        let kind = if manifest.arch.id == crate::compat::ARCH_ENTITY_ID {
            EngineKind::Entity(Box::new(EntityPolicy::load(model_dir)?))
        } else {
            EngineKind::Flat(Box::new(Policy::load(model_dir)?))
        };
        Ok(Self { kind })
    }

    pub fn is_entity(&self) -> bool {
        matches!(self.kind, EngineKind::Entity(_))
    }

    pub fn entity_config(&self) -> Option<&EntityConfig> {
        match &self.kind {
            EngineKind::Entity(p) => Some(p.config()),
            EngineKind::Flat(_) => None,
        }
    }

    pub fn policy(&self) -> &Policy {
        match &self.kind {
            EngineKind::Flat(p) => p.as_ref(),
            EngineKind::Entity(_) => panic!("entity model has no flat policy"),
        }
    }

    pub fn predict_entity(&self, input: &EntityInput) -> Result<super::entity::EntityOutput> {
        match &self.kind {
            EngineKind::Entity(p) => p.predict(input),
            EngineKind::Flat(_) => Err(Error::Inference(
                "selected model is not an entity-policy model".into(),
            )),
        }
    }

    /// Run an entity-policy model and produce the same UI recommendation shape
    /// as the flat-policy path.
    pub fn recommend_entity(
        &self,
        input: &EntityInput,
        summary: &StateSummary,
        model_id: &str,
        model_display_name: &str,
        memory: Option<&mut ReorderMemory>,
    ) -> Result<Recommendation> {
        let EngineKind::Entity(policy) = &self.kind else {
            return Err(Error::Inference(
                "selected model is not an entity-policy model".into(),
            ));
        };
        let mut memory = memory;
        if let Some(mem) = memory.as_deref_mut() {
            mem.observe(summary);
        }
        let current_joker_order = summary
            .jokers
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>()
            .join(">");
        let t0 = std::time::Instant::now();
        let mut blocked = vec![false; input.ops.len()];
        let mut chosen: Option<(
            super::entity::EntityOutput,
            FriendlyAction,
            crate::autoplay::PlayAction,
        )> = None;
        for _ in 0..7 {
            let out = policy.predict_masked(input, Some(&blocked))?;
            let (action, play) = decode_entity_action(input, out.action, &out, summary)?;
            let noop_sort = match &play {
                crate::autoplay::PlayAction::SortHand {
                    by: crate::autoplay::HandSortBy::Rank,
                } => super::entity::sort_is_noop(input, sim::card::HandSort::Rank),
                crate::autoplay::PlayAction::SortHand {
                    by: crate::autoplay::HandSortBy::Suit,
                } => super::entity::sort_is_noop(input, sim::card::HandSort::Suit),
                _ => false,
            };
            let joker_order_loop = matches!(
                play,
                crate::autoplay::PlayAction::MoveJoker { .. }
                    | crate::autoplay::PlayAction::ReorderJokers { .. }
            ) && !action.order.is_empty()
                && {
                    let target = action
                        .order
                        .iter()
                        .map(|slot| slot.label.as_str())
                        .collect::<Vec<_>>()
                        .join(">");
                    target == current_joker_order
                        || memory
                            .as_deref()
                            .is_some_and(|mem| mem.is_seen_order_labels(&action))
                };
            if (noop_sort || joker_order_loop) && blocked.get(out.action).copied() == Some(false) {
                blocked[out.action] = true;
                continue;
            }
            chosen = Some((out, action, play));
            break;
        }
        let (out, action, play) = chosen.ok_or_else(|| {
            Error::Inference("entity model only offered looping reorder actions".into())
        })?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let mut state = summary.clone();
        state.highlighted = action
            .picks
            .iter()
            .filter(|&&p| p >= 0)
            .map(|&p| p as usize)
            .collect();
        Ok(Recommendation {
            action_index: out.action,
            action,
            confidence: out.action_prob,
            value: Some(out.value),
            state,
            model_id: model_id.to_string(),
            model_display_name: model_display_name.to_string(),
            inference_ms: ms,
            illegal: false,
            alternate_action: None,
            entity_action: Some(EntityActionInfo { play }),
        })
    }

    /// A reorder that leaves the jokers or the hand in their current order.
    fn is_noop_reorder(action: &FriendlyAction) -> bool {
        is_reorder(&action.action)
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
        validate_input(input)?;
        let t0 = std::time::Instant::now();
        let EngineKind::Flat(policy) = &self.kind else {
            return Err(Error::Inference(
                "entity-policy model requires EntityInput".into(),
            ));
        };
        let state = decode_state(input);
        let mut input = input.for_schema(policy.schema())?;
        let decide = |input: &PolicyInput| -> Result<(PolicyOutput, Vec<i32>, FriendlyAction)> {
            let out = policy.predict(input)?;
            let picks = out.picks_clean();
            let action = decode_action(out.action, &picks, &state)?;
            Ok((out, picks, action))
        };
        let (mut out, mut picks, mut action) = decide(&input)?;
        // Never show a reorder into the current order: take the best action
        // without it.
        while Self::is_noop_reorder(&action) {
            input.mask[out.action] = 0;
            if input.mask.iter().all(|&m| m == 0) {
                break;
            }
            (out, picks, action) = decide(&input)?;
        }
        let mut alternate_action = None;
        if is_reorder(&action.action) && !Self::is_noop_reorder(&action) {
            for (bit, name) in input.mask.iter_mut().zip(policy.action_names()) {
                if is_reorder(name) {
                    *bit = 0;
                }
            }
            if input.mask.iter().any(|&m| m != 0) {
                let (next, _, next_action) = decide(&input)?;
                alternate_action = Some(AlternateAction {
                    action_index: next.action,
                    action: next_action,
                    confidence: next.action_prob,
                    value: Some(next.value),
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
            value: Some(out.value),
            state,
            model_id: model_id.to_string(),
            model_display_name: model_display_name.to_string(),
            inference_ms: ms,
            illegal: false,
            alternate_action,
            entity_action: None,
        })
    }
}

impl InferenceEngine for CandleEngine {
    fn predict(&self, input: &PolicyInput) -> Result<PolicyOutput> {
        match &self.kind {
            EngineKind::Flat(policy) => policy.predict(&input.for_schema(policy.schema())?),
            EngineKind::Entity(_) => Err(Error::Inference(
                "entity-policy model requires EntityInput".into(),
            )),
        }
    }
}

/// Validate this client's newest action schema against the simulator.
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
            (sim::balatro::ACT_REORDER_HAND, "REORDER_HAND"),
        ] {
            if names.get(index).map(String::as_str) != Some(expected) {
                return Some(format!(
                    "action index {index} is {:?}, expected {expected:?}",
                    names.get(index).map(String::as_str)
                ));
            }
        }
        if OBS_LEN != sim::balatro::OBS_SIZE || SEL_LEN != sim::balatro::SEL_F {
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
    let schema = input.schema()?;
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
    for v in 0..schema.n_sel_verbs() {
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
            label: "Reorder jokers to".into(),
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
