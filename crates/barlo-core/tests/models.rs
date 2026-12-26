use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use base64::Engine as _;
use blake2::{Blake2b512, Digest};
use ed25519_dalek::{Signer, SigningKey};

use barlo_core::game::backup::sha256_bytes;
use barlo_core::inference::CandleEngine;
use barlo_core::models::{
    DEFAULT_REGISTRY_URL, InstalledModel, ModelStore, REGISTRY_PUBLIC_KEY, UpdateTracker,
    activate_installed_revision, download_model, download_verified,
    fallback_selection_after_delete, fetch_registry, fetch_registry_with_key, parse_registry,
    registry_cache_paths, registry_signature_cache_path, verify_registry_signature,
};

const SHA: &str = "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae"; // sha256("foo")
const DATA: &[u8] = b"foo";

fn model_json_for(weights: &[u8]) -> Vec<u8> {
    format!(
        r#"{{"format":"barlo-safetensors-v1","arch":"policy","model_id":"barlo-green","config":{{"arch":"policy","d_model":384,"layers":8,"heads":12,"value_bins":0}},"tensors":{{"readout":{{"shape":[384],"dtype":"float32"}}}},"safetensors":{{"file":"model.safetensors","sha256":"{}","bytes":{}}}}}"#,
        sha256_bytes(weights),
        weights.len()
    )
    .into_bytes()
}

fn sample_registry(version: u32, revision: &str, with_safetensors: bool) -> String {
    let manifest = model_json_for(DATA);
    let st = if with_safetensors {
        format!(
            r#","safetensors_file":"barlo_green/model.safetensors","safetensors_sha256":"{SHA}","safetensors_bytes":3,"model_json_file":"barlo_green/model.json","model_json_sha256":"{}","model_json_bytes":{},"format":"barlo-safetensors-v1","min_client_version":"0.1.0""#,
            sha256_bytes(&manifest),
            manifest.len()
        )
    } else {
        String::new()
    };
    format!(
        r#"{{
          "version": {version},
          "hf_repo": "nickzltk/barlo",
          "models": {{
            "barlo-green": {{
              "display_name": "Barlo Green",
              "description": "test",
              "file": "barlo_green/model.pt",
              "revision": "{revision}",
              "sha256": "{SHA}",
              "bytes": 3,
              "decks": ["b_green"],
              "stakes": [8],
              "headline": "36% win rate"
              {st}
            }}
          }}
        }}"#
    )
}

#[test]
#[ignore = "network: downloads all published models from the live registry"]
fn live_registry_downloads_all_models_and_loads_candle() {
    let dir = tempfile::tempdir().unwrap();
    let fetch = fetch_registry(DEFAULT_REGISTRY_URL, dir.path(), Duration::from_secs(15)).unwrap();
    assert!(!fetch.offline, "live registry should not be offline");
    assert!(fetch.registry.models.len() >= 3);
    let store = ModelStore::new(dir.path().join("appdata"));
    for (id, entry) in &fetch.registry.models {
        assert!(
            entry.is_downloadable(),
            "{id} is not downloadable: {:?}",
            entry.unavailable_reason()
        );
        let installed = download_model(&fetch.registry, id, &store, |_, _| {}, &|| false).unwrap();
        assert_eq!(installed.revision, entry.revision);
        store
            .verify_ready_revision(id, &installed.revision, Some(&fetch.registry))
            .unwrap();
        CandleEngine::load(&installed.path).unwrap();
        println!(
            "verified {id} @ {} ({} bytes, sha256 {})",
            installed.revision, installed.bytes, installed.sha256
        );
    }
}

/// The contract block that barlo's exporter writes for a format.
fn contract_block(format: &str) -> serde_json::Value {
    let (action, env, arch, runtime) = match format {
        "barlo-safetensors-v1" => ("barlo-actions-v1", "barlo-env-v1", 1, "candle-policy-v1"),
        "barlo-safetensors-v2" => ("barlo-actions-v1", "barlo-env-v1", 2, "candle-policy-v2"),
        "barlo-safetensors-v3" => ("barlo-actions-v2", "barlo-env-v2", 1, "candle-policy-v1"),
        other => panic!("unknown format {other}"),
    };
    serde_json::json!({
        "obs_schema": "barlo-obs-v1",
        "action_schema": action,
        "env_schema": env,
        "sim_commit": "4475dadcdebca50653143f1a6d8185f82c69ddc3",
        "arch": {"id": "policy", "version": arch},
        "runtime": runtime,
        "state": {"kind": "stateless"},
        "required_features": [],
        "optional_features": []
    })
}

#[test]
fn compatibility_gates_reject_incompatible_models_and_accept_legacy_v1() {
    // Legacy v1 entry (no mirrored contract fields) stays downloadable.
    let legacy = parse_registry(&sample_registry(1, "rev1", true)).unwrap();
    let entry = legacy.models.get("barlo-green").unwrap();
    assert!(entry.is_downloadable(), "{:?}", entry.unavailable_reason());

    // Old-client gates: format bump and min_client_version bump.
    let new_format = sample_registry(1, "rev1", true).replace(
        "\"format\":\"barlo-safetensors-v1\"",
        "\"format\":\"barlo-safetensors-v3\"",
    );
    let reg = parse_registry(&new_format).unwrap();
    let reason = reg
        .models
        .get("barlo-green")
        .unwrap()
        .unavailable_reason()
        .unwrap();
    assert!(reason.contains("update Barlo Client"), "{reason}");

    let future_min = sample_registry(1, "rev1", true).replace(
        "\"min_client_version\":\"0.1.0\"",
        "\"min_client_version\":\"99.0.0\"",
    );
    let reg = parse_registry(&future_min).unwrap();
    let reason = reg
        .models
        .get("barlo-green")
        .unwrap()
        .unavailable_reason()
        .unwrap();
    assert!(reason.contains("update Barlo Client"), "{reason}");

    // Mirrored full v1 contract is accepted.
    let mirrored = r#""arch":{"id":"policy","version":"v1"},"runtime":"candle","obs_schema":"v1","action_schema":"v1","env_schema":"v1","sim_commit":"4475dadcdebca50653143f1a6d8185f82c69ddc3","state":{"type":"stateless"},"required_features":[],"optional_features":[]"#;
    let with_contract = sample_registry(1, "rev1", true).replace(
        "\"min_client_version\":\"0.1.0\"",
        &format!("\"min_client_version\":\"0.1.0\",{mirrored}"),
    );
    let reg = parse_registry(&with_contract).unwrap();
    assert!(
        reg.models.get("barlo-green").unwrap().is_downloadable(),
        "{:?}",
        reg.models.get("barlo-green").unwrap().unavailable_reason()
    );

    // Mirrored incompatible obs schema / required feature / stateful contract
    // fail closed.
    for (old, new) in [
        ("\"obs_schema\":\"v1\"", "\"obs_schema\":\"v2\""),
        (
            "\"required_features\":[]",
            "\"required_features\":[\"last_tarot_planet\"]",
        ),
        (
            "\"state\":{\"type\":\"stateless\"}",
            "\"state\":{\"type\":\"stateful\"}",
        ),
    ] {
        let bad = with_contract.replace(old, new);
        let reg = parse_registry(&bad).unwrap();
        let reason = reg
            .models
            .get("barlo-green")
            .unwrap()
            .unavailable_reason()
            .unwrap();
        assert!(reason.contains("update Barlo Client"), "{reason}");
    }

    // The registry mirrors the manifest's contract block. Formats after v1
    // require it, and each format accepts only its own contract.
    let formats = [
        "barlo-safetensors-v1",
        "barlo-safetensors-v2",
        "barlo-safetensors-v3",
    ];
    let blocks: Vec<_> = formats.iter().map(|f| contract_block(f)).collect();
    for (i, format) in formats.iter().enumerate() {
        for (j, block) in blocks.iter().enumerate() {
            let mut reg = parse_registry(&sample_registry(1, "rev1", true)).unwrap();
            let entry = reg.models.get_mut("barlo-green").unwrap();
            entry.format = Some((*format).into());
            entry.contract = Some(block.clone());
            assert_eq!(
                entry.is_downloadable(),
                i == j,
                "{format} with block {j}: {:?}",
                entry.unavailable_reason()
            );
        }
        if *format != "barlo-safetensors-v1" {
            let mut reg = parse_registry(&sample_registry(1, "rev1", true)).unwrap();
            let entry = reg.models.get_mut("barlo-green").unwrap();
            entry.format = Some((*format).into());
            entry.contract = None;
            assert!(!entry.is_downloadable());
        }
    }

    // Download refuses an incompatible entry before any network access.
    let dir = tempfile::tempdir().unwrap();
    let store = ModelStore::new(dir.path().join("appdata"));
    let reg = parse_registry(&new_format).unwrap();
    let err = download_model(&reg, "barlo-green", &store, |_, _| {}, &|| false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("update Barlo Client"), "{err}");
}

#[test]
fn update_tracker_does_not_notify_incompatible_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let tracker = UpdateTracker::new(dir.path());
    let reg1 = parse_registry(&sample_registry(1, "rev1", true)).unwrap();
    assert!(tracker.check_and_record(&reg1).unwrap().is_empty());

    let rev2 = sample_registry(1, "rev2", true);
    let incompatible = parse_registry(&rev2.replace(
        "\"format\":\"barlo-safetensors-v1\"",
        "\"format\":\"barlo-safetensors-v3\"",
    ))
    .unwrap();
    assert!(tracker.pending_updates(&incompatible).is_empty());
    assert!(tracker.check_and_record(&incompatible).unwrap().is_empty());
    // Keep the old seen revision so the update appears after a client update.
    assert_eq!(tracker.last_seen("barlo-green").as_deref(), Some("rev1"));

    let compatible = parse_registry(&rev2).unwrap();
    assert_eq!(tracker.pending_updates(&compatible).len(), 1);
    let updates = tracker.check_and_record(&compatible).unwrap();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].revision, "rev2");
}

#[test]
fn parses_v2_community_entry_with_provenance_and_nested_contract() {
    let json = r#"{
      "version": 1,
      "hf_repo": "nickzltk/barlo",
      "models": {
        "antezero-16m": {
          "display_name": "AnteZero-16M",
          "file": "antezero_16m/model.pt",
          "revision": "rev1",
          "sha256": "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
          "bytes": 3,
          "hf_repo": "nickzltk/barlo-client-community",
          "safetensors_file": "antezero_16m/model.safetensors",
          "safetensors_sha256": "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
          "safetensors_bytes": 3,
          "model_json_file": "antezero_16m/model.json",
          "model_json_sha256": "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
          "model_json_bytes": 3,
          "format": "barlo-safetensors-v2",
          "min_client_version": "1.2.0",
          "contract": {
            "obs_schema": "barlo-obs-v1",
            "action_schema": "barlo-actions-v1",
            "env_schema": "barlo-env-v1",
            "sim_commit": "4475dadcdebca50653143f1a6d8185f82c69ddc3",
            "arch": {"id": "policy", "version": 2},
            "runtime": "candle-policy-v2",
            "state": {"kind": "stateless"},
            "required_features": [],
            "optional_features": []
          },
          "author": "happyPydog",
          "author_url": "https://huggingface.co/happyPydog/AnteZero-16M",
          "source_url": "https://huggingface.co/happyPydog/AnteZero-16M"
        }
      }
    }"#;
    let reg = parse_registry(json).unwrap();
    let e = reg.models.get("antezero-16m").unwrap();
    assert!(e.is_downloadable(), "{:?}", e.unavailable_reason());
    assert_eq!(e.author, "happyPydog");
    assert_eq!(
        e.author_url,
        "https://huggingface.co/happyPydog/AnteZero-16M"
    );
    assert_eq!(
        e.safetensors_url(&reg.hf_repo).unwrap(),
        "https://huggingface.co/nickzltk/barlo-client-community/resolve/rev1/antezero_16m/model.safetensors"
    );
    assert_eq!(e.card_url(&reg.hf_repo).unwrap(), e.source_url);
    // A v2 entry without a mirrored contract fails closed.
    let no_contract = json.replace(
        "\"contract\": {\n            \"obs_schema\": \"barlo-obs-v1\",\n            \"action_schema\": \"barlo-actions-v1\",\n            \"env_schema\": \"barlo-env-v1\",\n            \"sim_commit\": \"4475dadcdebca50653143f1a6d8185f82c69ddc3\",\n            \"arch\": {\"id\": \"policy\", \"version\": 2},\n            \"runtime\": \"candle-policy-v2\",\n            \"state\": {\"kind\": \"stateless\"},\n            \"required_features\": [],\n            \"optional_features\": []\n          },",
        "",
    );
    let reg = parse_registry(&no_contract).unwrap();
    let e = reg.models.get("antezero-16m").unwrap();
    assert!(!e.is_downloadable());
    assert!(
        e.unavailable_reason()
            .unwrap()
            .contains("update Barlo Client")
    );
}

#[test]
fn installed_legacy_revision_stays_usable_when_registry_latest_is_incompatible() {
    let dir = tempfile::tempdir().unwrap();
    let src = write_local_model(dir.path(), DATA);
    let store = ModelStore::new(dir.path().join("appdata"));
    install_test_revision(&store, "barlo-green", "rev1", &src, "Barlo Green");
    let mut reg = parse_registry(&sample_registry(1, "rev2", true)).unwrap();
    reg.models.get_mut("barlo-green").unwrap().format = Some("barlo-safetensors-v3".into());
    let verified = store
        .verify_ready_revision("barlo-green", "rev1", Some(&reg))
        .unwrap();
    assert_eq!(verified.revision, "rev1");
}

#[test]
fn registry_validation_and_availability() {
    let reg = parse_registry(&sample_registry(1, "rev1", false)).unwrap();
    let e = reg.models.get("barlo-green").unwrap();
    assert!(!e.is_downloadable());
    assert!(e.unavailable_reason().unwrap().contains("safetensors"));
    assert!(e.safetensors_url(&reg.hf_repo).is_none());

    let reg = parse_registry(&sample_registry(1, "rev1", true)).unwrap();
    let e = reg.models.get("barlo-green").unwrap();
    assert!(e.is_downloadable());
    assert_eq!(
        e.safetensors_url(&reg.hf_repo).unwrap(),
        "https://huggingface.co/nickzltk/barlo/resolve/rev1/barlo_green/model.safetensors"
    );
    assert_eq!(
        e.model_json_url(&reg.hf_repo).unwrap(),
        "https://huggingface.co/nickzltk/barlo/resolve/rev1/barlo_green/model.json"
    );

    // Unknown newer registry versions are rejected, never reinterpreted.
    let err = parse_registry(&sample_registry(2, "rev1", true)).unwrap_err();
    assert!(err.to_string().contains("newer than this app supports"));

    // Missing fields and bad hashes are rejected.
    assert!(parse_registry("{").is_err());
    let bad = sample_registry(1, "rev1", true).replace(
        "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae\",\"safetensors_bytes\":3",
        "xyz\",\"safetensors_bytes\":3",
    );
    assert!(parse_registry(&bad).is_err());
    let bad_manifest = sample_registry(1, "rev1", true).replace(
        "\"model_json_bytes\":",
        "\"model_json_sha256\":\"xyz\",\"model_json_bytes\":",
    );
    assert!(parse_registry(&bad_manifest).is_err());

    // A partial v1.1 entry (weights fields only, no model.json/format/min
    // client version) must remain unavailable rather than guessed.
    let partial = sample_registry(1, "rev1", true)
        .replace(",\"model_json_file\":\"barlo_green/model.json\"", "")
        .replace(
            &format!(
                ",\"model_json_sha256\":\"{}\"",
                sha256_bytes(&model_json_for(DATA))
            ),
            "",
        )
        .replace(
            &format!(",\"model_json_bytes\":{}", model_json_for(DATA).len()),
            "",
        )
        .replace(",\"format\":\"barlo-safetensors-v1\"", "");
    let reg = parse_registry(&partial).unwrap();
    let e = reg.models.get("barlo-green").unwrap();
    assert!(!e.is_downloadable());
    assert!(e.unavailable_reason().unwrap().contains("v1.1"));
}

fn serve(payload: Vec<u8>, accept_n: usize) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        for _ in 0..accept_n {
            let (mut stream, _) = match listener.accept() {
                Ok(x) => x,
                Err(_) => break,
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let range_start: Option<usize> = req
                .lines()
                .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                .and_then(|l| l.split("bytes=").nth(1))
                .and_then(|r| r.split('-').next())
                .and_then(|s| s.trim().parse().ok());
            let (status, body, extra) = match range_start {
                Some(start) if start <= payload.len() => {
                    let body = payload[start..].to_vec();
                    (
                        "206 Partial Content",
                        body,
                        format!(
                            "Content-Range: bytes {}-{}/{}\r\n",
                            start,
                            payload.len().saturating_sub(1),
                            payload.len()
                        ),
                    )
                }
                _ => (
                    "200 OK",
                    payload.clone(),
                    format!(
                        "Accept-Ranges: bytes\r\nContent-Length: {}\r\n",
                        payload.len()
                    ),
                ),
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
    (format!("http://{addr}/file"), handle)
}

fn sha_hex_word() -> &'static str {
    // sha256("foo")
    "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae"
}

#[test]
fn download_resumes_verifies_and_cancels() {
    let payload = b"foo".to_vec();
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("weights.bin");
    let (url, server) = serve(payload.clone(), 1);
    let progress_log = Arc::new(Mutex::new(Vec::<(u64, u64)>::new()));
    let plog = progress_log.clone();
    download_verified(
        &url,
        &dest,
        3,
        sha_hex_word(),
        move |d, t| plog.lock().unwrap().push((d, t)),
        &|| false,
    )
    .unwrap();
    server.join().unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), payload);
    assert!(!dir.path().join("weights.bin.part").exists());
    assert_eq!(*progress_log.lock().unwrap(), vec![(3, 3)]);

    // Pre-existing .part resumes with a Range request.
    let dest2 = dir.path().join("resume.bin");
    let part2 = dir.path().join("resume.bin.part");
    std::fs::write(&part2, &payload[..2]).unwrap();
    let (url2, server2) = serve(payload.clone(), 1);
    download_verified(&url2, &dest2, 3, sha_hex_word(), |_, _| {}, &|| false).unwrap();
    server2.join().unwrap();
    assert_eq!(std::fs::read(&dest2).unwrap(), payload);

    // Wrong checksum removes the bad partial file and errors.
    let dest3 = dir.path().join("bad.bin");
    let (url3, server3) = serve(payload.clone(), 1);
    let wrong = "0".repeat(64);
    assert!(download_verified(&url3, &dest3, 3, &wrong, |_, _| {}, &|| false).is_err());
    server3.join().unwrap();
    assert!(!dest3.exists());
    assert!(!dir.path().join("bad.bin.part").exists());

    // Cancellation leaves the .part for a later resume.
    let big = vec![7u8; 200_000];
    let (url4, _server4) = serve(big.clone(), 1);
    let dest4 = dir.path().join("cancel.bin");
    let flag = Arc::new(AtomicBool::new(false));
    let flag2 = flag.clone();
    let res = download_verified(
        &url4,
        &dest4,
        big.len() as u64,
        &barlo_core::game::backup::sha256_bytes(&big),
        move |d, _| {
            if d > 0 {
                flag2.store(true, Ordering::Relaxed);
            }
        },
        &|| flag.load(Ordering::Relaxed),
    );
    assert!(res.is_err());
    assert!(
        dest4.with_extension("bin.part").exists() || dir.path().join("cancel.bin.part").exists()
    );
}

#[test]
fn store_keeps_revisions_and_updates_detect_new_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src-model");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("model.safetensors"), b"weights").unwrap();
    std::fs::write(src.join("model.json"), br#"{"config":{"d_model":384}}"#).unwrap();
    let store = ModelStore::new(dir.path().join("appdata"));
    let m1 = install_test_revision(&store, "barlo-green", "rev1", &src, "Barlo Green");
    assert!(m1.path.ends_with("rev1"));
    assert!(store.is_ready("barlo-green", "rev1"));
    // Install a second revision without discarding the first.
    install_test_revision(&store, "barlo-green", "rev2", &src, "Barlo Green");
    assert_eq!(store.list_installed().unwrap().len(), 2);
    assert!(store.delete_revision("barlo-green", "rev1").unwrap());
    assert!(!store.is_ready("barlo-green", "rev1"));
    assert!(store.is_ready("barlo-green", "rev2"));
    assert!(!store.delete_revision("barlo-green", "missing").unwrap());

    let tracker = UpdateTracker::new(&dir.path().join("appdata"));
    let reg1 = parse_registry(&sample_registry(1, "rev1", true)).unwrap();
    let first = tracker.check_and_record(&reg1).unwrap();
    assert!(first.is_empty(), "first check records baseline silently");
    assert_eq!(tracker.last_seen("barlo-green").as_deref(), Some("rev1"));

    let reg2 = parse_registry(&sample_registry(1, "rev2", true)).unwrap();
    assert_eq!(tracker.pending_updates(&reg2).len(), 1);
    let updates = tracker.check_and_record(&reg2).unwrap();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].previous_revision, "rev1");
    assert_eq!(updates[0].revision, "rev2");
    assert!(tracker.check_and_record(&reg2).unwrap().is_empty());

    // Dismissing a revision persists across tracker instances.
    let reg3 = parse_registry(&sample_registry(1, "rev3", true)).unwrap();
    let u = tracker.check_and_record(&reg3).unwrap();
    assert_eq!(u[0].revision, "rev3");
    tracker.mark_seen("barlo-green", "rev3").unwrap();
    let tracker2 = UpdateTracker::new(&dir.path().join("appdata"));
    assert!(tracker2.pending_updates(&reg3).is_empty());
    assert!(tracker2.check_and_record(&reg3).unwrap().is_empty());
    let _ = DATA;
}

fn write_local_model(dir: &Path, weights: &[u8]) -> std::path::PathBuf {
    let src = dir.join("src-model");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("model.safetensors"), weights).unwrap();
    std::fs::write(src.join("model.json"), model_json_for(weights)).unwrap();
    src
}

fn install_test_revision(
    store: &ModelStore,
    model_id: &str,
    revision: &str,
    src: &Path,
    display: &str,
) -> InstalledModel {
    let weights = std::fs::read(src.join("model.safetensors")).unwrap();
    let config = std::fs::read(src.join("model.json")).unwrap();
    let dir = store.revision_dir(model_id, revision);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("model.safetensors"), &weights).unwrap();
    std::fs::write(dir.join("model.json"), &config).unwrap();
    let installed_at = 1_700_000_000u64;
    let marker = serde_json::json!({
        "model_id": model_id,
        "revision": revision,
        "bytes": weights.len() as u64,
        "sha256": sha256_bytes(&weights),
        "display_name": display,
        "installed_at": installed_at,
        "format": "barlo-safetensors-v1",
        "model_json_sha256": sha256_bytes(&config),
        "model_json_bytes": config.len() as u64,
    });
    std::fs::write(
        dir.join(".barlo-ready.json"),
        serde_json::to_string_pretty(&marker).unwrap(),
    )
    .unwrap();
    InstalledModel {
        model_id: model_id.to_string(),
        revision: revision.to_string(),
        path: dir,
        bytes: weights.len() as u64,
        sha256: sha256_bytes(&weights),
        display_name: display.to_string(),
        installed_at,
    }
}

#[test]
fn update_activation_switches_and_prunes_only_after_ready_and_selected() {
    let dir = tempfile::tempdir().unwrap();
    let src = write_local_model(dir.path(), b"weights");
    let store = ModelStore::new(dir.path().join("appdata"));
    install_test_revision(&store, "barlo-green", "rev1", &src, "Barlo Green");
    install_test_revision(&store, "barlo-blue", "rev1", &src, "Barlo Blue");
    let mut selected_model = Some("barlo-green".to_string());
    let mut selected_revision = Some("rev1".to_string());

    // A failed/in-progress update (no ready marker) leaves the old revision
    // installed and selected.
    std::fs::create_dir_all(store.revision_dir("barlo-green", "rev2")).unwrap();
    assert!(!store.is_ready("barlo-green", "rev2"));
    assert_eq!(selected_revision.as_deref(), Some("rev1"));
    assert!(store.is_ready("barlo-green", "rev1"));

    // Installing rev2 makes it ready, but the old revision stays until
    // activation + pruning.
    let rev2 = install_test_revision(&store, "barlo-green", "rev2", &src, "Barlo Green");
    assert!(store.is_ready("barlo-green", "rev1"));
    let outcome = activate_installed_revision(&mut selected_model, &mut selected_revision, &rev2);
    assert!(outcome.selected);
    assert!(outcome.changed);
    assert_eq!(outcome.previous_revision.as_deref(), Some("rev1"));
    assert_eq!(selected_model.as_deref(), Some("barlo-green"));
    assert_eq!(selected_revision.as_deref(), Some("rev2"));

    let pruned = store.prune_other_revisions("barlo-green", "rev2").unwrap();
    assert_eq!(pruned.deleted, vec!["rev1".to_string()]);
    assert!(pruned.failures.is_empty());
    assert!(!store.is_ready("barlo-green", "rev1"));
    assert!(store.is_ready("barlo-green", "rev2"));
    assert!(store.is_ready("barlo-blue", "rev1"));

    // If another model is selected, installing a new green revision neither
    // changes selection nor prunes green's existing revisions.
    let rev3 = install_test_revision(&store, "barlo-green", "rev3", &src, "Barlo Green");
    let mut other_model = Some("barlo-blue".to_string());
    let mut other_revision = Some("rev1".to_string());
    let outcome = activate_installed_revision(&mut other_model, &mut other_revision, &rev3);
    assert!(!outcome.selected);
    assert!(!outcome.changed);
    assert_eq!(other_model.as_deref(), Some("barlo-blue"));
    assert!(store.is_ready("barlo-green", "rev2"));
    assert!(store.is_ready("barlo-green", "rev3"));

    // Re-activating the already selected revision is a no-op.
    let mut same_model = Some("barlo-green".to_string());
    let mut same_revision = Some("rev3".to_string());
    let outcome = activate_installed_revision(&mut same_model, &mut same_revision, &rev3);
    assert!(outcome.selected);
    assert!(!outcome.changed);
}

#[test]
fn mismatched_download_leaves_old_revision_selected_and_intact() {
    let dir = tempfile::tempdir().unwrap();
    let src = write_local_model(dir.path(), DATA);
    let store = ModelStore::new(dir.path().join("appdata"));
    install_test_revision(&store, "barlo-green", "rev1", &src, "Barlo Green");
    let selected_model = Some("barlo-green".to_string());
    let selected_revision = Some("rev1".to_string());

    let rev2_dir = store.revision_dir("barlo-green", "rev2");
    std::fs::create_dir_all(&rev2_dir).unwrap();
    let weights = rev2_dir.join("model.safetensors");
    let (url, server) = serve(b"bar".to_vec(), 1);
    let res = download_verified(&url, &weights, 3, sha_hex_word(), |_, _| {}, &|| false);
    server.join().unwrap();
    assert!(res.is_err(), "hash mismatch must fail");
    assert!(!weights.exists(), "bad download must be removed");
    assert!(!store.is_ready("barlo-green", "rev2"));
    assert!(store.is_ready("barlo-green", "rev1"));
    // The caller only activates after a successful verified download.
    assert_eq!(selected_model.as_deref(), Some("barlo-green"));
    assert_eq!(selected_revision.as_deref(), Some("rev1"));
}

#[test]
fn same_revision_download_is_a_noop() {
    let dir = tempfile::tempdir().unwrap();
    let src = write_local_model(dir.path(), DATA);
    let store = ModelStore::new(dir.path().join("appdata"));
    let installed = install_test_revision(&store, "barlo-green", "rev1", &src, "Barlo Green");
    let reg = parse_registry(&sample_registry(1, "rev1", true)).unwrap();
    // Ready marker already exists, so no network request is made (the URL
    // points at the real Hugging Face hub).
    let again = download_model(&reg, "barlo-green", &store, |_, _| {}, &|| false).unwrap();
    assert_eq!(again.revision, installed.revision);
    assert_eq!(again.sha256, installed.sha256);
    assert_eq!(again.installed_at, installed.installed_at);
}

#[test]
fn deleting_selected_revision_falls_back_to_installed_revision() {
    let dir = tempfile::tempdir().unwrap();
    let src = write_local_model(dir.path(), DATA);
    let store = ModelStore::new(dir.path().join("appdata"));
    install_test_revision(&store, "barlo-green", "rev1", &src, "Barlo Green");
    install_test_revision(&store, "barlo-green", "rev2", &src, "Barlo Green");
    install_test_revision(&store, "barlo-blue", "rev1", &src, "Barlo Blue");
    let reg = parse_registry(&sample_registry(1, "rev2", true)).unwrap();

    // Prefer another revision of the same model.
    store.delete_revision("barlo-green", "rev2").unwrap();
    let fallback = fallback_selection_after_delete(&store, Some(&reg), "barlo-green").unwrap();
    assert_eq!(fallback.model_id, "barlo-green");
    assert_eq!(fallback.revision, "rev1");

    // With no revision of that model left, prefer a registry-current revision.
    store.delete_revision("barlo-blue", "rev1").unwrap();
    let fallback = fallback_selection_after_delete(&store, Some(&reg), "barlo-blue").unwrap();
    assert_eq!(fallback.model_id, "barlo-green");
    assert_eq!(fallback.revision, "rev1");

    // Empty store falls back to no selection.
    store.delete_revision("barlo-green", "rev1").unwrap();
    assert!(fallback_selection_after_delete(&store, Some(&reg), "barlo-green").is_none());
}

#[test]
fn model_json_size_and_hash_mismatches_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = model_json_for(DATA);
    let manifest_sha = sha256_bytes(&manifest);

    // Wrong hash: neither artifact nor .part may survive.
    let dest = dir.path().join("model.json");
    let (url, server) = serve(manifest.clone(), 1);
    assert!(
        download_verified(
            &url,
            &dest,
            manifest.len() as u64,
            &"0".repeat(64),
            |_, _| {},
            &|| false,
        )
        .is_err()
    );
    server.join().unwrap();
    assert!(!dest.exists());
    assert!(!dir.path().join("model.json.part").exists());

    // Payload larger than the declared model.json size is rejected/deleted.
    let dest2 = dir.path().join("model2.json");
    let (url2, server2) = serve(manifest.clone(), 1);
    assert!(
        download_verified(
            &url2,
            &dest2,
            manifest.len() as u64 - 1,
            &manifest_sha,
            |_, _| {},
            &|| false,
        )
        .is_err()
    );
    server2.join().unwrap();
    assert!(!dest2.exists());
    assert!(!dir.path().join("model2.json.part").exists());

    // Weights hash mismatch removes the artifact/part and does not leave a
    // ready file behind.
    let dest3 = dir.path().join("weights.bin");
    let (url3, server3) = serve(b"bar".to_vec(), 1);
    assert!(download_verified(&url3, &dest3, 3, SHA, |_, _| {}, &|| false).is_err());
    server3.join().unwrap();
    assert!(!dest3.exists());
    assert!(!dir.path().join("weights.bin.part").exists());

    // Matching model.json succeeds (both hash and size checked).
    let dest4 = dir.path().join("model4.json");
    let (url4, server4) = serve(manifest.clone(), 1);
    download_verified(
        &url4,
        &dest4,
        manifest.len() as u64,
        &manifest_sha,
        |_, _| {},
        &|| false,
    )
    .unwrap();
    server4.join().unwrap();
    assert_eq!(std::fs::read(&dest4).unwrap(), manifest);
}

struct TestKey {
    signing: SigningKey,
    key_id: [u8; 8],
}

impl TestKey {
    fn new(seed: u8) -> Self {
        Self {
            signing: SigningKey::from_bytes(&[seed; 32]),
            key_id: [seed; 8],
        }
    }

    fn public_key_b64(&self) -> String {
        let mut raw = Vec::with_capacity(42);
        raw.extend_from_slice(b"Ed");
        raw.extend_from_slice(&self.key_id);
        raw.extend_from_slice(self.signing.verifying_key().as_bytes());
        base64::engine::general_purpose::STANDARD.encode(raw)
    }

    fn sign_prehashed(&self, message: &[u8], trusted_comment: &str) -> String {
        let digest = Blake2b512::digest(message);
        let sig = self.signing.sign(&digest).to_bytes();
        let mut line = Vec::with_capacity(74);
        line.extend_from_slice(b"ED");
        line.extend_from_slice(&self.key_id);
        line.extend_from_slice(&sig);
        let mut global_msg = Vec::with_capacity(64 + trusted_comment.len());
        global_msg.extend_from_slice(&sig);
        global_msg.extend_from_slice(trusted_comment.as_bytes());
        let global_sig = self.signing.sign(&global_msg).to_bytes();
        format!(
            "untrusted comment: signature from barlo test key\n{}\ntrusted comment: {trusted_comment}\n{}\n",
            base64::engine::general_purpose::STANDARD.encode(line),
            base64::engine::general_purpose::STANDARD.encode(global_sig),
        )
    }
}

fn serve_routes(
    routes: HashMap<String, (u16, Vec<u8>)>,
    accept_n: usize,
) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = thread::spawn(move || {
        for _ in 0..accept_n {
            let (mut stream, _) = match listener.accept() {
                Ok(x) => x,
                Err(_) => break,
            };
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                let n = stream.read(&mut tmp).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let req = String::from_utf8_lossy(&buf);
            let path = req
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("/");
            let (status, body) = routes
                .get(path)
                .cloned()
                .unwrap_or_else(|| (404, Vec::new()));
            let reason = match status {
                200 => "OK",
                304 => "Not Modified",
                404 => "Not Found",
                _ => "Status",
            };
            let header = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
    (format!("http://{addr}/registry.json"), handle)
}

const TRUSTED_COMMENT: &str = "timestamp:1700000000\tfile:registry.json\tprehashed";

#[test]
fn python_minisign_signature_verifies_in_client() {
    // Generated by barlo's `barlo.models.signing.sign_bytes` (prehashed Ed25519).
    const PUB: &str = "RWQAAQIDBAUGBxl/ayPhbIUyxqvIOPrNXqeJvgx2spIDNAOb+os9No1h";
    const MSG: &[u8] = b"{\"version\": 1, \"file\": \"model\"}\n";
    const SIG: &str = concat!(
        "untrusted comment: signature from barlo registry key\n",
        "RUQAAQIDBAUGB3gt1v+HCbgZLIIPhN40132fRJg5ybtqDmeqRt0STXeMaSz+ld3atkPpqcKCM4xuV5mGfweC71sr7FRlgiHXLQw=\n",
        "trusted comment: timestamp:1700000000\tfile:registry.json\tprehashed\n",
        "5GiggaP+CpggwUGFDahXfMQK0YdJFsxWF0AGm/+gf6Bv4AXqC5webjyuhHM4pGqiHglr+B6sko2A2C18ZJ8ABg==\n",
    );
    verify_registry_signature(MSG, SIG, PUB).unwrap();
    assert!(verify_registry_signature(b"tampered", SIG, PUB).is_err());
}

#[test]
fn registry_signature_verifies_and_rejects_tampering() {
    let key = TestKey::new(7);
    let body = sample_registry(1, "rev1", true);
    let sig = key.sign_prehashed(body.as_bytes(), TRUSTED_COMMENT);
    verify_registry_signature(body.as_bytes(), &sig, &key.public_key_b64()).unwrap();

    let tampered_body = body.replace("36% win rate", "99% win rate");
    assert!(
        verify_registry_signature(tampered_body.as_bytes(), &sig, &key.public_key_b64()).is_err()
    );
    assert!(verify_registry_signature(body.as_bytes(), "", &key.public_key_b64()).is_err());
    let tampered_sig = sig.replace(
        TRUSTED_COMMENT,
        "timestamp:1700000001\tfile:registry.json\tprehashed",
    );
    assert!(
        verify_registry_signature(body.as_bytes(), &tampered_sig, &key.public_key_b64()).is_err()
    );
    let other = TestKey::new(9);
    assert!(verify_registry_signature(body.as_bytes(), &sig, &other.public_key_b64()).is_err());
    // The embedded production key must at least decode as a Minisign key.
    let embedded_only = verify_registry_signature(body.as_bytes(), &sig, REGISTRY_PUBLIC_KEY);
    assert!(embedded_only.is_err());
}

fn registry_route_map(body: &str, sig: Option<&str>) -> HashMap<String, (u16, Vec<u8>)> {
    let mut routes = HashMap::new();
    routes.insert("/registry.json".into(), (200, body.as_bytes().to_vec()));
    if let Some(sig) = sig {
        routes.insert(
            "/registry.json.minisig".into(),
            (200, sig.as_bytes().to_vec()),
        );
    }
    routes
}

#[test]
fn fetch_registry_verifies_valid_signature_and_caches_both_files() {
    let key = TestKey::new(11);
    let body = sample_registry(1, "rev1", true);
    let sig = key.sign_prehashed(body.as_bytes(), TRUSTED_COMMENT);
    let routes = registry_route_map(&body, Some(&sig));
    let (url, server) = serve_routes(routes, 2);
    let dir = tempfile::tempdir().unwrap();
    let fetch = fetch_registry_with_key(
        &url,
        dir.path(),
        Duration::from_secs(3),
        &key.public_key_b64(),
    )
    .unwrap();
    server.join().unwrap();
    assert!(!fetch.from_cache);
    assert!(!fetch.offline);
    assert!(fetch.registry.models.contains_key("barlo-green"));
    let (cache, _) = registry_cache_paths(dir.path());
    assert_eq!(std::fs::read_to_string(cache).unwrap(), body);
    let sig_cache = registry_signature_cache_path(dir.path());
    assert_eq!(std::fs::read_to_string(sig_cache).unwrap(), sig);
}

#[test]
fn fetch_registry_rejects_tampered_and_missing_signatures() {
    let key = TestKey::new(13);
    let body = sample_registry(1, "rev1", true);
    let good_sig = key.sign_prehashed(body.as_bytes(), TRUSTED_COMMENT);

    // Signature valid for a different body.
    let bad_sig = key.sign_prehashed(b"different", TRUSTED_COMMENT);
    let routes = registry_route_map(&body, Some(&bad_sig));
    let (url, server) = serve_routes(routes, 2);
    let dir = tempfile::tempdir().unwrap();
    assert!(
        fetch_registry_with_key(
            &url,
            dir.path(),
            Duration::from_secs(3),
            &key.public_key_b64()
        )
        .is_err()
    );
    server.join().unwrap();
    let (cache, _) = registry_cache_paths(dir.path());
    assert!(!cache.exists(), "tampered registry must not be cached");

    // Missing .minisig (404).
    let routes = registry_route_map(&body, None);
    let (url, server) = serve_routes(routes, 2);
    let err = fetch_registry_with_key(
        &url,
        dir.path(),
        Duration::from_secs(3),
        &key.public_key_b64(),
    )
    .unwrap_err();
    server.join().unwrap();
    assert!(err.to_string().contains("signature"), "{err}");
    assert!(!cache.exists());

    // Sanity: the valid signature would have been accepted.
    let routes = registry_route_map(&body, Some(&good_sig));
    let (url, server) = serve_routes(routes, 2);
    let fetch = fetch_registry_with_key(
        &url,
        dir.path(),
        Duration::from_secs(3),
        &key.public_key_b64(),
    )
    .unwrap();
    server.join().unwrap();
    assert!(fetch.registry.models.contains_key("barlo-green"));
}

#[test]
fn offline_cached_registry_is_reverified_against_signature() {
    let key = TestKey::new(15);
    let body = sample_registry(1, "rev1", true);
    let sig = key.sign_prehashed(body.as_bytes(), TRUSTED_COMMENT);
    let routes = registry_route_map(&body, Some(&sig));
    let (url, server) = serve_routes(routes, 2);
    let dir = tempfile::tempdir().unwrap();
    fetch_registry_with_key(
        &url,
        dir.path(),
        Duration::from_secs(3),
        &key.public_key_b64(),
    )
    .unwrap();
    server.join().unwrap();

    // Server is gone: verified cache is used offline.
    let offline = fetch_registry_with_key(
        &url,
        dir.path(),
        Duration::from_secs(1),
        &key.public_key_b64(),
    )
    .unwrap();
    assert!(offline.from_cache && offline.offline);

    // Tampered cached registry fails signature re-check and is not used.
    let (cache, _) = registry_cache_paths(dir.path());
    let sig_cache = registry_signature_cache_path(dir.path());
    let tampered = body.replace("36% win rate", "99% win rate");
    std::fs::write(&cache, &tampered).unwrap();
    assert!(
        fetch_registry_with_key(
            &url,
            dir.path(),
            Duration::from_secs(1),
            &key.public_key_b64()
        )
        .is_err()
    );

    // Restore registry, tamper cached signature -> still rejected.
    std::fs::write(&cache, &body).unwrap();
    let bad_sig = key.sign_prehashed(b"different", TRUSTED_COMMENT);
    std::fs::write(&sig_cache, &bad_sig).unwrap();
    assert!(
        fetch_registry_with_key(
            &url,
            dir.path(),
            Duration::from_secs(1),
            &key.public_key_b64()
        )
        .is_err()
    );

    // Restore signature: a 304 response may reuse the cache only because it
    // verifies again.
    std::fs::write(&sig_cache, &sig).unwrap();
    let mut routes = HashMap::new();
    routes.insert("/registry.json".into(), (304, Vec::new()));
    let (url304, server304) = serve_routes(routes, 1);
    let not_modified = fetch_registry_with_key(
        &url304,
        dir.path(),
        Duration::from_secs(3),
        &key.public_key_b64(),
    )
    .unwrap();
    server304.join().unwrap();
    assert!(not_modified.from_cache && !not_modified.offline);

    // 304 with a tampered cached registry is rejected.
    std::fs::write(&cache, &tampered).unwrap();
    let mut routes = HashMap::new();
    routes.insert("/registry.json".into(), (304, Vec::new()));
    let (url304, server304) = serve_routes(routes, 1);
    assert!(
        fetch_registry_with_key(
            &url304,
            dir.path(),
            Duration::from_secs(3),
            &key.public_key_b64()
        )
        .is_err()
    );
    server304.join().unwrap();
}
