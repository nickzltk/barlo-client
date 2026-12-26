//! Model/client compatibility contract parsing and validation.
//!
//! Canonical cross-repo protocol: `barlo/CONTRACTS.md` §Model/client
//! compatibility protocol. A client must fail closed before loading or running
//! a model whose contract it does not fully understand.
//!
//! Manifests and registry entries declare their full contract in a `contract`
//! block (`arch`, `runtime`, `obs_schema`, `action_schema`, `env_schema`,
//! `sim_commit`, `state`, features). The `format` is the gate that older
//! clients check, so it fixes the schemas/architecture a contract may have; a
//! format after v1 needs the block. v1 manifests published before the block
//! existed are accepted as the explicit **legacy v1 baseline** only when they
//! have no contract field at all and pass the v1 format/arch/config/tensor
//! checks.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::inference::ActionSchema;
use crate::models::registry::version_at_least;
use crate::{CLIENT_VERSION, Error, Result};

/// Artifact packaging formats this client runs, each with its fixed contract
/// (action/environment schema, architecture version and runtime).
pub const FORMAT_V1: &str = "barlo-safetensors-v1";
pub const FORMAT_V2: &str = "barlo-safetensors-v2";
pub const FORMAT_V3: &str = "barlo-safetensors-v3";
pub const FORMAT_V4: &str = "barlo-safetensors-v4";

pub const OBS_SCHEMA_ENTITY: &str = "barlo-obs-entity-v1";
pub const ACTION_SCHEMA_FACTORED: &str = "barlo-actions-factored-v1";
pub const ENV_SCHEMA_ENTITY: &str = "barlo-env-entity-v1";
pub const ARCH_ENTITY_ID: &str = "entity-policy";
pub const RUNTIME_ENTITY: &str = "candle-entity-v1";

#[derive(Clone, Copy, Debug)]
pub struct FormatSpec {
    pub format: &'static str,
    pub action: ActionSchema,
    pub env: &'static str,
    pub arch_version: &'static str,
    pub runtime: &'static str,
    pub value_head: bool,
    pub contract_obs: &'static str,
    pub contract_action: &'static str,
    pub contract_env: &'static str,
    pub contract_sim_commit: &'static str,
    pub contract_arch_id: &'static str,
    pub contract_arch_version: u64,
}

pub const SUPPORTED_FORMATS: [FormatSpec; 4] = [
    FormatSpec {
        format: FORMAT_V1,
        action: ActionSchema::V1,
        env: "v1",
        arch_version: "v1",
        runtime: "candle-policy-v1",
        value_head: false,
        contract_obs: "barlo-obs-v1",
        contract_action: "barlo-actions-v1",
        contract_env: "barlo-env-v1",
        contract_sim_commit: SUPPORTED_SIM_COMMIT,
        contract_arch_id: "policy",
        contract_arch_version: 1,
    },
    FormatSpec {
        format: FORMAT_V2,
        action: ActionSchema::V1,
        env: "v1",
        arch_version: "v2",
        runtime: "candle-policy-v2",
        value_head: true,
        contract_obs: "barlo-obs-v1",
        contract_action: "barlo-actions-v1",
        contract_env: "barlo-env-v1",
        contract_sim_commit: SUPPORTED_SIM_COMMIT,
        contract_arch_id: "policy",
        contract_arch_version: 2,
    },
    FormatSpec {
        format: FORMAT_V3,
        action: ActionSchema::V2,
        env: "v2",
        arch_version: "v1",
        runtime: "candle-policy-v1",
        value_head: false,
        contract_obs: "barlo-obs-v1",
        contract_action: "barlo-actions-v2",
        contract_env: "barlo-env-v2",
        contract_sim_commit: SUPPORTED_SIM_COMMIT,
        contract_arch_id: "policy",
        contract_arch_version: 1,
    },
    FormatSpec {
        format: FORMAT_V4,
        action: ActionSchema::V1,
        env: "entity-v1",
        arch_version: "v1",
        runtime: RUNTIME_ENTITY,
        value_head: false,
        contract_obs: OBS_SCHEMA_ENTITY,
        contract_action: ACTION_SCHEMA_FACTORED,
        contract_env: ENV_SCHEMA_ENTITY,
        contract_sim_commit: SUPPORTED_SIM_COMMIT,
        contract_arch_id: ARCH_ENTITY_ID,
        contract_arch_version: 1,
    },
];

/// Only transformer family this client implements (contract C3).
pub const SUPPORTED_ARCH_ID: &str = "policy";
pub const SUPPORTED_ARCH_VERSION_V1: &str = "v1";
pub const SUPPORTED_ARCH_VERSION_V2: &str = "v2";
pub const SUPPORTED_ARCH_VERSIONS: &[&str] =
    &[SUPPORTED_ARCH_VERSION_V1, SUPPORTED_ARCH_VERSION_V2];
pub const SUPPORTED_ARCH_IDS: &[&str] = &["policy", ARCH_ENTITY_ID];
/// Observation contract version (C1), and the action / environment versions
/// (C2, C5) of a v1 manifest that spells them out without a `contract` block.
pub const SUPPORTED_OBS_SCHEMA: &str = "v1";
pub const SUPPORTED_ACTION_SCHEMA: &str = "v1";
pub const SUPPORTED_ENV_SCHEMA: &str = "v1";
pub const SUPPORTED_ACTION_SCHEMAS: &[&str] = &["v1", "v2"];
pub const SUPPORTED_ENV_SCHEMAS: &[&str] = &["v1", "v2"];
pub const SUPPORTED_RUNTIMES: &[&str] = &["candle-policy-v1", "candle-policy-v2", RUNTIME_ENTITY];
pub const SUPPORTED_SIM_COMMIT: &str = "4475dadcdebca50653143f1a6d8185f82c69ddc3";
/// Required features this client implements. Empty for the current baseline.
pub const SUPPORTED_REQUIRED_FEATURES: &[&str] = &[];
/// State contract supported by this client (stateless).
pub const SUPPORTED_STATE: &str = "stateless";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchContract {
    pub id: String,
    pub version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TensorSpec {
    pub shape: Vec<usize>,
    pub dtype: String,
}

#[derive(Clone, Debug)]
pub struct ModelManifest {
    pub format: String,
    pub arch: ArchContract,
    pub runtime: String,
    pub obs_schema: String,
    pub action_schema: String,
    pub env_schema: String,
    pub sim_commit: Option<String>,
    pub state: String,
    pub required_features: Vec<String>,
    pub optional_features: Vec<String>,
    pub config: Value,
    pub tensors: BTreeMap<String, TensorSpec>,
    pub legacy_v1: bool,
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::Model(format!("invalid model manifest: {}", msg.into()))
}

fn unsupported(msg: impl Into<String>) -> Error {
    Error::Model(format!(
        "unsupported model: {} — update Barlo Client",
        msg.into()
    ))
}

fn require_str<'a>(obj: &'a serde_json::Map<String, Value>, key: &str) -> Result<&'a str> {
    obj.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| invalid(format!("missing or empty string field `{key}`")))
}

pub fn supported_format(format: &str) -> Result<&'static FormatSpec> {
    SUPPORTED_FORMATS
        .iter()
        .find(|s| s.format == format)
        .ok_or_else(|| {
            let names: Vec<&str> = SUPPORTED_FORMATS.iter().map(|s| s.format).collect();
            unsupported(format!(
                "artifact format {format:?} is not supported (supported: {})",
                names.join(", ")
            ))
        })
}

/// Validate the `contract` block of a manifest or registry entry of format
/// `format` and return its optional features. Every field is required, no
/// other is allowed, and every value must match what this client implements.
pub fn validate_contract_block(format: &str, contract: &Value) -> Result<Vec<String>> {
    let spec = supported_format(format)?;
    let Some(obj) = contract.as_object() else {
        return Err(invalid("`contract` must be an object"));
    };
    let expected = [
        ("obs_schema", json!(spec.contract_obs)),
        ("action_schema", json!(spec.contract_action)),
        ("env_schema", json!(spec.contract_env)),
        ("sim_commit", json!(spec.contract_sim_commit)),
        (
            "arch",
            json!({"id": spec.contract_arch_id, "version": spec.contract_arch_version}),
        ),
        ("runtime", json!(spec.runtime)),
        ("state", json!({"kind": SUPPORTED_STATE})),
    ];
    for (field, supported) in &expected {
        let value = obj
            .get(*field)
            .ok_or_else(|| invalid(format!("missing field `contract.{field}`")))?;
        if value != supported {
            return Err(unsupported(format!(
                "contract {field} {value} is not supported for format {format} (supported: {supported})"
            )));
        }
    }
    let features = ["required_features", "optional_features"];
    if let Some(key) = obj
        .keys()
        .find(|k| !features.contains(&k.as_str()) && !expected.iter().any(|(f, _)| f == k))
    {
        return Err(unsupported(format!("unknown contract field {key:?}")));
    }
    for feature in parse_features(obj, "required_features", true)? {
        if !SUPPORTED_REQUIRED_FEATURES.contains(&feature.as_str()) {
            return Err(unsupported(format!(
                "required feature {feature:?} is not supported by this client"
            )));
        }
    }
    parse_features(obj, "optional_features", true)
}

fn normalize_version(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "1.0" | "v1" | "v1.0" => Some(SUPPORTED_ARCH_VERSION_V1),
        "2" | "2.0" | "v2" | "v2.0" => Some(SUPPORTED_ARCH_VERSION_V2),
        _ => None,
    }
}

fn normalize_obs_schema(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "v1" | "barlo-obs-v1" => Some("v1"),
        "barlo-obs-entity-v1" => Some("entity-v1"),
        _ => None,
    }
}

fn normalize_action_schema(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "v1" | "barlo-action-v1" | "barlo-actions-v1" => Some("v1"),
        "2" | "v2" | "barlo-action-v2" | "barlo-actions-v2" => Some("v2"),
        "barlo-actions-factored-v1" => Some("factored-v1"),
        _ => None,
    }
}

fn normalize_env_schema(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "v1" | "barlo-env-v1" => Some("v1"),
        "2" | "v2" | "barlo-env-v2" => Some("v2"),
        "barlo-env-entity-v1" => Some("entity-v1"),
        _ => None,
    }
}

fn normalize_runtime(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "candle" | "barlo-candle-v1" | "candle-policy-v1" => Some("candle-policy-v1"),
        "candle-policy-v2" => Some("candle-policy-v2"),
        "candle-entity-v1" => Some(RUNTIME_ENTITY),
        _ => None,
    }
}

fn runtime_for_arch(arch: &ArchContract) -> &'static str {
    if arch.id == ARCH_ENTITY_ID {
        RUNTIME_ENTITY
    } else if arch.version == SUPPORTED_ARCH_VERSION_V2 {
        "candle-policy-v2"
    } else {
        "candle-policy-v1"
    }
}

fn parse_arch_value(arch: &Value) -> Result<ArchContract> {
    let Some(arch) = arch.as_object() else {
        return Err(invalid("`arch` must be an object with `id` and `version`"));
    };
    let id = require_str(arch, "id")?.to_string();
    let raw_version = match arch.get("version") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => return Err(invalid("`arch.version` must be a string or integer")),
    };
    let Some(version) = normalize_version(&raw_version) else {
        return Err(unsupported(format!(
            "architecture {} version {:?} is not supported (supported: {SUPPORTED_ARCH_IDS:?} v1/v2)",
            id, raw_version
        )));
    };
    if !SUPPORTED_ARCH_IDS.contains(&id.as_str())
        || (id == "policy" && !SUPPORTED_ARCH_VERSIONS.contains(&version))
        || (id == ARCH_ENTITY_ID && version != SUPPORTED_ARCH_VERSION_V1)
    {
        return Err(unsupported(format!(
            "architecture {id} {version} is not supported (supported: {SUPPORTED_ARCH_IDS:?} v1/v2)"
        )));
    }
    Ok(ArchContract {
        id: id.to_string(),
        version: version.to_string(),
    })
}

fn parse_arch(obj: &serde_json::Map<String, Value>) -> Result<ArchContract> {
    let Some(arch) = obj.get("arch") else {
        return Err(invalid("new-style manifest requires an `arch` object"));
    };
    parse_arch_value(arch)
}

fn parse_state_value(state: &Value) -> Result<String> {
    let kind = match state {
        Value::String(s) => s.as_str(),
        Value::Object(m) => m
            .get("type")
            .or_else(|| m.get("kind"))
            .or_else(|| m.get("mode"))
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("`state` object needs a `type` or `kind` string"))?,
        _ => return Err(invalid("`state` must be a string or object")),
    };
    if matches!(
        kind.trim().to_ascii_lowercase().as_str(),
        "stateless" | "none"
    ) {
        Ok(SUPPORTED_STATE.to_string())
    } else {
        Err(unsupported(format!(
            "state contract {kind:?} is not supported (this client supports stateless models only)"
        )))
    }
}

fn parse_state(obj: &serde_json::Map<String, Value>) -> Result<String> {
    let Some(state) = obj.get("state") else {
        return Err(invalid("missing required field `state`"));
    };
    parse_state_value(state)
}

fn parse_features(
    obj: &serde_json::Map<String, Value>,
    key: &str,
    required: bool,
) -> Result<Vec<String>> {
    let Some(value) = obj.get(key) else {
        if required {
            return Err(invalid(format!("missing required field `{key}`")));
        }
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(invalid(format!("`{key}` must be an array of strings")));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(s) = item.as_str().filter(|s| !s.trim().is_empty()) else {
            return Err(invalid(format!("`{key}` must contain non-empty strings")));
        };
        out.push(s.to_string());
    }
    Ok(out)
}

fn validate_value_range(value: &Value, required: bool) -> Result<()> {
    if required && value.is_null() {
        return Err(invalid(
            "`config.value_range` is required when `value_bins` > 0",
        ));
    }
    let values: Option<Vec<f64>> = value
        .as_array()
        .and_then(|a| a.iter().map(Value::as_f64).collect());
    match values.as_deref() {
        Some([lo, hi]) if lo.is_finite() && hi.is_finite() && lo < hi => Ok(()),
        _ => Err(invalid(
            "`config.value_range` must be two finite numbers with low < high",
        )),
    }
}

fn validate_entity_config_json(obj: &serde_json::Map<String, Value>) -> Result<()> {
    for key in ["d_model", "layers", "heads"] {
        if obj.get(key).and_then(Value::as_u64).is_none_or(|n| n == 0) {
            return Err(invalid(format!(
                "`config.{key}` must be a positive integer"
            )));
        }
    }
    if let Some(v) = obj.get("ff_mult")
        && v.as_u64().is_none_or(|n| n == 0)
    {
        return Err(invalid("`config.ff_mult` must be a positive integer"));
    }
    let d = obj["d_model"].as_u64().unwrap_or(0);
    let h = obj["heads"].as_u64().unwrap_or(0);
    if h == 0 || !d.is_multiple_of(h) {
        return Err(invalid(format!(
            "`config.d_model` ({d}) must be divisible by `config.heads` ({h})"
        )));
    }
    if let Some(v) = obj.get("dropout")
        && v.as_f64().is_none_or(|x| !x.is_finite() || x < 0.0)
    {
        return Err(invalid("`config.dropout` must be a non-negative number"));
    }
    for key in [
        "allow_skip",
        "deck_tokens",
        "build_previews",
        "order_gain",
        "null_sorts",
    ] {
        if let Some(v) = obj.get(key)
            && !v.is_boolean()
        {
            return Err(invalid(format!("`config.{key}` must be a boolean")));
        }
    }
    if let Some(v) = obj.get("play_candidates")
        && v.as_u64().is_none_or(|n| n > 48)
    {
        return Err(invalid(
            "`config.play_candidates` must be an integer in 0..=48",
        ));
    }
    if let Some(v) = obj.get("max_rearranges")
        && v.as_u64().is_none_or(|n| n > 255)
    {
        return Err(invalid(
            "`config.max_rearranges` must be an integer in 0..=255",
        ));
    }
    Ok(())
}

fn validate_config_basic(config: &Value, arch: &ArchContract) -> Result<()> {
    let Some(obj) = config.as_object() else {
        return Err(invalid("`config` must be an object"));
    };
    if let Some(cfg_arch) = obj.get("arch") {
        let Some(cfg_arch) = cfg_arch.as_str() else {
            return Err(invalid("`config.arch` must be a string"));
        };
        if cfg_arch != arch.id {
            return Err(unsupported(format!(
                "config arch {cfg_arch:?} does not match manifest arch {:?}",
                arch.id
            )));
        }
    }
    if arch.id == ARCH_ENTITY_ID {
        return validate_entity_config_json(obj);
    }
    if obj.contains_key("d_model") {
        for key in ["d_model", "layers", "heads"] {
            if obj.get(key).and_then(Value::as_u64).is_none_or(|n| n == 0) {
                return Err(invalid(format!(
                    "`config.{key}` must be a positive integer"
                )));
            }
        }
        let d = obj.get("d_model").and_then(Value::as_u64).unwrap_or(0);
        let h = obj.get("heads").and_then(Value::as_u64).unwrap_or(0);
        if h == 0 || !d.is_multiple_of(h) {
            return Err(invalid(format!(
                "`config.d_model` ({d}) must be divisible by `config.heads` ({h})"
            )));
        }
    }
    if let Some(v) = obj.get("deck_emb")
        && v.as_bool() != Some(true)
    {
        return Err(unsupported(
            "deck_emb=false is not supported — update Barlo Client",
        ));
    }
    let value_bins = obj.get("value_bins").and_then(Value::as_i64).unwrap_or(0);
    if value_bins < 0 {
        return Err(invalid(
            "`config.value_bins` must be a non-negative integer",
        ));
    }
    if arch.version == SUPPORTED_ARCH_VERSION_V1 && value_bins != 0 {
        return Err(unsupported(format!(
            "value_bins={value_bins} requires policy v2 — update Barlo Client"
        )));
    }
    if let Some(range) = obj.get("value_range") {
        validate_value_range(range, value_bins > 0)?;
    } else if value_bins > 0 {
        validate_value_range(&Value::Null, true)?;
    }
    Ok(())
}

fn parse_tensors(obj: &serde_json::Map<String, Value>) -> Result<BTreeMap<String, TensorSpec>> {
    let Some(value) = obj.get("tensors") else {
        return Err(invalid("missing required field `tensors`"));
    };
    let Some(map) = value.as_object() else {
        return Err(invalid("`tensors` must be an object"));
    };
    if map.is_empty() {
        return Err(invalid("`tensors` must not be empty"));
    }
    let mut out = BTreeMap::new();
    for (name, spec) in map {
        let Some(spec_obj) = spec.as_object() else {
            return Err(invalid(format!("tensor `{name}` spec must be an object")));
        };
        let shape_arr = spec_obj
            .get("shape")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid(format!("tensor `{name}` is missing a `shape` array")))?;
        let mut shape = Vec::with_capacity(shape_arr.len());
        for dim in shape_arr {
            let Some(d) = dim.as_u64() else {
                return Err(invalid(format!(
                    "tensor `{name}` shape must contain non-negative integers"
                )));
            };
            shape.push(usize::try_from(d).map_err(|_| {
                invalid(format!("tensor `{name}` shape dimension {d} is too large"))
            })?);
        }
        let dtype = spec_obj
            .get("dtype")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("tensor `{name}` is missing `dtype`")))?;
        if !dtype.eq_ignore_ascii_case("float32") && !dtype.eq_ignore_ascii_case("f32") {
            return Err(unsupported(format!(
                "tensor `{name}` dtype {dtype:?} is not supported (only float32)"
            )));
        }
        out.insert(
            name.clone(),
            TensorSpec {
                shape,
                dtype: "float32".into(),
            },
        );
    }
    Ok(out)
}

fn parse_optional_min_client_version(
    obj: &serde_json::Map<String, Value>,
) -> Result<Option<String>> {
    let Some(value) = obj.get("min_client_version") else {
        return Ok(None);
    };
    let Some(min) = value.as_str().filter(|s| !s.trim().is_empty()) else {
        return Err(invalid(
            "`min_client_version` must be a non-empty version string",
        ));
    };
    if !version_at_least(CLIENT_VERSION, min) {
        return Err(unsupported(format!(
            "this model needs Barlo Client v{min} or newer (you have v{CLIENT_VERSION})"
        )));
    }
    Ok(Some(min.to_string()))
}

/// Validate legacy top-level compatibility metadata mirrored on a registry
/// entry (v1 entries only; new entries mirror the full `contract` block).
#[allow(clippy::too_many_arguments)]
pub fn validate_mirrored_contract(
    arch: Option<&Value>,
    runtime: Option<&str>,
    obs_schema: Option<&str>,
    action_schema: Option<&str>,
    env_schema: Option<&str>,
    sim_commit: Option<&str>,
    state: Option<&Value>,
    required_features: Option<&[String]>,
    optional_features: Option<&[String]>,
) -> Result<()> {
    let any = arch.is_some()
        || runtime.is_some()
        || obs_schema.is_some()
        || action_schema.is_some()
        || env_schema.is_some()
        || sim_commit.is_some()
        || state.is_some()
        || required_features.is_some()
        || optional_features.is_some();
    if !any {
        return Ok(());
    }
    let arch = parse_arch_value(arch.ok_or_else(|| invalid("missing mirrored `arch`"))?)?;
    let runtime = runtime.ok_or_else(|| invalid("missing mirrored `runtime`"))?;
    let Some(normalized_runtime) = normalize_runtime(runtime) else {
        return Err(unsupported(format!(
            "runtime {runtime:?} is not supported (supported: {SUPPORTED_RUNTIMES:?})"
        )));
    };
    if normalized_runtime != runtime_for_arch(&arch) {
        return Err(unsupported(format!(
            "runtime {runtime:?} does not match architecture {} {} — update Barlo Client",
            arch.id, arch.version
        )));
    }
    let obs = obs_schema.ok_or_else(|| invalid("missing mirrored `obs_schema`"))?;
    if normalize_obs_schema(obs).is_none() {
        return Err(unsupported(format!(
            "observation schema {obs:?} is not supported (supported: {SUPPORTED_OBS_SCHEMA})"
        )));
    }
    let action = action_schema.ok_or_else(|| invalid("missing mirrored `action_schema`"))?;
    if normalize_action_schema(action).is_none() {
        return Err(unsupported(format!(
            "action schema {action:?} is not supported (supported: {SUPPORTED_ACTION_SCHEMAS:?})"
        )));
    }
    let sim = sim_commit.ok_or_else(|| invalid("missing mirrored `sim_commit`"))?;
    if sim != SUPPORTED_SIM_COMMIT {
        return Err(unsupported(format!(
            "simulator commit {sim:?} is not supported (supported: {SUPPORTED_SIM_COMMIT})"
        )));
    }
    let env = env_schema.ok_or_else(|| invalid("missing mirrored `env_schema`"))?;
    if normalize_env_schema(env).is_none() {
        return Err(unsupported(format!(
            "environment schema {env:?} is not supported (supported: {SUPPORTED_ENV_SCHEMAS:?})"
        )));
    }
    let state = state.ok_or_else(|| invalid("missing mirrored `state`"))?;
    parse_state_value(state)?;
    let required =
        required_features.ok_or_else(|| invalid("missing mirrored `required_features`"))?;
    for feature in required {
        if feature.trim().is_empty() {
            return Err(invalid(
                "mirrored `required_features` contains an empty feature",
            ));
        }
        if !SUPPORTED_REQUIRED_FEATURES.contains(&feature.as_str()) {
            return Err(unsupported(format!(
                "required feature {feature:?} is not supported by this client"
            )));
        }
    }
    let optional =
        optional_features.ok_or_else(|| invalid("missing mirrored `optional_features`"))?;
    if optional.iter().any(|f| f.trim().is_empty()) {
        return Err(invalid(
            "mirrored `optional_features` contains an empty feature",
        ));
    }
    Ok(())
}

impl ModelManifest {
    pub fn validate_safetensors(&self, bytes: &[u8]) -> Result<()> {
        let st = safetensors::SafeTensors::deserialize(bytes)
            .map_err(|e| Error::Model(format!("invalid model.safetensors: {e}")))?;
        let actual: BTreeMap<String, (Vec<usize>, safetensors::Dtype)> = st
            .tensors()
            .into_iter()
            .map(|(name, view)| (name, (view.shape().to_vec(), view.dtype())))
            .collect();
        for (name, spec) in &self.tensors {
            let Some((shape, dtype)) = actual.get(name) else {
                return Err(Error::Model(format!(
                    "model.safetensors is missing tensor `{name}` declared in model.json"
                )));
            };
            if *dtype != safetensors::Dtype::F32 {
                return Err(Error::Model(format!(
                    "model.safetensors tensor `{name}` has dtype {dtype:?}, expected float32"
                )));
            }
            if shape != &spec.shape {
                return Err(Error::Model(format!(
                    "model.safetensors tensor `{name}` has shape {shape:?}, manifest declares {:?}",
                    spec.shape
                )));
            }
        }
        for name in actual.keys() {
            if !self.tensors.contains_key(name) {
                return Err(Error::Model(format!(
                    "model.safetensors has tensor `{name}` not declared in model.json"
                )));
            }
        }
        Ok(())
    }

    pub fn parse_bytes(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|e| invalid(format!("model.json is not valid JSON: {e}")))?;
        Self::parse_value(&value)
    }

    pub fn parse_value(value: &Value) -> Result<Self> {
        let Some(obj) = value.as_object() else {
            return Err(invalid("model.json must be a JSON object"));
        };
        let format = require_str(obj, "format")?.to_string();
        let spec = supported_format(&format)?;
        let new_markers = [
            "runtime",
            "obs_schema",
            "action_schema",
            "env_schema",
            "sim_commit",
            "state",
            "required_features",
            "optional_features",
        ];
        let has_new_marker = new_markers.iter().any(|k| obj.contains_key(*k))
            || obj.get("arch").is_some_and(Value::is_object);
        let config = obj
            .get("config")
            .cloned()
            .ok_or_else(|| invalid("missing required field `config`"))?;
        let tensors = parse_tensors(obj)?;
        let _ = parse_optional_min_client_version(obj)?;

        if let Some(contract) = obj.get("contract") {
            if has_new_marker {
                return Err(invalid(
                    "contract fields are declared both inside and outside `contract`",
                ));
            }
            let optional_features = validate_contract_block(&format, contract)?;
            let arch = ArchContract {
                id: spec.contract_arch_id.to_string(),
                version: spec.arch_version.to_string(),
            };
            if obj
                .get("arch")
                .is_some_and(|a| a.as_str() != Some(spec.contract_arch_id))
            {
                return Err(invalid("`arch` does not match `contract.arch`"));
            }
            validate_config_basic(&config, &arch)?;
            let is_entity = spec.contract_arch_id == ARCH_ENTITY_ID;
            return Ok(ModelManifest {
                format,
                arch,
                runtime: spec.runtime.to_string(),
                obs_schema: if is_entity {
                    spec.contract_obs.to_string()
                } else {
                    SUPPORTED_OBS_SCHEMA.to_string()
                },
                action_schema: if is_entity {
                    spec.contract_action.to_string()
                } else {
                    spec.action.name().to_string()
                },
                env_schema: if is_entity {
                    spec.contract_env.to_string()
                } else {
                    spec.env.to_string()
                },
                sim_commit: Some(spec.contract_sim_commit.to_string()),
                state: SUPPORTED_STATE.to_string(),
                required_features: Vec::new(),
                optional_features,
                config,
                tensors,
                legacy_v1: false,
            });
        }
        if format != FORMAT_V1 {
            return Err(invalid(format!(
                "format {format} requires a `contract` block"
            )));
        }
        if !has_new_marker {
            if let Some(arch) = obj.get("arch")
                && arch.as_str() != Some(SUPPORTED_ARCH_ID)
            {
                return Err(unsupported(format!(
                    "architecture {arch} is not supported (legacy v1 supports only {SUPPORTED_ARCH_ID:?})"
                )));
            }
            let arch = ArchContract {
                id: SUPPORTED_ARCH_ID.to_string(),
                version: SUPPORTED_ARCH_VERSION_V1.to_string(),
            };
            validate_config_basic(&config, &arch)?;
            return Ok(ModelManifest {
                format,
                arch,
                runtime: spec.runtime.to_string(),
                obs_schema: SUPPORTED_OBS_SCHEMA.to_string(),
                action_schema: SUPPORTED_ACTION_SCHEMA.to_string(),
                env_schema: SUPPORTED_ENV_SCHEMA.to_string(),
                sim_commit: Some(SUPPORTED_SIM_COMMIT.to_string()),
                state: SUPPORTED_STATE.to_string(),
                required_features: Vec::new(),
                optional_features: Vec::new(),
                config,
                tensors,
                legacy_v1: true,
            });
        }

        let arch = parse_arch(obj)?;
        if format == FORMAT_V1 && arch.version != SUPPORTED_ARCH_VERSION_V1 {
            return Err(unsupported(format!(
                "format {format:?} only supports policy v1 — update Barlo Client"
            )));
        }
        let runtime_raw = require_str(obj, "runtime")?;
        let Some(runtime) = normalize_runtime(runtime_raw) else {
            return Err(unsupported(format!(
                "runtime {runtime_raw:?} is not supported (supported: {SUPPORTED_RUNTIMES:?})"
            )));
        };
        if runtime != runtime_for_arch(&arch) {
            return Err(unsupported(format!(
                "runtime {runtime_raw:?} does not match architecture {} {} — update Barlo Client",
                arch.id, arch.version
            )));
        }
        let obs_raw = require_str(obj, "obs_schema")?;
        let Some(obs_schema) = normalize_obs_schema(obs_raw) else {
            return Err(unsupported(format!(
                "observation schema {obs_raw:?} is not supported (supported: {SUPPORTED_OBS_SCHEMA})"
            )));
        };
        let action_raw = require_str(obj, "action_schema")?;
        let Some(action_schema) = normalize_action_schema(action_raw) else {
            return Err(unsupported(format!(
                "action schema {action_raw:?} is not supported (supported: {SUPPORTED_ACTION_SCHEMAS:?})"
            )));
        };
        let sim_commit = match obj.get("sim_commit") {
            Some(Value::String(s)) if s == SUPPORTED_SIM_COMMIT => Some(s.clone()),
            Some(Value::String(s)) => {
                return Err(unsupported(format!(
                    "simulator commit {s:?} is not supported (supported: {SUPPORTED_SIM_COMMIT})"
                )));
            }
            Some(_) => return Err(invalid("`sim_commit` must be a string")),
            None => None,
        };
        let env_schema = match obj.get("env_schema") {
            Some(Value::String(raw)) => match normalize_env_schema(raw) {
                Some(v) => v.to_string(),
                None => {
                    return Err(unsupported(format!(
                        "environment schema {raw:?} is not supported (supported: {SUPPORTED_ENV_SCHEMAS:?})"
                    )));
                }
            },
            Some(_) => return Err(invalid("`env_schema` must be a string")),
            None if sim_commit.is_some() => SUPPORTED_ENV_SCHEMA.to_string(),
            None => {
                return Err(invalid(
                    "new-style manifest requires `env_schema` or `sim_commit`",
                ));
            }
        };
        if sim_commit.is_none() && env_schema != SUPPORTED_ENV_SCHEMA {
            return Err(unsupported(format!(
                "environment schema {env_schema:?} is not supported"
            )));
        }
        if action_schema != spec.action.name()
            || env_schema != spec.env
            || arch.version != spec.arch_version
        {
            return Err(unsupported(format!(
                "format {format} only supports action schema barlo-actions-{}, env schema barlo-env-{} and arch policy/{}",
                spec.action.name(),
                spec.env,
                spec.arch_version
            )));
        }
        let state = parse_state(obj)?;
        let required_features = parse_features(obj, "required_features", true)?;
        for feature in &required_features {
            if !SUPPORTED_REQUIRED_FEATURES.contains(&feature.as_str()) {
                return Err(unsupported(format!(
                    "required feature {feature:?} is not supported by this client"
                )));
            }
        }
        let optional_features = parse_features(obj, "optional_features", true)?;
        validate_config_basic(&config, &arch)?;
        Ok(ModelManifest {
            format,
            arch,
            runtime: runtime.to_string(),
            obs_schema: obs_schema.to_string(),
            action_schema: action_schema.to_string(),
            env_schema,
            sim_commit,
            state,
            required_features,
            optional_features,
            config,
            tensors,
            legacy_v1: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn legacy_manifest() -> Value {
        json!({
            "format": "barlo-safetensors-v1",
            "arch": "policy",
            "config": {
                "arch": "policy",
                "d_model": 384,
                "layers": 8,
                "heads": 12,
                "value_bins": 0,
                "value_range": [-2.0, 78.0]
            },
            "tensors": {
                "readout": {"shape": [384], "dtype": "float32"}
            },
            "safetensors": {"file": "model.safetensors", "sha256": "0".repeat(64), "bytes": 1}
        })
    }

    fn new_manifest() -> Value {
        json!({
            "format": "barlo-safetensors-v1",
            "arch": {"id": "policy", "version": "v1"},
            "runtime": "candle",
            "obs_schema": "v1",
            "action_schema": "v1",
            "env_schema": "v1",
            "sim_commit": SUPPORTED_SIM_COMMIT,
            "state": {"type": "stateless"},
            "required_features": [],
            "optional_features": ["future_hud_hint"],
            "config": {
                "arch": "policy",
                "d_model": 384,
                "layers": 8,
                "heads": 12,
                "value_bins": 0
            },
            "tensors": {
                "readout": {"shape": [384], "dtype": "float32"}
            }
        })
    }

    #[test]
    fn accepts_legacy_v1_as_explicit_baseline() {
        let m = ModelManifest::parse_value(&legacy_manifest()).unwrap();
        assert!(m.legacy_v1);
        assert_eq!(m.arch.id, "policy");
        assert_eq!(m.arch.version, "v1");
        assert_eq!(m.obs_schema, "v1");
        assert_eq!(m.state, "stateless");
    }

    #[test]
    fn accepts_new_v1_contract_manifest() {
        let m = ModelManifest::parse_value(&new_manifest()).unwrap();
        assert!(!m.legacy_v1);
        assert_eq!(m.runtime, "candle-policy-v1");
        assert_eq!(m.action_schema, "v1");
        assert_eq!(m.sim_commit.as_deref(), Some(SUPPORTED_SIM_COMMIT));
        assert_eq!(m.optional_features, vec!["future_hud_hint"]);
    }

    #[test]
    fn rejects_partial_new_contract_and_unknown_values() {
        // New-style arch object with missing contract fields: never guess.
        let mut partial = legacy_manifest();
        partial["arch"] = json!({"id": "policy", "version": "v1"});
        let err = ModelManifest::parse_value(&partial)
            .unwrap_err()
            .to_string();
        assert!(err.contains("invalid model manifest"), "{err}");

        let mut bad_arch = new_manifest();
        bad_arch["arch"] = json!({"id": "transformer-v2", "version": "v2"});
        let err = ModelManifest::parse_value(&bad_arch)
            .unwrap_err()
            .to_string();
        assert!(err.contains("update Barlo Client"), "{err}");

        let mut bad_obs = new_manifest();
        bad_obs["obs_schema"] = json!("v2");
        let err = ModelManifest::parse_value(&bad_obs)
            .unwrap_err()
            .to_string();
        assert!(err.contains("update Barlo Client"), "{err}");

        let mut bad_env = new_manifest();
        bad_env["sim_commit"] = json!("deadbeef");
        let err = ModelManifest::parse_value(&bad_env)
            .unwrap_err()
            .to_string();
        assert!(err.contains("update Barlo Client"), "{err}");

        let mut bad_runtime = new_manifest();
        bad_runtime["runtime"] = json!("onnx");
        let err = ModelManifest::parse_value(&bad_runtime)
            .unwrap_err()
            .to_string();
        assert!(err.contains("update Barlo Client"), "{err}");

        let mut bad_feature = new_manifest();
        bad_feature["required_features"] = json!(["last_tarot_planet"]);
        let err = ModelManifest::parse_value(&bad_feature)
            .unwrap_err()
            .to_string();
        assert!(err.contains("update Barlo Client"), "{err}");

        let mut stateful = new_manifest();
        stateful["state"] = json!({"type": "stateful", "reset": "on_run"});
        let err = ModelManifest::parse_value(&stateful)
            .unwrap_err()
            .to_string();
        assert!(err.contains("stateless"), "{err}");
    }

    fn contract_manifest(format: &str, contract: Value, config: Value) -> Value {
        json!({
            "format": format,
            "arch": "policy",
            "contract": contract,
            "config": config,
            "tensors": {"readout": {"shape": [384], "dtype": "float32"}}
        })
    }

    #[test]
    fn accepts_policy_v2_and_hand_reorder_v3_contract_manifests() {
        let v2_contract = json!({
            "obs_schema": "barlo-obs-v1",
            "action_schema": "barlo-actions-v1",
            "env_schema": "barlo-env-v1",
            "sim_commit": SUPPORTED_SIM_COMMIT,
            "arch": {"id": "policy", "version": 2},
            "runtime": "candle-policy-v2",
            "state": {"kind": "stateless"},
            "required_features": [],
            "optional_features": []
        });
        let v2 = contract_manifest(
            FORMAT_V2,
            v2_contract,
            json!({
                "arch": "policy", "d_model": 384, "layers": 8, "heads": 12,
                "deck_emb": true, "value_bins": 64, "value_range": [-2.0, 78.0]
            }),
        );
        let m = ModelManifest::parse_value(&v2).unwrap();
        assert_eq!(m.format, FORMAT_V2);
        assert_eq!(m.arch.version, "v2");
        assert_eq!(m.runtime, "candle-policy-v2");
        assert_eq!(m.action_schema, "v1");

        let mut missing_range = v2.clone();
        missing_range["config"]
            .as_object_mut()
            .unwrap()
            .remove("value_range");
        assert!(ModelManifest::parse_value(&missing_range).is_err());

        let v3_contract = json!({
            "obs_schema": "barlo-obs-v1",
            "action_schema": "barlo-actions-v2",
            "env_schema": "barlo-env-v2",
            "sim_commit": SUPPORTED_SIM_COMMIT,
            "arch": {"id": "policy", "version": 1},
            "runtime": "candle-policy-v1",
            "state": {"kind": "stateless"},
            "required_features": [],
            "optional_features": []
        });
        let v3 = contract_manifest(
            FORMAT_V3,
            v3_contract,
            json!({
                "arch": "policy", "d_model": 384, "layers": 8, "heads": 12,
                "deck_emb": true, "value_bins": 0
            }),
        );
        let m = ModelManifest::parse_value(&v3).unwrap();
        assert_eq!(m.format, FORMAT_V3);
        assert_eq!(m.arch.version, "v1");
        assert_eq!(m.action_schema, "v2");
        assert_eq!(m.env_schema, "v2");

        let mut wrong_action = v3.clone();
        wrong_action["contract"]["action_schema"] = json!("barlo-actions-v1");
        assert!(ModelManifest::parse_value(&wrong_action).is_err());

        let mut v1_value_bins = new_manifest();
        v1_value_bins["config"]["value_bins"] = json!(64);
        v1_value_bins["config"]["value_range"] = json!([-2.0, 78.0]);
        let err = ModelManifest::parse_value(&v1_value_bins)
            .unwrap_err()
            .to_string();
        assert!(err.contains("update Barlo Client"), "{err}");
    }

    fn safetensors_with(tensor: &str, shape: Vec<usize>, dtype: safetensors::Dtype) -> Vec<u8> {
        let n: usize = shape.iter().product();
        let elem = dtype.bitsize() / 8;
        let data = vec![0u8; n * elem];
        let view = safetensors::tensor::TensorView::new(dtype, shape, &data).unwrap();
        safetensors::serialize([(tensor.to_string(), view)], None).unwrap()
    }

    #[test]
    fn validates_safetensors_tensors_against_manifest() {
        let manifest = ModelManifest::parse_value(&legacy_manifest()).unwrap();
        let bytes = safetensors_with("readout", vec![384], safetensors::Dtype::F32);
        manifest.validate_safetensors(&bytes).unwrap();

        // Wrong shape.
        let bad_shape = safetensors_with("readout", vec![383], safetensors::Dtype::F32);
        let err = manifest
            .validate_safetensors(&bad_shape)
            .unwrap_err()
            .to_string();
        assert!(err.contains("shape"), "{err}");

        // Missing declared tensor.
        let other = safetensors_with("other", vec![384], safetensors::Dtype::F32);
        let err = manifest
            .validate_safetensors(&other)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("missing tensor") || err.contains("unexpected tensor"),
            "{err}"
        );

        // Wrong dtype.
        let f16 = safetensors_with("readout", vec![384], safetensors::Dtype::F16);
        let err = manifest.validate_safetensors(&f16).unwrap_err().to_string();
        assert!(err.contains("float32") || err.contains("dtype"), "{err}");
    }

    #[test]
    fn rejects_bad_tensor_specs_and_high_min_client_version() {
        let mut bad_dtype = new_manifest();
        bad_dtype["tensors"]["readout"]["dtype"] = json!("float16");
        let err = ModelManifest::parse_value(&bad_dtype)
            .unwrap_err()
            .to_string();
        assert!(err.contains("float32"), "{err}");

        let mut bad_shape = new_manifest();
        bad_shape["tensors"]["readout"]["shape"] = json!([384, -1]);
        let err = ModelManifest::parse_value(&bad_shape)
            .unwrap_err()
            .to_string();
        assert!(err.contains("non-negative"), "{err}");

        let mut future = new_manifest();
        future["min_client_version"] = json!("99.0.0");
        let err = ModelManifest::parse_value(&future).unwrap_err().to_string();
        assert!(err.contains("update Barlo Client"), "{err}");

        let mut bad_format = legacy_manifest();
        bad_format["format"] = json!("barlo-safetensors-v9");
        let err = ModelManifest::parse_value(&bad_format)
            .unwrap_err()
            .to_string();
        assert!(err.contains("update Barlo Client"), "{err}");
    }
}
