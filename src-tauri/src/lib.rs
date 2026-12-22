//! Barlo Client — Tauri 2 desktop shell over `barlo-core`.

use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use barlo_core::game::install::{
    LOVELY_VERSION, ModHealth, bundled_mod_hash, install_mod, managed_files as list_managed_files,
    mod_health, uninstall_mod, write_mod_config,
};
use barlo_core::game::paths::macos_lovely_script;
use barlo_core::game::{
    GamePaths, Platform, StateWatcher, WatchEvent, detect_paths, is_supported_version,
};
use barlo_core::inference::engine::validate_input;
use barlo_core::inference::{
    CandleEngine, PolicyInput, Recommendation, StateSummary, decision_fingerprint, decode_state,
};
use barlo_core::logging::FileLogger;
use barlo_core::models::{
    DEFAULT_REGISTRY_URL, InstalledModel, ModelStore, ModelUpdate, Registry, UpdateTracker,
    activate_installed_revision, download_model, fallback_selection_after_delete, fetch_registry,
};
use barlo_core::{CLIENT_VERSION, SUPPORTED_GAME_VERSION};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    game_dir: Option<String>,
    #[serde(default)]
    selected_model: Option<String>,
    #[serde(default)]
    selected_revision: Option<String>,
}

#[derive(Clone)]
struct Latest {
    seq: u64,
    ts: u64,
    profile: Option<String>,
    game_version: Option<String>,
    input: PolicyInput,
    summary: StateSummary,
    stale: bool,
    fingerprint: String,
    decision_fingerprint: String,
    error: Option<String>,
}

struct CachedEngine {
    key: (String, String, PathBuf),
    engine: Arc<CandleEngine>,
}

struct Inner {
    data_dir: PathBuf,
    log: FileLogger,
    store: ModelStore,
    settings: Mutex<Settings>,
    paths: Mutex<Option<GamePaths>>,
    latest: Mutex<Option<Latest>>,
    watch_status: Mutex<String>,
    watch_error: Mutex<Option<String>>,
    registry: Mutex<Option<Registry>>,
    registry_offline: Mutex<bool>,
    registry_error: Mutex<Option<String>>,
    pending_updates: Mutex<Vec<ModelUpdate>>,
    engine: Mutex<Option<CachedEngine>>,
    downloads: Mutex<HashMap<String, Arc<AtomicBool>>>,
    shutdown: AtomicBool,
}

#[derive(Clone)]
struct AppState {
    inner: Arc<Inner>,
}

fn app_data_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_data_dir()
        .unwrap_or_else(|_| dirs_fallback())
}

fn dirs_fallback() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("barlo-client")
}

impl Inner {
    fn new(data_dir: PathBuf) -> Result<Self, String> {
        std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
        let log = FileLogger::new(&data_dir).map_err(|e| e.to_string())?;
        let settings_path = data_dir.join("settings.json");
        let settings: Settings = std::fs::read_to_string(&settings_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let paths = match settings.game_dir.as_deref() {
            Some(p) if !p.is_empty() => detect_paths(Some(std::path::Path::new(p))),
            _ => detect_paths(None),
        };
        let store = ModelStore::new(data_dir.join("models"));
        Ok(Self {
            data_dir,
            log,
            store,
            settings: Mutex::new(settings),
            paths: Mutex::new(paths),
            latest: Mutex::new(None),
            watch_status: Mutex::new("waiting".into()),
            watch_error: Mutex::new(None),
            registry: Mutex::new(None),
            registry_offline: Mutex::new(false),
            registry_error: Mutex::new(None),
            pending_updates: Mutex::new(Vec::new()),
            engine: Mutex::new(None),
            downloads: Mutex::new(HashMap::new()),
            shutdown: AtomicBool::new(false),
        })
    }

    fn save_settings(&self) -> Result<(), String> {
        let settings = self
            .settings
            .lock()
            .map_err(|_| "settings lock poisoned".to_string())?
            .clone();
        std::fs::create_dir_all(&self.data_dir).map_err(|e| e.to_string())?;
        let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        let tmp = self.data_dir.join("settings.json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, self.data_dir.join("settings.json")).map_err(|e| e.to_string())
    }
}

// ---------------------------------------------------------------------------
// Serialisable views for the UI
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct AppInfo {
    version: String,
    supported_game_version: String,
    data_dir: String,
    lovely_version: String,
    bundled_mod_hash: String,
    registry_url: String,
}

#[derive(Serialize)]
struct StateView {
    status: String,
    error: Option<String>,
    summary: Option<StateSummary>,
    seq: Option<u64>,
    ts: Option<u64>,
    profile: Option<String>,
    game_version: Option<String>,
    version_warning: Option<String>,
    stale: bool,
    fingerprint: Option<String>,
    decision_fingerprint: Option<String>,
}

#[derive(Serialize, Clone)]
struct InstalledRevisionView {
    revision: String,
    path: String,
    bytes: u64,
    sha256: String,
    installed_at: u64,
    selected: bool,
    matches_registry: bool,
}

#[derive(Serialize)]
struct ModelCard {
    id: String,
    display_name: String,
    description: String,
    headline: String,
    revision: String,
    role: String,
    decks: serde_json::Value,
    stakes: Vec<u8>,
    downloadable: bool,
    unavailable_reason: Option<String>,
    installed: bool,
    safetensors_sha256: Option<String>,
    safetensors_bytes: Option<u64>,
    hf_card_url: Option<String>,
    selected: bool,
    installed_revisions: Vec<InstalledRevisionView>,
}

#[derive(Serialize)]
struct ManagedFileView {
    path: String,
    managed: bool,
}

#[derive(Serialize)]
struct Dashboard {
    paths: Option<GamePaths>,
    mod_health: Option<ModHealth>,
    managed_files: Vec<ManagedFileView>,
    watch_status: String,
    watch_error: Option<String>,
    models: Vec<ModelCard>,
    selected_model: Option<String>,
    selected_revision: Option<String>,
    pending_updates: Vec<ModelUpdate>,
    registry_offline: bool,
    registry_error: Option<String>,
    has_registry: bool,
}

#[derive(Serialize, Clone)]
struct DownloadProgress {
    model_id: String,
    downloaded: u64,
    total: u64,
    phase: String,
}

#[derive(Serialize)]
struct DownloadResult {
    installed: InstalledModel,
    activated: bool,
    previous_revision: Option<String>,
    pruned_revisions: Vec<String>,
    prune_failures: Vec<String>,
}

#[derive(Serialize)]
struct AskResponse {
    ok: bool,
    recommendation: Option<Recommendation>,
    error_kind: Option<String>,
    error: Option<String>,
}

#[derive(Serialize)]
struct PathsResponse {
    paths: Option<GamePaths>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn effective_selection(
    store: &ModelStore,
    settings: &Settings,
    registry: Option<&Registry>,
) -> Option<(String, String, String, PathBuf)> {
    let installed = store.list_installed().unwrap_or_default();
    let pick = |model_id: &str, revision: Option<&str>| -> Option<InstalledModel> {
        let mut matches: Vec<InstalledModel> = installed
            .iter()
            .filter(|m| m.model_id == model_id && revision.is_none_or(|r| r == m.revision))
            .cloned()
            .collect();
        matches.sort_by_key(|m| std::cmp::Reverse(m.installed_at));
        matches.into_iter().next()
    };
    if let Some(model_id) = settings.selected_model.as_deref()
        && let Some(m) = pick(model_id, settings.selected_revision.as_deref())
    {
        let display = registry
            .and_then(|r| r.models.get(&m.model_id))
            .map(|e| e.display_name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if m.display_name.is_empty() {
                    m.model_id.clone()
                } else {
                    m.display_name.clone()
                }
            });
        return Some((
            m.model_id.clone(),
            m.revision.clone(),
            display,
            m.path.clone(),
        ));
    }
    // Otherwise prefer an installed revision matching the registry's latest.
    if let Some(reg) = registry {
        for (id, entry) in &reg.models {
            if let Some(m) = pick(id, Some(&entry.revision)) {
                return Some((
                    id.clone(),
                    m.revision.clone(),
                    entry.display_name.clone(),
                    m.path.clone(),
                ));
            }
        }
    }
    installed.into_iter().next().map(|m| {
        let display = if m.display_name.is_empty() {
            m.model_id.clone()
        } else {
            m.display_name.clone()
        };
        (
            m.model_id.clone(),
            m.revision.clone(),
            display,
            m.path.clone(),
        )
    })
}

fn state_view(inner: &Inner) -> StateView {
    let status = inner
        .watch_status
        .lock()
        .map(|s| s.clone())
        .unwrap_or_else(|_| "error".into());
    let error = inner.watch_error.lock().ok().and_then(|e| e.clone());
    let latest = inner.latest.lock().ok().and_then(|l| l.clone());
    match latest {
        Some(l) => {
            let version_warning = match l.game_version.as_deref() {
                Some(v) if !is_supported_version(Some(v)) => Some(format!(
                    "Your game reports version {v}; Barlo's simulator is verified against {SUPPORTED_GAME_VERSION}. Advice may be off."
                )),
                _ => None,
            };
            StateView {
                status,
                error: l.error.or(error),
                summary: Some(l.summary),
                seq: Some(l.seq),
                ts: Some(l.ts),
                profile: l.profile,
                game_version: l.game_version,
                version_warning,
                stale: l.stale,
                fingerprint: Some(l.fingerprint),
                decision_fingerprint: Some(l.decision_fingerprint),
            }
        }
        None => StateView {
            status,
            error,
            summary: None,
            seq: None,
            ts: None,
            profile: None,
            game_version: None,
            version_warning: None,
            stale: false,
            fingerprint: None,
            decision_fingerprint: None,
        },
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn watcher_loop(inner: Arc<Inner>) {
    let mut watcher: Option<(PathBuf, StateWatcher)> = None;
    while !inner.shutdown.load(Ordering::Relaxed) {
        let paths = inner.paths.lock().ok().and_then(|p| p.clone());
        match paths {
            None => {
                watcher = None;
                if let Ok(mut w) = inner.watch_status.lock() {
                    *w = "no_game".into();
                }
                if let Ok(mut l) = inner.latest.lock() {
                    *l = None;
                }
            }
            Some(paths) => {
                let state_path = paths.save_dir.join("barlo_state.json");
                let needs_new = watcher.as_ref().is_none_or(|(p, _)| p != &state_path);
                if needs_new {
                    inner.log.log(
                        "info",
                        &format!("watching state file {}", state_path.display()),
                    );
                    watcher = Some((state_path.clone(), StateWatcher::new(state_path)));
                }
                let (_, w) = watcher.as_mut().expect("watcher just created");
                match w.poll() {
                    WatchEvent::Missing => {
                        set_watch(inner.as_ref(), "missing", None);
                        if let Ok(mut l) = inner.latest.lock() {
                            *l = None;
                        }
                    }
                    WatchEvent::Locked => {
                        // Mid-write; leave the previous snapshot intact.
                    }
                    WatchEvent::Unchanged => {
                        let now = now_ms();
                        let mut stale_now = None;
                        if let Ok(mut guard) = inner.latest.lock()
                            && let Some(l) = guard.as_mut()
                        {
                            if l.ts > 0 && now.saturating_sub(l.ts) > 10_000 {
                                l.stale = true;
                                if l.error.is_none() {
                                    l.error = None;
                                }
                            }
                            stale_now = Some(l.stale);
                        }
                        if let Some(stale) = stale_now {
                            let status = if stale { "stale" } else { "ready" };
                            set_watch(inner.as_ref(), status, None);
                        }
                    }
                    WatchEvent::New {
                        envelope,
                        input,
                        stale,
                    } => {
                        if let Err(e) = validate_input(&input) {
                            set_watch(inner.as_ref(), "error", Some(e.to_string()));
                        } else {
                            let mut summary = decode_state(&input);
                            summary.last_tarot_planet = envelope.last_tarot_planet();
                            let mut hasher = std::collections::hash_map::DefaultHasher::new();
                            for v in &input.obs {
                                v.to_bits().hash(&mut hasher);
                            }
                            for v in &input.sel {
                                v.to_bits().hash(&mut hasher);
                            }
                            input.mask.hash(&mut hasher);
                            input.specs.hash(&mut hasher);
                            input.hctx.hash(&mut hasher);
                            let fingerprint = format!("{:016x}", hasher.finish());
                            let decision_fingerprint = decision_fingerprint(&input);
                            let latest = Latest {
                                seq: envelope.seq,
                                ts: envelope.ts,
                                profile: envelope.profile,
                                game_version: envelope.game_version,
                                input,
                                summary,
                                stale,
                                fingerprint,
                                decision_fingerprint,
                                error: None,
                            };
                            *inner.latest.lock().expect("latest lock") = Some(latest);
                            let status = if stale { "stale" } else { "ready" };
                            set_watch(inner.as_ref(), status, None);
                            inner
                                .log
                                .log("info", &format!("new game state seq={}", envelope.seq));
                        }
                    }
                    WatchEvent::Error(msg) => {
                        set_watch(inner.as_ref(), "error", Some(msg));
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn set_watch(inner: &Inner, status: &str, error: Option<String>) {
    if let Ok(mut w) = inner.watch_status.lock() {
        let changed = *w != status;
        *w = status.to_string();
        if changed && status == "error" {
            inner
                .log
                .log("warn", &format!("state watcher: {status} {:?}", error));
        }
    }
    if let Ok(mut e) = inner.watch_error.lock() {
        *e = error;
    }
}

fn refresh_registry_impl(inner: &Arc<Inner>) -> Result<(Registry, bool), String> {
    let result = {
        let data_dir = inner.data_dir.clone();
        fetch_registry(DEFAULT_REGISTRY_URL, &data_dir, Duration::from_secs(15))
    };
    match result {
        Ok(fetch) => {
            let updates = UpdateTracker::new(&inner.data_dir)
                .check_and_record(&fetch.registry)
                .unwrap_or_default();
            *inner.registry.lock().unwrap() = Some(fetch.registry.clone());
            *inner.registry_offline.lock().unwrap() = fetch.offline;
            *inner.registry_error.lock().unwrap() = None;
            {
                let mut pending = inner.pending_updates.lock().unwrap();
                for u in updates {
                    if !pending.iter().any(|p| p.model_id == u.model_id) {
                        pending.push(u);
                    }
                }
            }
            inner.log.log(
                "info",
                &format!(
                    "registry loaded ({} models, offline={})",
                    fetch.registry.models.len(),
                    fetch.offline
                ),
            );
            Ok((fetch.registry, fetch.offline))
        }
        Err(e) => {
            let msg = e.to_string();
            *inner.registry_error.lock().unwrap() = Some(msg.clone());
            inner
                .log
                .log("warn", &format!("registry refresh failed: {msg}"));
            Err(msg)
        }
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

#[tauri::command]
fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        version: CLIENT_VERSION.to_string(),
        supported_game_version: SUPPORTED_GAME_VERSION.to_string(),
        data_dir: state.inner.data_dir.display().to_string(),
        lovely_version: LOVELY_VERSION.into(),
        bundled_mod_hash: bundled_mod_hash(),
        registry_url: DEFAULT_REGISTRY_URL.into(),
    }
}

#[tauri::command]
fn get_state(state: State<'_, AppState>) -> StateView {
    state_view(&state.inner)
}

#[tauri::command]
fn get_dashboard(state: State<'_, AppState>) -> Dashboard {
    let inner = &state.inner;
    let paths = inner.paths.lock().ok().and_then(|p| p.clone());
    let health = paths.as_ref().map(|p| mod_health(p, &inner.data_dir));
    let managed_files = paths
        .as_ref()
        .map(|p| {
            list_managed_files(p, &inner.data_dir)
                .into_iter()
                .map(|(path, managed)| ManagedFileView {
                    path: path.display().to_string(),
                    managed,
                })
                .collect()
        })
        .unwrap_or_default();
    let registry = inner.registry.lock().ok().and_then(|r| r.clone());
    let installed = inner.store.list_installed().unwrap_or_default();
    let settings = inner.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let selection = effective_selection(&inner.store, &settings, registry.as_ref());
    let revision_views =
        |model_id: &str, registry_revision: Option<&str>| -> Vec<InstalledRevisionView> {
            let mut revs: Vec<&InstalledModel> = installed
                .iter()
                .filter(|m| m.model_id == model_id)
                .collect();
            revs.sort_by(|a, b| {
                b.installed_at
                    .cmp(&a.installed_at)
                    .then_with(|| a.revision.cmp(&b.revision))
            });
            revs.into_iter()
                .map(|m| InstalledRevisionView {
                    revision: m.revision.clone(),
                    path: m.path.display().to_string(),
                    bytes: m.bytes,
                    sha256: m.sha256.clone(),
                    installed_at: m.installed_at,
                    selected: selection
                        .as_ref()
                        .is_some_and(|(sid, srev, _, _)| sid == &m.model_id && srev == &m.revision),
                    matches_registry: registry_revision.is_some_and(|rev| rev == m.revision),
                })
                .collect()
        };
    let mut cards: Vec<ModelCard> = Vec::new();
    if let Some(reg) = &registry {
        for (id, e) in &reg.models {
            let revisions = revision_views(id, Some(e.revision.as_str()));
            let selected = revisions.iter().any(|r| r.selected);
            cards.push(ModelCard {
                id: id.clone(),
                display_name: e.display_name.clone(),
                description: e.description.clone(),
                headline: e.headline.clone(),
                revision: e.revision.clone(),
                role: e.role.clone(),
                decks: e.decks.clone(),
                stakes: e.stakes.clone(),
                downloadable: e.is_downloadable(),
                unavailable_reason: e.unavailable_reason(),
                installed: !revisions.is_empty(),
                safetensors_sha256: e.safetensors_sha256.clone(),
                safetensors_bytes: e.safetensors_bytes,
                hf_card_url: e.card_url(&reg.hf_repo),
                selected,
                installed_revisions: revisions,
            });
        }
    }
    // Include installed models not present in the registry (e.g. local/dev
    // builds), grouped per model id with every installed revision.
    let registry_ids: BTreeSet<&str> = registry
        .as_ref()
        .map(|r| r.models.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let local_ids: BTreeSet<String> = installed
        .iter()
        .filter(|m| !registry_ids.contains(m.model_id.as_str()))
        .map(|m| m.model_id.clone())
        .collect();
    for id in local_ids {
        let revisions = revision_views(&id, None);
        let Some(newest) = installed
            .iter()
            .filter(|m| m.model_id == id)
            .max_by(|a, b| {
                a.installed_at
                    .cmp(&b.installed_at)
                    .then_with(|| a.revision.cmp(&b.revision))
            })
        else {
            continue;
        };
        let selected = revisions.iter().any(|r| r.selected);
        cards.push(ModelCard {
            id: id.clone(),
            display_name: if newest.display_name.is_empty() {
                id
            } else {
                newest.display_name.clone()
            },
            description: "Locally installed model.".into(),
            headline: String::new(),
            revision: newest.revision.clone(),
            role: "local".into(),
            decks: serde_json::Value::String("unknown".into()),
            stakes: vec![],
            downloadable: false,
            unavailable_reason: None,
            installed: true,
            safetensors_sha256: Some(newest.sha256.clone()),
            safetensors_bytes: Some(newest.bytes),
            hf_card_url: None,
            selected,
            installed_revisions: revisions,
        });
    }
    Dashboard {
        paths,
        mod_health: health,
        managed_files,
        watch_status: inner
            .watch_status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "waiting".into()),
        watch_error: inner.watch_error.lock().ok().and_then(|e| e.clone()),
        models: cards,
        selected_model: selection.as_ref().map(|s| s.0.clone()),
        selected_revision: selection.as_ref().map(|s| s.1.clone()),
        pending_updates: inner
            .pending_updates
            .lock()
            .map(|u| {
                u.iter()
                    .filter(|u| {
                        registry
                            .as_ref()
                            .and_then(|r| r.models.get(&u.model_id))
                            .is_some_and(|e| e.is_downloadable())
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default(),
        registry_offline: inner.registry_offline.lock().map(|b| *b).unwrap_or(false),
        registry_error: inner.registry_error.lock().ok().and_then(|e| e.clone()),
        has_registry: registry.is_some(),
    }
}

#[tauri::command]
fn refresh_registry(state: State<'_, AppState>) -> Result<Vec<ModelUpdate>, String> {
    refresh_registry_impl(&state.inner)?;
    Ok(state
        .inner
        .pending_updates
        .lock()
        .map(|u| u.clone())
        .unwrap_or_default())
}

#[tauri::command]
fn dismiss_update(state: State<'_, AppState>, model_id: String) -> Result<(), String> {
    let pending = {
        let mut guard = state
            .inner
            .pending_updates
            .lock()
            .map_err(|_| "updates lock poisoned".to_string())?;
        let found = guard
            .iter()
            .find(|u| u.model_id == model_id)
            .map(|u| u.revision.clone());
        guard.retain(|u| u.model_id != model_id);
        found
    };
    if let Some(rev) = pending {
        UpdateTracker::new(&state.inner.data_dir)
            .mark_seen(&model_id, &rev)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn set_game_dir(state: State<'_, AppState>, path: Option<String>) -> Result<PathsResponse, String> {
    let inner = &state.inner;
    let manual = path.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let paths = match manual {
        Some(p) => detect_paths(Some(std::path::Path::new(p))),
        None => detect_paths(None),
    };
    let Some(paths) = paths else {
        return Err(
            "Could not find Balatro there. Pick the folder that contains Balatro.exe / Balatro.app."
                .into(),
        );
    };
    {
        let mut guard = inner
            .settings
            .lock()
            .map_err(|_| "settings lock".to_string())?;
        guard.game_dir = manual.map(|s| s.to_string());
    }
    inner.save_settings()?;
    *inner.paths.lock().map_err(|_| "paths lock".to_string())? = Some(paths.clone());
    inner.log.log(
        "info",
        &format!(
            "game path set: game={} save={} mods={}",
            paths.game_dir.display(),
            paths.save_dir.display(),
            paths.mods_dir.display()
        ),
    );
    Ok(PathsResponse { paths: Some(paths) })
}

fn require_paths(inner: &Inner) -> Result<GamePaths, String> {
    inner
        .paths
        .lock()
        .ok()
        .and_then(|p| p.clone())
        .ok_or_else(|| "Balatro was not found. Choose its folder first.".to_string())
}

#[tauri::command]
fn install_companion_mod(
    state: State<'_, AppState>,
) -> Result<barlo_core::game::install::InstallReport, String> {
    let paths = require_paths(&state.inner)?;
    let report = install_mod(&paths, &state.inner.data_dir).map_err(|e| e.to_string())?;
    state.inner.log.log(
        "info",
        &format!("companion mod installed: {}", report.mod_hash),
    );
    Ok(report)
}

#[tauri::command]
fn uninstall_companion_mod(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let paths = require_paths(&state.inner)?;
    let changed = uninstall_mod(&paths, &state.inner.data_dir).map_err(|e| e.to_string())?;
    state.inner.log.log("info", "companion mod uninstalled");
    Ok(changed
        .into_iter()
        .map(|p| p.display().to_string())
        .collect())
}

#[tauri::command]
fn get_mod_health(state: State<'_, AppState>) -> Option<ModHealth> {
    let paths = state.inner.paths.lock().ok().and_then(|p| p.clone())?;
    Some(mod_health(&paths, &state.inner.data_dir))
}

fn macos_lovely_launch_script(paths: &GamePaths) -> Result<PathBuf, String> {
    if paths.platform != Platform::MacOs {
        return Err("Launching Balatro through Lovely is only available on macOS.".into());
    }
    let script = macos_lovely_script(&paths.game_dir);
    if !script.is_file() {
        return Err(
            "run_lovely_macos.sh was not found in the Balatro folder. Reinstall the companion mod."
                .into(),
        );
    }
    Ok(script)
}

#[tauri::command]
fn launch_game_lovely(state: State<'_, AppState>) -> Result<(), String> {
    let paths = require_paths(&state.inner)?;
    let script = macos_lovely_launch_script(&paths)?;
    std::process::Command::new("/bin/bash")
        .arg(&script)
        .current_dir(&paths.game_dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not launch Balatro: {e}"))?;
    state.inner.log.log(
        "info",
        &format!("launched Balatro via Lovely: {}", script.display()),
    );
    Ok(())
}

#[tauri::command]
async fn download_model_cmd(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
) -> Result<DownloadResult, String> {
    let inner = state.inner.clone();
    let registry = inner
        .registry
        .lock()
        .map_err(|_| "registry lock".to_string())?
        .clone()
        .ok_or_else(|| {
            "The model list has not loaded yet. Check your internet connection and refresh."
                .to_string()
        })?;
    let (source_weights, source_manifest, source_format) = registry
        .models
        .get(&model_id)
        .map(|e| {
            (
                e.safetensors_url(&registry.hf_repo).unwrap_or_default(),
                e.model_json_url(&registry.hf_repo).unwrap_or_default(),
                e.format.clone().unwrap_or_default(),
            )
        })
        .unwrap_or_default();
    let cancel = Arc::new(AtomicBool::new(false));
    inner
        .downloads
        .lock()
        .map_err(|_| "downloads lock".to_string())?
        .insert(model_id.clone(), cancel.clone());
    let model_id_for_thread = model_id.clone();
    let inner_for_thread = inner.clone();
    let app_for_thread = app.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut last_emit = 0u64;
        let model_id_for_progress = model_id_for_thread.clone();
        let res = download_model(
            &registry,
            &model_id_for_thread,
            &inner_for_thread.store,
            |downloaded, total| {
                if downloaded >= total || downloaded.saturating_sub(last_emit) >= 512 * 1024 {
                    last_emit = downloaded;
                    let _ = app_for_thread.emit(
                        "download-progress",
                        DownloadProgress {
                            model_id: model_id_for_progress.clone(),
                            downloaded,
                            total,
                            phase: "weights".into(),
                        },
                    );
                }
            },
            &|| cancel.load(Ordering::Relaxed),
        );
        inner_for_thread
            .downloads
            .lock()
            .ok()
            .map(|mut m| m.remove(&model_id_for_thread));
        res
    })
    .await
    .map_err(|e| format!("download task failed: {e}"))?;
    let installed = match result {
        Ok(installed) => installed,
        Err(e) => {
            inner.log.log(
                "warn",
                &format!(
                    "model download/verification failed: {} source_weights={} source_manifest={} error={}",
                    model_id, source_weights, source_manifest, e
                ),
            );
            return Err(e.to_string());
        }
    };
    inner.log.log(
        "info",
        &format!(
            "model verified: {} @ {} format={} sha256={} bytes={} source_weights={} source_manifest={}",
            installed.model_id,
            installed.revision,
            source_format,
            installed.sha256,
            installed.bytes,
            source_weights,
            source_manifest
        ),
    );
    // The new revision is ready (verified + marker written). Activate it if
    // nothing was selected or this model was already selected.
    let activation = {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock".to_string())?;
        let mut selected_model = settings.selected_model.clone();
        let mut selected_revision = settings.selected_revision.clone();
        let activation =
            activate_installed_revision(&mut selected_model, &mut selected_revision, &installed);
        settings.selected_model = selected_model;
        settings.selected_revision = selected_revision;
        activation
    };
    if activation.changed {
        {
            let mut engine = inner.engine.lock().map_err(|_| "engine lock".to_string())?;
            if let Some(cached) = engine.as_ref()
                && cached.key.0 == installed.model_id
                && cached.key.1 != installed.revision
            {
                *engine = None;
            }
        }
        if let Err(e) = inner.save_settings() {
            inner.log.log(
                "warn",
                &format!("saving selection after install failed: {e}"),
            );
        }
    }
    // New install resolves any pending update for this model.
    {
        let mut pending = inner
            .pending_updates
            .lock()
            .map_err(|_| "updates lock".to_string())?;
        pending.retain(|u| u.model_id != installed.model_id);
    }
    let _ = UpdateTracker::new(&inner.data_dir).mark_seen(&installed.model_id, &installed.revision);

    // Prune superseded revisions only after the new revision is verified and
    // selected. Failures leave the old revision on disk (still listed by the
    // Models UI) and are logged.
    let mut pruned_revisions = Vec::new();
    let mut prune_failures = Vec::new();
    if activation.changed {
        match inner
            .store
            .prune_other_revisions(&installed.model_id, &installed.revision)
        {
            Ok(outcome) => {
                for revision in &outcome.deleted {
                    inner.log.log(
                        "info",
                        &format!(
                            "pruned superseded revision: {} @ {revision}",
                            installed.model_id
                        ),
                    );
                }
                for failure in &outcome.failures {
                    inner.log.log(
                        "warn",
                        &format!(
                            "failed to prune {} @ {}: {}",
                            installed.model_id, failure.revision, failure.error
                        ),
                    );
                    prune_failures.push(format!("{}: {}", failure.revision, failure.error));
                }
                pruned_revisions = outcome.deleted;
            }
            Err(e) => {
                inner.log.log(
                    "warn",
                    &format!(
                        "failed to list installed revisions for {}: {e}",
                        installed.model_id
                    ),
                );
                prune_failures.push(e.to_string());
            }
        }
    }
    Ok(DownloadResult {
        installed,
        activated: activation.changed,
        previous_revision: activation.previous_revision,
        pruned_revisions,
        prune_failures,
    })
}

#[tauri::command]
fn cancel_model_download(state: State<'_, AppState>, model_id: String) -> Result<(), String> {
    if let Some(flag) = state
        .inner
        .downloads
        .lock()
        .map_err(|_| "downloads lock".to_string())?
        .get(&model_id)
    {
        flag.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
fn delete_model(
    state: State<'_, AppState>,
    model_id: String,
    revision: String,
) -> Result<bool, String> {
    let inner = &state.inner;
    let removed = inner
        .store
        .delete_revision(&model_id, &revision)
        .map_err(|e| e.to_string())?;
    {
        let mut engine = inner.engine.lock().map_err(|_| "engine lock".to_string())?;
        if let Some(cached) = engine.as_ref()
            && cached.key.0 == model_id
            && cached.key.1 == revision
        {
            *engine = None;
        }
    }
    let mut selection_changed = false;
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock".to_string())?;
        if settings.selected_model.as_deref() == Some(model_id.as_str())
            && settings.selected_revision.as_deref() == Some(revision.as_str())
        {
            let registry = inner.registry.lock().ok().and_then(|r| r.clone());
            let fallback =
                fallback_selection_after_delete(&inner.store, registry.as_ref(), &model_id);
            settings.selected_model = fallback.as_ref().map(|m| m.model_id.clone());
            settings.selected_revision = fallback.as_ref().map(|m| m.revision.clone());
            selection_changed = true;
        }
    }
    if selection_changed {
        let _ = inner.save_settings();
    }
    inner
        .log
        .log("info", &format!("model deleted: {model_id} @ {revision}"));
    Ok(removed)
}

#[tauri::command]
fn select_model(
    state: State<'_, AppState>,
    model_id: String,
    revision: String,
) -> Result<(), String> {
    let inner = &state.inner;
    if inner.store.ready_model_dir(&model_id, &revision).is_none() {
        return Err("That model revision is not installed.".into());
    }
    let registry = inner.registry.lock().ok().and_then(|r| r.clone());
    if let Err(e) = inner
        .store
        .verify_ready_revision(&model_id, &revision, registry.as_ref())
    {
        inner.log.log(
            "warn",
            &format!("model verification failed before select: {model_id} @ {revision}: {e}"),
        );
        return Err(format!("Model files failed verification: {e}"));
    }
    inner.log.log(
        "info",
        &format!("model selected after verification: {model_id} @ {revision}"),
    );
    {
        let mut settings = inner
            .settings
            .lock()
            .map_err(|_| "settings lock".to_string())?;
        settings.selected_model = Some(model_id);
        settings.selected_revision = Some(revision);
    }
    inner.save_settings()?;
    Ok(())
}

#[tauri::command]
fn ask_barlo(state: State<'_, AppState>) -> AskResponse {
    let inner = &state.inner;
    let paths = inner.paths.lock().ok().and_then(|p| p.clone());
    let Some(_paths) = paths else {
        return AskResponse {
            ok: false,
            recommendation: None,
            error_kind: Some("no_game".into()),
            error: Some("Balatro was not found. Choose its folder in onboarding.".into()),
        };
    };
    let latest = inner.latest.lock().ok().and_then(|l| l.clone());
    let Some(latest) = latest else {
        let status = inner
            .watch_status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "missing".into());
        return AskResponse {
            ok: false,
            recommendation: None,
            error_kind: Some("no_state".into()),
            error: Some(match status.as_str() {
                "missing" => {
                    "No game state yet. Start a run in Balatro with the companion mod installed."
                        .into()
                }
                "error" => {
                    "The state file is unreadable right now; waiting for the game to update it."
                        .into()
                }
                _ => "Waiting for the game state…".into(),
            }),
        };
    };
    let registry = inner.registry.lock().ok().and_then(|r| r.clone());
    let settings = inner.settings.lock().map(|s| s.clone()).unwrap_or_default();
    let Some((model_id, revision, display, model_dir)) =
        effective_selection(&inner.store, &settings, registry.as_ref())
    else {
        return AskResponse {
            ok: false,
            recommendation: None,
            error_kind: Some("no_model".into()),
            error: Some("No model installed yet. Download one in the Models tab.".into()),
        };
    };

    // Load/cached engine. A model is verified against its ready marker (and
    // registry entry, when present) before its files are loaded from disk.
    let engine = {
        let mut cache = match inner.engine.lock() {
            Ok(c) => c,
            Err(_) => {
                return AskResponse {
                    ok: false,
                    recommendation: None,
                    error_kind: Some("inference_failed".into()),
                    error: Some("Internal engine lock error.".into()),
                };
            }
        };
        let key = (model_id.clone(), revision.clone(), model_dir.clone());
        if let Some(cached) = cache.as_ref()
            && cached.key == key
        {
            cached.engine.clone()
        } else {
            let verified =
                match inner
                    .store
                    .verify_ready_revision(&model_id, &revision, registry.as_ref())
                {
                    Ok(verified) => verified,
                    Err(e) => {
                        inner.log.log(
                        "warn",
                        &format!(
                            "model verification failed before load: {model_id} @ {revision}: {e}"
                        ),
                    );
                        return AskResponse {
                            ok: false,
                            recommendation: None,
                            error_kind: Some("model_load_failed".into()),
                            error: Some(format!("Model files failed verification: {e}")),
                        };
                    }
                };
            inner.log.log(
                "info",
                &format!(
                    "model verified before load: {} @ {} sha256={} bytes={}",
                    verified.model_id, verified.revision, verified.sha256, verified.bytes
                ),
            );
            match CandleEngine::load(&verified.path) {
                Ok(e) => {
                    let e = Arc::new(e);
                    *cache = Some(CachedEngine {
                        key,
                        engine: e.clone(),
                    });
                    e
                }
                Err(e) => {
                    return AskResponse {
                        ok: false,
                        recommendation: None,
                        error_kind: Some("model_load_failed".into()),
                        error: Some(e.to_string()),
                    };
                }
            }
        }
    };

    match engine.recommend(&latest.input, &model_id, &display) {
        Ok(mut rec) => {
            rec.state.highlighted = rec
                .action
                .picks
                .iter()
                .filter(|&&p| p >= 0)
                .map(|&p| p as usize)
                .collect();
            inner.log.log(
                "info",
                &format!(
                    "recommendation: action={} picks={:?} in {:.1} ms",
                    rec.action.action, rec.action.picks, rec.inference_ms
                ),
            );
            AskResponse {
                ok: true,
                recommendation: Some(rec),
                error_kind: None,
                error: None,
            }
        }
        Err(e) => AskResponse {
            ok: false,
            recommendation: None,
            error_kind: Some("inference_failed".into()),
            error: Some(e.to_string()),
        },
    }
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    if !url.starts_with("https://github.com/nickzltk/barlo/")
        && !url.starts_with("https://huggingface.co/nickzltk/barlo")
    {
        return Err("Refusing to open an unexpected URL.".into());
    }
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", &url]);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(&url);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(&url);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not open link: {e}"))?;
    Ok(())
}

#[tauri::command]
fn set_mod_config(state: State<'_, AppState>, enabled: bool, poll_ms: u32) -> Result<(), String> {
    let paths = require_paths(&state.inner)?;
    write_mod_config(&paths.save_dir, enabled, poll_ms).map_err(|e| e.to_string())?;
    state.inner.log.log(
        "info",
        &format!("mod config: enabled={enabled} poll_ms={poll_ms}"),
    );
    Ok(())
}

#[tauri::command]
fn get_logs(state: State<'_, AppState>) -> String {
    state.inner.log.read_all()
}

#[tauri::command]
fn quit_app(app: AppHandle, state: State<'_, AppState>) {
    state.inner.shutdown.store(true, Ordering::Relaxed);
    app.exit(0);
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app_data_dir(app.handle());
            let inner = Arc::new(
                Inner::new(data_dir)
                    .map_err(|e| Box::<dyn std::error::Error>::from(std::io::Error::other(e)))?,
            );
            let app_state = AppState {
                inner: inner.clone(),
            };
            app.manage(app_state);
            let handle = app.handle().clone();
            let watcher_inner = inner.clone();
            std::thread::spawn(move || watcher_loop(watcher_inner));
            // Fetch the registry in the background so startup stays instant
            // and offline launches use the cached copy.
            let registry_inner = inner.clone();
            let _ = handle;
            std::thread::spawn(move || {
                let _ = refresh_registry_impl(&registry_inner);
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            get_state,
            get_dashboard,
            refresh_registry,
            dismiss_update,
            set_game_dir,
            install_companion_mod,
            uninstall_companion_mod,
            get_mod_health,
            launch_game_lovely,
            download_model_cmd,
            cancel_model_download,
            delete_model,
            select_model,
            ask_barlo,
            open_url,
            set_mod_config,
            get_logs,
            quit_app
        ])
        .run(tauri::generate_context!())
        .expect("error while running Barlo Client");
}
