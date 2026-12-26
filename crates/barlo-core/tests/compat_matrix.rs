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

/// A manifest as barlo's exporter writes it: the contract in a `contract` block.
fn exported_manifest(format: &str) -> Value {
    let mut manifest = legacy_manifest();
    manifest["format"] = json!(format);
    let (action, env, arch, runtime, config) = match format {
        "barlo-safetensors-v1" => (
            "barlo-actions-v1",
            "barlo-env-v1",
            1,
            "candle-policy-v1",
            json!({"arch": "policy", "d_model": 384, "layers": 8, "heads": 12, "value_bins": 0}),
        ),
        "barlo-safetensors-v2" => (
            "barlo-actions-v1",
            "barlo-env-v1",
            2,
            "candle-policy-v2",
            json!({"arch": "policy", "d_model": 384, "layers": 8, "heads": 12, "deck_emb": true, "value_bins": 64, "value_range": [-2.0, 78.0]}),
        ),
        "barlo-safetensors-v3" => (
            "barlo-actions-v2",
            "barlo-env-v2",
            1,
            "candle-policy-v1",
            json!({"arch": "policy", "d_model": 384, "layers": 8, "heads": 12, "value_bins": 0}),
        ),
        other => panic!("unknown test format {other}"),
    };
    manifest["config"] = config;
    manifest["contract"] = json!({
        "obs_schema": "barlo-obs-v1",
        "action_schema": action,
        "env_schema": env,
        "sim_commit": "4475dadcdebca50653143f1a6d8185f82c69ddc3",
        "arch": {"id": "policy", "version": arch},
        "runtime": runtime,
        "state": {"kind": "stateless"},
        "required_features": [],
        "optional_features": []
    });
    manifest
}

#[test]
fn matrix_accepts_the_exported_contract_of_each_format_only() {
    for (format, action, env, arch, runtime) in [
        ("barlo-safetensors-v1", "v1", "v1", "v1", "candle-policy-v1"),
        ("barlo-safetensors-v2", "v1", "v1", "v2", "candle-policy-v2"),
        ("barlo-safetensors-v3", "v2", "v2", "v1", "candle-policy-v1"),
    ] {
        let parsed = ModelManifest::parse_value(&exported_manifest(format)).unwrap();
        assert!(!parsed.legacy_v1);
        assert_eq!(parsed.obs_schema, "v1");
        assert_eq!(parsed.action_schema, action);
        assert_eq!(parsed.env_schema, env);
        assert_eq!(parsed.arch.version, arch);
        assert_eq!(parsed.runtime, runtime);

        for (field, value) in [
            ("obs_schema", json!("barlo-obs-v2")),
            ("action_schema", json!("barlo-actions-v9")),
            ("env_schema", json!("barlo-env-v9")),
            ("sim_commit", json!("deadbeef")),
            ("runtime", json!("onnx")),
            ("state", json!({"kind": "stateful"})),
            ("required_features", json!(["last_tarot_planet"])),
            ("surprise", json!(1)),
        ] {
            let mut manifest = exported_manifest(format);
            manifest["contract"][field] = value;
            let err = ModelManifest::parse_value(&manifest)
                .expect_err(field)
                .to_string();
            assert!(err.contains("update Barlo Client"), "{field}: {err}");
        }
        for field in [
            "obs_schema",
            "action_schema",
            "env_schema",
            "sim_commit",
            "arch",
            "runtime",
            "state",
            "required_features",
            "optional_features",
        ] {
            let mut manifest = exported_manifest(format);
            manifest["contract"].as_object_mut().unwrap().remove(field);
            assert!(ModelManifest::parse_value(&manifest).is_err(), "{field}");
        }
        // The contract may not be declared twice.
        let mut both = exported_manifest(format);
        both["action_schema"] = json!("v1");
        assert!(ModelManifest::parse_value(&both).is_err());
    }

    // Only v1 manifests may predate the contract block.
    for format in ["barlo-safetensors-v2", "barlo-safetensors-v3"] {
        let mut bare = exported_manifest(format);
        bare.as_object_mut().unwrap().remove("contract");
        assert!(ModelManifest::parse_value(&bare).is_err());
    }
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
    assert_eq!(new.runtime, "candle-policy-v1");
    assert_eq!(new.state, "stateless");
}

#[test]
fn matrix_accepts_config_driven_policy_v2_and_rejects_bad_value_heads() {
    let v2 = exported_manifest("barlo-safetensors-v2");
    let parsed = ModelManifest::parse_value(&v2).unwrap();
    assert_eq!(parsed.arch.version, "v2");
    assert_eq!(parsed.runtime, "candle-policy-v2");

    let mut no_range = v2.clone();
    no_range["config"]
        .as_object_mut()
        .unwrap()
        .remove("value_range");
    assert!(ModelManifest::parse_value(&no_range).is_err());

    let mut v1_value_bins = exported_manifest("barlo-safetensors-v1");
    v1_value_bins["config"]["value_bins"] = json!(64);
    v1_value_bins["config"]["value_range"] = json!([-2.0, 78.0]);
    let err = ModelManifest::parse_value(&v1_value_bins)
        .unwrap_err()
        .to_string();
    assert!(err.contains("update Barlo Client"), "{err}");

    let mut v3_value_bins = exported_manifest("barlo-safetensors-v3");
    v3_value_bins["config"]["value_bins"] = json!(64);
    v3_value_bins["config"]["value_range"] = json!([-2.0, 78.0]);
    let err = ModelManifest::parse_value(&v3_value_bins)
        .unwrap_err()
        .to_string();
    assert!(err.contains("update Barlo Client"), "{err}");
}

#[test]
fn matrix_rejects_every_unsupported_contract_dimension() {
    type Mutation = Box<dyn Fn(&mut Value)>;
    let cases: Vec<(&str, Mutation)> = vec![
        (
            "format",
            Box::new(|v| v["format"] = json!("barlo-safetensors-v9")),
        ),
        (
            "arch id",
            Box::new(|v| v["arch"] = json!({"id": "new-arch", "version": "v1"})),
        ),
        (
            "arch version",
            Box::new(|v| v["arch"] = json!({"id": "policy", "version": "v3"})),
        ),
        ("runtime", Box::new(|v| v["runtime"] = json!("onnx"))),
        ("obs schema", Box::new(|v| v["obs_schema"] = json!("v2"))),
        (
            "action schema",
            Box::new(|v| v["action_schema"] = json!("v9")),
        ),
        ("env schema", Box::new(|v| v["env_schema"] = json!("v9"))),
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

    let arch_v2 = json!({"id": "policy", "version": "v2"});
    validate_mirrored_contract(
        Some(&arch_v2),
        Some("candle-policy-v2"),
        Some("v1"),
        Some("v1"),
        Some("v1"),
        Some("4475dadcdebca50653143f1a6d8185f82c69ddc3"),
        Some(&state),
        Some(&req),
        Some(&opt),
    )
    .unwrap();
    let err = validate_mirrored_contract(
        Some(&arch_v2),
        Some("candle-policy-v1"),
        Some("v1"),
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

#[test]
fn only_policy_v2_accepts_binned_critic_and_computed_inputs_are_rejected() {
    for format in ["barlo-safetensors-v1", "barlo-safetensors-v3"] {
        let mut binned = exported_manifest(format);
        binned["config"]["value_bins"] = json!(64);
        binned["config"]["value_range"] = json!([-2.0, 78.0]);
        let err = ModelManifest::parse_value(&binned)
            .expect_err("binned critic needs policy v2")
            .to_string();
        assert!(err.contains("value_bins=64"), "{format}: {err}");
    }
    // policy v2 accepts the binned critic (published AnteZero-16M contract).
    let binned = exported_manifest("barlo-safetensors-v2");
    ModelManifest::parse_value(&binned).unwrap();

    for format in [
        "barlo-safetensors-v1",
        "barlo-safetensors-v2",
        "barlo-safetensors-v3",
    ] {
        let mut computed = exported_manifest(format);
        computed["contract"]["required_features"] = json!(["computed-policy-inputs"]);
        let err = ModelManifest::parse_value(&computed)
            .expect_err("computed inputs must not be silently omitted")
            .to_string();
        assert!(err.contains("computed-policy-inputs"), "{format}: {err}");
    }
}
#[test]
fn matrix_accepts_entity_policy_v4_contract_and_rejects_bad_entity_manifests() {
    let manifest = json!({
        "format": "barlo-safetensors-v4",
        "min_client_version": "1.4.0",
        "arch": "entity-policy",
        "config": {
            "arch": "entity-policy",
            "d_model": 256,
            "layers": 6,
            "heads": 8,
            "ff_mult": 4,
            "dropout": 0.0,
            "play_candidates": 8,
            "allow_skip": false,
            "deck_tokens": false,
            "build_previews": true,
            "order_gain": true
        },
        "contract": {
            "obs_schema": "barlo-obs-entity-v1",
            "action_schema": "barlo-actions-factored-v1",
            "env_schema": "barlo-env-entity-v1",
            "sim_commit": "4475dadcdebca50653143f1a6d8185f82c69ddc3",
            "arch": {"id": "entity-policy", "version": 1},
            "runtime": "candle-entity-v1",
            "state": {"kind": "stateless"},
            "required_features": [],
            "optional_features": []
        },
        "tensors": {"fx": {"shape": [335, 105], "dtype": "float32"}}
    });
    let parsed = ModelManifest::parse_value(&manifest).unwrap();
    assert_eq!(parsed.arch.id, "entity-policy");
    assert_eq!(parsed.runtime, "candle-entity-v1");
    assert_eq!(parsed.obs_schema, "barlo-obs-entity-v1");

    for (field, value) in [
        ("obs_schema", json!("barlo-obs-v1")),
        ("action_schema", json!("barlo-actions-v1")),
        ("env_schema", json!("barlo-env-v1")),
        ("arch", json!({"id": "policy", "version": 1})),
        ("runtime", json!("candle-policy-v2")),
    ] {
        let mut bad = manifest.clone();
        bad["contract"][field] = value;
        let err = ModelManifest::parse_value(&bad).unwrap_err().to_string();
        assert!(err.contains("update Barlo Client"), "{field}: {err}");
    }
    let mut bad = manifest.clone();
    bad["config"]["heads"] = json!(7);
    assert!(ModelManifest::parse_value(&bad).is_err());
    let mut bad = manifest.clone();
    bad["config"]["play_candidates"] = json!(99);
    assert!(ModelManifest::parse_value(&bad).is_err());
}
