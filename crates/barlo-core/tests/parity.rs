//! Golden inference parity gate: replay a corpus of real decisions through the
//! candle port and require identical greedy actions and card picks.
//!
//! The weights are not committed to git (same policy as the barlo repo). Point
//! `BARLO_TEST_MODEL_DIR` at an exported model directory (`model.json` +
//! `model.safetensors`) to run the gate; without it the test reports a skip
//! without failing. CI's parity workflow downloads the pinned corpus + model
//! asset and sets the variable, where a skip is treated as a failure.

use std::path::PathBuf;

use barlo_core::compat::ModelManifest;
use barlo_core::inference::{Policy, PolicyInput};
use base64::Engine;

fn f32_vec(b64: &str) -> Vec<f32> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .expect("base64");
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

/// `.../policy-v1/obs-v1/golden_fixture.jsonl`, with a folder `actions-v2`
/// under the observation schema for the action schemas after v1.
fn fixture_path_for_contract(
    arch_id: &str,
    arch_version: &str,
    obs_schema: &str,
    action_schema: &str,
) -> PathBuf {
    let mut path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data/parity")
        .join(format!("{arch_id}-{arch_version}"))
        .join(format!("obs-{obs_schema}"));
    if action_schema != "v1" {
        path = path.join(format!("actions-{action_schema}"));
    }
    path.join("golden_fixture.jsonl")
}

#[test]
fn parity_fixture_path_is_per_architecture_and_schemas() {
    let v1 = fixture_path_for_contract("policy", "v1", "v1", "v1");
    assert!(v1.ends_with("tests/data/parity/policy-v1/obs-v1/golden_fixture.jsonl"));
    let v2 = fixture_path_for_contract("policy", "v1", "v2", "v1");
    assert!(v2.ends_with("tests/data/parity/policy-v1/obs-v2/golden_fixture.jsonl"));
    assert_ne!(v1, v2);
    let actions_v2 = fixture_path_for_contract("policy", "v1", "v1", "v2");
    assert!(actions_v2.ends_with("policy-v1/obs-v1/actions-v2/golden_fixture.jsonl"));
    assert!(v1.is_file(), "v1 fixture must exist");
    let policy_v2 = fixture_path_for_contract("policy", "v2", "v1", "v1");
    assert!(policy_v2.ends_with("tests/data/parity/policy-v2/obs-v1/golden_fixture.jsonl"));
    assert!(policy_v2.is_file(), "policy v2 fixture must exist");
}

#[test]
fn golden_actions_and_picks_match_torch() {
    let Some(model_dir) = std::env::var_os("BARLO_TEST_MODEL_DIR") else {
        eprintln!("BARLO_TEST_MODEL_DIR not set — skipping golden parity replay");
        return;
    };
    let model_dir = PathBuf::from(model_dir);
    let manifest = ModelManifest::parse_bytes(
        &std::fs::read(model_dir.join("model.json")).expect("read model.json"),
    )
    .expect("validate model manifest");
    let policy = Policy::load(&model_dir).expect("load exported policy");
    let fixture = fixture_path_for_contract(
        &manifest.arch.id,
        &manifest.arch.version,
        &manifest.obs_schema,
        &manifest.action_schema,
    );
    assert!(
        fixture.is_file(),
        "no golden parity fixture for arch {} {} / obs {} / actions {} at {}",
        manifest.arch.id,
        manifest.arch.version,
        manifest.obs_schema,
        manifest.action_schema,
        fixture.display()
    );
    let text = std::fs::read_to_string(&fixture).expect("read golden fixture");

    let mut total = 0usize;
    let mut action_ok = 0usize;
    let mut picks_ok = 0usize;
    let mut max_value_diff = 0.0f32;
    let mut failures = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: serde_json::Value = serde_json::from_str(line).expect("fixture json");
        let input = PolicyInput {
            obs: f32_vec(row["obs"].as_str().unwrap()),
            sel: f32_vec(row["sel"].as_str().unwrap()),
            mask: row["mask"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as u8)
                .collect(),
            specs: row["specs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as i32)
                .collect(),
            hctx: row["hctx"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_i64().unwrap() as i32)
                .collect(),
            reorder_may_matter: false,
        };
        let out = policy.predict(&input).expect("predict");
        let ref_action = row["ref_action"].as_u64().unwrap() as usize;
        let ref_picks: Vec<i32> = row["ref_picks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap() as i32)
            .collect();
        let ref_value = row["ref_value"].as_f64().unwrap() as f32;
        let picks = out.picks_clean();
        total += 1;
        if out.action == ref_action {
            action_ok += 1;
        } else {
            failures.push(format!(
                "state {i}: action {} != reference {ref_action}",
                out.action
            ));
        }
        if picks == ref_picks {
            picks_ok += 1;
        } else {
            failures.push(format!(
                "state {i}: picks {picks:?} != reference {ref_picks:?}"
            ));
        }
        max_value_diff = max_value_diff.max((out.value - ref_value).abs());
    }
    assert!(total > 0, "golden fixture is empty");
    eprintln!(
        "parity: {action_ok}/{total} actions, {picks_ok}/{total} picks identical; max value diff {max_value_diff:.6}"
    );
    assert!(
        failures.is_empty(),
        "golden parity mismatches:\n{}",
        failures.join("\n")
    );
    assert!(
        max_value_diff < 1e-3,
        "value head drifted too far: {max_value_diff}"
    );
}
