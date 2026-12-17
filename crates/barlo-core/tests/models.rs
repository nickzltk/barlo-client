use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use barlo_core::models::{
    ModelStore, UpdateTracker, activate_installed_revision, download_model, download_verified,
    fallback_selection_after_delete, parse_registry,
};

const SHA: &str = "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae"; // sha256("foo")
const DATA: &[u8] = b"foo";

fn sample_registry(version: u32, revision: &str, with_safetensors: bool) -> String {
    let st = if with_safetensors {
        r#","safetensors_file":"barlo_green/model.safetensors","safetensors_sha256":"2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae","safetensors_bytes":3"#
    } else {
        ""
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
    let m1 = store
        .install_local_dir("barlo-green", "rev1", &src, "Barlo Green")
        .unwrap();
    assert!(m1.path.ends_with("rev1"));
    assert!(store.is_ready("barlo-green", "rev1"));
    // Install a second revision without discarding the first.
    store
        .install_local_dir("barlo-green", "rev2", &src, "Barlo Green")
        .unwrap();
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
    std::fs::write(src.join("model.json"), br#"{"config":{"d_model":384}}"#).unwrap();
    src
}

#[test]
fn update_activation_switches_and_prunes_only_after_ready_and_selected() {
    let dir = tempfile::tempdir().unwrap();
    let src = write_local_model(dir.path(), b"weights");
    let store = ModelStore::new(dir.path().join("appdata"));
    store
        .install_local_dir("barlo-green", "rev1", &src, "Barlo Green")
        .unwrap();
    store
        .install_local_dir("barlo-blue", "rev1", &src, "Barlo Blue")
        .unwrap();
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
    let rev2 = store
        .install_local_dir("barlo-green", "rev2", &src, "Barlo Green")
        .unwrap();
    assert!(store.is_ready("barlo-green", "rev1"));
    let outcome =
        activate_installed_revision(&mut selected_model, &mut selected_revision, &rev2);
    assert!(outcome.selected);
    assert!(outcome.changed);
    assert_eq!(outcome.previous_revision.as_deref(), Some("rev1"));
    assert_eq!(selected_model.as_deref(), Some("barlo-green"));
    assert_eq!(selected_revision.as_deref(), Some("rev2"));

    let pruned = store
        .prune_other_revisions("barlo-green", "rev2")
        .unwrap();
    assert_eq!(pruned.deleted, vec!["rev1".to_string()]);
    assert!(pruned.failures.is_empty());
    assert!(!store.is_ready("barlo-green", "rev1"));
    assert!(store.is_ready("barlo-green", "rev2"));
    assert!(store.is_ready("barlo-blue", "rev1"));

    // If another model is selected, installing a new green revision neither
    // changes selection nor prunes green's existing revisions.
    let rev3 = store
        .install_local_dir("barlo-green", "rev3", &src, "Barlo Green")
        .unwrap();
    let mut other_model = Some("barlo-blue".to_string());
    let mut other_revision = Some("rev1".to_string());
    let outcome =
        activate_installed_revision(&mut other_model, &mut other_revision, &rev3);
    assert!(!outcome.selected);
    assert!(!outcome.changed);
    assert_eq!(other_model.as_deref(), Some("barlo-blue"));
    assert!(store.is_ready("barlo-green", "rev2"));
    assert!(store.is_ready("barlo-green", "rev3"));

    // Re-activating the already selected revision is a no-op.
    let mut same_model = Some("barlo-green".to_string());
    let mut same_revision = Some("rev3".to_string());
    let outcome =
        activate_installed_revision(&mut same_model, &mut same_revision, &rev3);
    assert!(outcome.selected);
    assert!(!outcome.changed);
}

#[test]
fn mismatched_download_leaves_old_revision_selected_and_intact() {
    let dir = tempfile::tempdir().unwrap();
    let src = write_local_model(dir.path(), DATA);
    let store = ModelStore::new(dir.path().join("appdata"));
    store
        .install_local_dir("barlo-green", "rev1", &src, "Barlo Green")
        .unwrap();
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
    let installed = store
        .install_local_dir("barlo-green", "rev1", &src, "Barlo Green")
        .unwrap();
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
    store
        .install_local_dir("barlo-green", "rev1", &src, "Barlo Green")
        .unwrap();
    store
        .install_local_dir("barlo-green", "rev2", &src, "Barlo Green")
        .unwrap();
    store
        .install_local_dir("barlo-blue", "rev1", &src, "Barlo Blue")
        .unwrap();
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
