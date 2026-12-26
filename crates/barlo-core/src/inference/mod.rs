//! Game-state observation, policy inference and friendly decoding.

pub mod actions;
pub mod decoder;
pub mod engine;
pub mod entity;
pub mod hand_select;
pub mod ids;
pub mod observe;
pub mod policy;

pub use actions::{ActionSchema, action_names, hand_names, sel_verbs};
pub use decoder::{
    Card, FriendlyAction, OrderSlot, StateSummary, apply_identifiable_face_down_jokers,
    decode_action, decode_state,
};
pub use engine::{
    AlternateAction, CandleEngine, EntityActionInfo, InferenceEngine, Recommendation,
};
pub use entity::{EntityConfig, EntityInput, EntityOutput, EntityPolicy, decode_entity_action};
pub use observe::{
    PolicyInput, decision_fingerprint, eval_config, group, groups, is_forced, live_config,
    observation_from_dump, observation_from_dump_with_config, observation_from_game,
    observation_from_game_with_config,
};
pub use policy::{ModelConfig, Policy, PolicyOutput};
