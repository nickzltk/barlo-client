//! Explicit client/model compatibility matrix tests.
//!
//! Covers both directions of the protocol in `barlo/CONTRACTS.md`:
//! - new client accepts the legacy v1 baseline and explicit v1 contracts;
//! - new client rejects unsupported arch/runtime/obs/action/env/state/feature/
//!   format/min-version contracts fail-closed.

use barlo_core::compat::{ModelManifest, validate_mirrored_contract};
use serde_json::{Value, json};

fn legacy_manifest() -> Value {
    json!({
        "format": "barlo-safetensors-v1",
        "arch": "policy",
        "config": {"arch": "policy", "d_model": 384, "layers": 8, "heads": 12, "value_bins": 0},
        "tensors": {"readout": {"shape": [384], "dtype": "float32"}},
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
        "sim_commit": "4475dadcdebca50653143f1a6d8185f82c69ddc3",
        "state": {"type": "stateless"},
        "required_features": [],
        "optional_features": [],
        "config": {"arch": "policy", "d_model": 384, "layers": 8, "heads": 12, "value_bins": 0},
        "tensors": {"readout": {"shape": [384], "dtype": "float32"}}
    })
}

#[test]
fn matrix_accepts_legacy_and_explicit_v1_contracts() {
    let legacy = ModelManifest::parse_value(&legacy_manifest()).unwrap();
    assert!(legacy.legacy_v1);
    assert_eq!(legacy.arch.id, "policy");
    assert_eq!(legacy.obs_schema, "v1");
    assert_eq!(legacy.action_schema, "v1");
    assert_eq!(legacy.env_schema, "v1");

    let new = ModelManifest::parse_value(&new_manifest()).unwrap();
    assert!(!new.legacy_v1);
    assert_eq!(new.runtime, "candle");
    assert_eq!(new.state, "stateless");
}

#[test]
fn matrix_rejects_every_unsupported_contract_dimension() {
    type Mutation = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(&str, Mutation)> = vec![
        (
            "format",
            Box::new(|v| v["format"] = json!("barlo-safetensors-v2")),
        ),
        (
            "arch id",
            Box::new(|v| v["arch"] = json!({"id": "new-arch", "version": "v1"})),
        ),
        (
            "arch version",
            Box::new(|v| v["arch"] = json!({"id": "policy", "version": "v2"})),
        ),
        ("runtime", Box::new(|v| v["runtime"] = json!("onnx"))),
        ("obs schema", Box::new(|v| v["obs_schema"] = json!("v2"))),
        (
            "action schema",
            Box::new(|v| v["action_schema"] = json!("v2")),
        ),
        ("env schema", Box::new(|v| v["env_schema"] = json!("v2"))),
        (
            "sim commit",
            Box::new(|v| v["sim_commit"] = json!("deadbeef")),
        ),
        (
            "stateful model",
            Box::new(|v| v["state"] = json!({"type": "stateful"})),
        ),
        (
            "required feature",
            Box::new(|v| v["required_features"] = json!(["last_tarot_planet"])),
        ),
        (
            "tensor dtype",
            Box::new(|v| v["tensors"]["readout"]["dtype"] = json!("float16")),
        ),
        (
            "min client version",
            Box::new(|v| v["min_client_version"] = json!("99.0.0")),
        ),
    ];
    for (name, mutate) in cases {
        let mut manifest = new_manifest();
        mutate(&mut manifest);
        let err = ModelManifest::parse_value(&manifest)
            .expect_err(name)
            .to_string();
        assert!(
            err.contains("update Barlo Client")
                || err.contains("float32")
                || err.contains("invalid model manifest"),
            "{name}: unexpected error: {err}"
        );
    }

    // A partial new-style manifest (arch object but missing contract fields)
    // must be rejected, never treated as legacy.
    let mut partial = legacy_manifest();
    partial["arch"] = json!({"id": "policy", "version": "v1"});
    assert!(ModelManifest::parse_value(&partial).is_err());
}

#[test]
fn matrix_validates_mirrored_registry_contract_metadata() {
    // Missing mirrored fields = legacy v1 baseline.
    validate_mirrored_contract(None, None, None, None, None, None, None, None, None).unwrap();

    let arch = json!({"id": "policy", "version": "v1"});
    let state = json!({"type": "stateless"});
    let req = Vec::<String>::new();
    let opt = Vec::<String>::new();
    validate_mirrored_contract(
        Some(&arch),
        Some("candle"),
        Some("v1"),
        Some("v1"),
        Some("v1"),
        Some("4475dadcdebca50653143f1a6d8185f82c69ddc3"),
        Some(&state),
        Some(&req),
        Some(&opt),
    )
    .unwrap();

    // Any incompatible mirrored field fails closed with update-required text.
    let err = validate_mirrored_contract(
        Some(&arch),
        Some("candle"),
        Some("v2"),
        Some("v1"),
        Some("v1"),
        Some("4475dadcdebca50653143f1a6d8185f82c69ddc3"),
        Some(&state),
        Some(&req),
        Some(&opt),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("update Barlo Client"), "{err}");
}
