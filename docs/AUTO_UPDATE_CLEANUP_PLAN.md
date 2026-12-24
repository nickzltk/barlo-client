# Auto-update and clean uninstall/cleanup — implementation plan

_Status: implemented 2026-12-24 (code + unit tests); real release/install
verification pending. Builds on `PLAN.md` §5.6 (auto-update + releases) and
§5.7 (uninstall and data cleanup). Windows + Linux only for now; no OS code
signing (updater artifacts are still signed with the Tauri updater key)._

## 1. Auto-update

### 1.1 Goals

- Signed in-app updates on Windows (NSIS) and Linux (AppImage + `.deb`).
- Static update manifest `latest.json` hosted as a GitHub Release asset at
  `https://github.com/nickzltk/barlo-client/releases/latest/download/latest.json`.
- Check silently on startup (configurable), manual **Check for updates** in
  Settings, banner with **Download & install** / **Later**, download progress,
  and a restart prompt after install on Linux (Windows installer restarts the
  app automatically).
- Fail closed: HTTPS endpoint, Tauri updater signature verification before
  install, no downgrades, clear error on network/signature failure. Never
  install while a model download/setup/cleanup is in progress.
- No OS code signing: Windows SmartScreen still warns on first install; the
  updater signature is separate and mandatory.

### 1.2 Keys and configuration

- Updater keypair generated with `scripts/gen_keys.sh` / `tauri signer
  generate`; private key stays out of git and goes into GitHub secret
  `TAURI_SIGNING_PRIVATE_KEY` (optional `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`).
- Public key embedded in `src-tauri/tauri.conf.json` →
  `plugins.updater.pubkey`.
- `src-tauri/tauri.conf.json`:
  - top-level `mainBinaryName: "barlo-client"` (stable exe/package name for
    hooks and updater),
  - `bundle.createUpdaterArtifacts: true`,
  - `plugins.updater.endpoints` = GitHub `latest.json`,
  - `plugins.updater.windows.installMode: "passive"`.
- `src-tauri/Cargo.toml`: add `tauri-plugin-updater = "2"`; register plugin in
  `lib.rs`. Frontend calls our own Tauri commands (no JS updater plugin
  permissions needed).

### 1.3 Backend (`src-tauri/src/lib.rs`)

- `Settings`: `auto_check_updates: bool` (default true),
  `dismissed_update_version: Option<String>`.
- Runtime `AppUpdateRuntime` (mutex): `checking`, `installing`, `available`,
  `installed_version`, `error`, `progress`, `last_checked_ms`.
- Serialized `AppUpdateStatus` included in `Dashboard.app_update`:
  `current_version`, `auto_check`, `checking`, `installing`, `available`
  (`version`, `current_version`, `notes`, `date`, `target`),
  `dismissed_version`, `installed_version`, `error`, `progress`
  (`downloaded`, `total`), `last_checked_ms`.
- Commands:
  - `check_app_update(manual: Option<bool>)`: guards concurrent checks, builds
    updater with 15 s timeout, `check().await`; stores available update or
    clears it; stores error (auto check stays silent in UI, manual shows it).
  - `install_app_update`: guards concurrent installs, re-checks, calls
    `download_and_install` with progress callback emitting
    `app-update-progress`; on success records `installed_version` (Linux shows
    restart button; Windows exits/restarts via installer); on failure records
    error and returns it. Signature verification is inside the plugin.
  - `dismiss_app_update`: persists `dismissed_update_version` and clears the
    available banner.
  - `set_auto_check_updates(enabled)`: persists setting.
  - `restart_app`: calls `app.restart()`.
- Startup: background auto-check when `auto_check_updates` is true; no error
  toast on offline failure.
- Logging: update check result, install start/success/failure (no secrets).

### 1.4 Frontend (`ui/app.js`)

- Update banner at top (next to model update banner): "Barlo Client vX is
  available" with notes, **Download & install**, **Later**; progress bar while
  downloading; "Update installed — restart Barlo" button on Linux; error toast
  on failure.
- Settings: "Updates" card with current version, **Check for updates** button,
  "Check for updates on startup" checkbox, last check/error status.
- Listen for `app-update-progress` events; fast-poll dashboard while
  checking/installing.
- Disable install button while model download/setup/cleanup is active.

### 1.5 Release workflow + manifest

- `.github/workflows/release.yml`:
  - Windows + Linux only (drop macOS from matrix for now).
  - Linux build `--bundles appimage,deb`; Windows `--bundles nsis`.
  - Require `TAURI_SIGNING_PRIVATE_KEY` on tag builds; pass signing env to
    `tauri build`.
  - Collect installers + `.sig` files; sign `.deb` with `tauri signer sign
    --app-version <version>` if the bundler did not emit `.deb.sig`.
  - Generate `latest.json` via `scripts/make_latest_json.py` with entries:
    `windows-x86_64` + `windows-x86_64-nsis` (NSIS exe + sig),
    `linux-x86_64-appimage` (AppImage + sig), `linux-x86_64-deb` (deb + sig),
    and `linux-x86_64` fallback to AppImage. URLs pinned to the release tag.
  - Upload `latest.json` with the release assets; keep draft release flow.
- `scripts/make_latest_json.py`: stdlib-only generator + unit tests
  (`scripts/test_make_latest_json.py` or inline self-test) for filename
  matching, URL encoding, missing signature failure.
- `scripts/make_release.sh`: update note to call the manifest generator when
  signatures are present.
- Manual tamper test documented: modify `latest.json` signature/URL and verify
  the client refuses to install.

## 2. Clean uninstall / cleanup

### 2.1 Goals

- In-app **Remove all Barlo data & Client Bridge Mod** action (Settings) that
  lists exactly what will be removed, uninstalls the Client Bridge Mod/Lovely
  (restoring backups, never touching external Lovely/Steamodded/unrelated
  mods), then deletes the app data dir (models, settings, logs, registry cache,
  mod manifest, Lovely cache).
- Keep the existing Setup **Uninstall & restore backups** action for removing
  only the Client Bridge Mod/Lovely while keeping Barlo/models.
- Headless `barlo-client --uninstall-cleanup` for OS uninstall hooks: no GUI,
  same mod-uninstall + data-dir removal using saved settings/manifest, exits
  nonzero on partial failure, never downloads or touches unrelated files.
- OS hooks:
  - Windows NSIS `NSIS_HOOK_PREUNINSTALL` runs
    `"$INSTDIR\barlo-client.exe" --uninstall-cleanup`, with fallback recursive
    delete of `$APPDATA\com.nickzltk.barlo-client`.
  - Linux `.deb` `prerm`/`postrm` scripts run cleanup as the owning user when
    possible (only on `remove`/`purge`, never on upgrade) and fall back to
    removing `~/.local/share/com.nickzltk.barlo-client` for each user home.
  - AppImage has no uninstaller: document in-app cleanup + deleting AppImage.

### 2.2 Core cleanup (`crates/barlo-core/src/game/install.rs`)

- `CleanupReport { mod_paths: Vec<PathBuf>, data_dir: PathBuf,
  data_dir_removed: bool }` (serializable).
- `cleanup_all(paths: Option<&GamePaths>, app_data_dir: &Path) -> Result<CleanupReport>`:
  - If `paths` is `Some`, call `uninstall_mod(paths, app_data_dir)` first; any
    error aborts before deleting the data dir (manifest preserved for retry).
  - If `paths` is `None` and a manifest exists, return an error (cannot safely
    remove mod files; preserve manifest/data dir).
  - Recursively delete `app_data_dir`; return report. Never touches saves or
    unrelated mods (delegated to `uninstall_mod`).
- Tests in `crates/barlo-core/tests/mod_install.rs`:
  - full cleanup removes mod/Lovely/state/config + app data dir, preserves
    unrelated mods;
  - external Lovely + Steamodded untouched;
  - missing paths with manifest returns error and preserves manifest/data dir;
  - no manifest + no paths removes data dir.

### 2.3 App backend (`src-tauri/src/lib.rs`)

- Fix fallback app-data path to `dirs::data_dir()/com.nickzltk.barlo-client`
  (matches Tauri identifier); add `APP_IDENTIFIER` constant.
- `cleanup_all` Tauri command:
  - refuses while Client Bridge Mod setup or model downloads are active;
  - stops watcher/autoplay (`shutdown = true`), drops cached engine, clears
    trace, logs before deletion;
  - calls core `cleanup_all(paths.as_ref(), &data_dir)`;
  - on error keeps data dir/manifest and returns retryable error;
  - on success returns report (UI then alerts and quits).
- Headless `run_uninstall_cleanup() -> Result<CleanupReport, String>`:
  - computes app data dir from `APP_IDENTIFIER`;
  - reads saved `settings.json` `game_dir` (fallback `detect_paths(None)`);
  - calls core `cleanup_all`; prints a short summary; returns error on failure.
- `src-tauri/src/main.rs`: if `--uninstall-cleanup` is passed, call
  `run_uninstall_cleanup()` and exit 0/1 without starting Tauri.
- `cleanup_all` command registered in invoke handler.

### 2.4 Frontend (`ui/app.js`)

- Settings: **Remove Barlo data & Client Bridge Mod** danger button with a
  confirmation dialog listing app data dir, models/settings/logs, and the
  Client Bridge Mod/Lovely changes (backups restored; saves/unrelated mods
  untouched). On success show report alert and quit Barlo.
- Setup: keep **Uninstall & restore backups** (Client Bridge Mod only) clearly
  labelled; add a short note that removing the app itself can be done from
  Settings → Remove all Barlo data.
- Busy state and error toast; refresh dashboard after mod-only uninstall.

### 2.5 OS hooks/config

- `src-tauri/windows/hooks.nsh` + `bundle.windows.nsis.installerHooks`.
- `src-tauri/linux/prerm.sh`, `src-tauri/linux/postrm.sh` +
  `bundle.linux.deb.preRemoveScript` / `postRemoveScript`.
- `tauri.conf.json` `mainBinaryName: "barlo-client"` ensures consistent exe
  name for hooks/updater.
- Update `scripts/clean_vm_checklist.md`, `docs/CLEAN_INSTALL_CHECKLIST.md`,
  `PLAN.md`, `README.md`, `docs/PROGRESS.md`.

## 3. Verification

- `cargo fmt --all -- --check`
- `cargo clippy -p barlo-core -p barlo-client --all-targets -- -D warnings`
- `cargo test -p barlo-core` + `cargo test -p barlo-client --lib`
- `node --check ui/app.js` + mocked UI render check
- `python3 scripts/test_make_latest_json.py` (or script self-test)
- Manual: build signed release artifacts in CI, publish a test release, verify
  update from previous version on Windows/Linux (AppImage + deb), tamper
  signature refusal, in-app cleanup, headless `--uninstall-cleanup`, and OS
  uninstall hooks on clean machines.
