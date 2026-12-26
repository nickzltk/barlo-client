# Barlo Client — Full Implementation Plan

**Status (2026-12-21):** Phase 0 (feasibility) is COMPLETE. Phase 1 (MVP) is
substantially implemented and unit-tested; the remaining work is real-game
validation, unblocking model downloads (depends on the public `barlo` repo),
and shipping. See [`docs/PROGRESS.md`](docs/PROGRESS.md) for the verified
checklist and **§10a below for the exact task list** — that section, not this
header, is what agents should execute next. Everything else in this document
is the design spec: read it before changing code, but treat §10a as the
authority on *what to do now*.

**New in this revision (supersedes older instructions):**
- Phase 0 gates all passed (incl. 960/960 inference parity). Do not re-run
  feasibility work.
- `scripts/export_inference.py` now exists in the **public `barlo` repo**
  (not only here). §8.1 is partially done; the remaining half is tracked in
  the public repo's `PLAN.md` T1.
- The model registry now carries the v1.1 `safetensors_*`/`model_json_*`
  fields (public `barlo` commit `054f7b7`); T2 removed the temporary
  local-import workaround from the UI/backend.
- The real-game mod validation MUST happen on a machine with Balatro + Steam.
  **Both available machines qualify:** the home desktop (Windows + Steam,
  `C:\Program Files (x86)\Steam\steamapps\common\Balatro`) and this laptop
  (Linux + Steam, `~/.steam/steam/steamapps/common/Balatro`). Running it on
  the laptop additionally exercises the Linux/Proton save-dir path (pitfall
  #17) — do both legs before v1.0.

---

## 1. What we are building

A **desktop application** that:

1. lets the user **download and switch between the published Barlo models**
   (from the public `nickzltk/barlo` model registry on Hugging Face);
2. **reads the user's running Balatro game** and shows the current state
   (deck, stake, ante, blind, score, hand, jokers, money);
3. has a big **"What would Barlo do?"** button that shows the model's
   recommended action (e.g. "Play Pair: A♠ 10♥ 10♣ …" with the chosen cards,
   or "Buy #2: Blueprint", with the policy's confidence/value);
4. **updates itself** and **tells the user when a new model drops**;
5. is **super non-technical**: download an installer, click, done. No
   terminal, no Python, no Rust, no manual file copying.

**Non-goals for v1.0 by default:** executing actions automatically (optional
opt-in **Barlo plays** mode exists behind an explicit switch; see
`docs/AUTOPLAY_PLAN.md`), search/overlays, mobile, training, saving/modifying
runs.

### User story (acceptance target)

> A friend installs the app from a GitHub release (or later Nexus Mods).
> First launch finds their Steam copy of Balatro and automatically sets up
> Lovely + the Client Bridge Mod (with backup + restore; no install choice).
> They restart Balatro, start a run, get stuck in the shop, press
> **"What would Barlo do?"**, and get an understandable recommendation in
> < 1 second. Two weeks later the app
> shows "Barlo Green updated to v2 (+3.9% win rate) — download?" and a
> click installs the new model. Nothing ever asks for a terminal or admin.

---

## 2. Key architectural decision: separate app + invisible companion mod

Reading a running Balatro (LÖVE/LuaJIT) from *outside* the process reliably
has exactly two practical options:

- **Memory reading / DLL hooking of the game process.** Fragile across game
  versions, platform-specific, antivirus-flagged. Rejected.
- **A tiny Lua mod inside the game that serializes the game state.**
  This is the proven pattern used by upstream AnteZero (`mod/`, MIT) and
  `contrafy/balatro` (Lovely-only HTTP bridge, MIT). Balatro mods load via
  the **Lovely injector**, a community-standard loader.

So the product is:

- **Barlo Client** (the separate desktop app) — UI, model download, state
  reading, inference, updates.
- **Companion Lua mod** (UI name: **Client Bridge Mod**) — ~1 small folder,
  **auto-installed by the app together with Lovely as soon as Balatro is
  found** (no install/decline choice, no Steamodded required), read-only: it
  only writes a JSON snapshot of the game state to the Balatro save directory
  at each decision point. The end user never touches a file.

This satisfies "separate application" while being honest that *some*
in-game component is technically required to read state.

---

## 3. Architecture

```
┌─────────────────────────── Balatro (game process) ───────────────────────────┐
│  Lovely injector (winmm.dll on Windows, installed by app, backed up)          │
│  └─ Mods/barlo-client/ (Lua companion mod)                                     │
│       • on decision point → serialize G.GAME (H.state "az_state" format)      │
│       • love.filesystem.write(save_dir, "barlo_state.json") + lock file       │
└───────────────────────────────────────────────────────────────────────────────┘
                              │  (local filesystem only, no sockets in v1)
                              ▼
┌────────────────────────── Barlo Client (desktop app) ────────────────────────┐
│  Tauri 2 shell (Rust core + system webview UI)                                │
│   • Game watcher: polls barlo_state.json (200 ms), parses & validates         │
│   • State→observation: vendored `sim` crate, `SimGame::from_dump` →           │
│     `BalEnv::from_game` 8,282-float observation (face-down cards hidden)      │
│   • Policy: Rust port of the Policy transformer (candle), weights from        │
│     model.safetensors (+ model.json) — greedy action + card picks             │
│   • Model manager: fetches public models/registry.json, download w/           │
│     SHA-256 verification, per-revision storage, update notifications          │
│   • Mod manager: detect game (Steam/itch/GOG/manual), install/backup/         │
│     uninstall companion mod + Lovely, health check                           │
│   • Updater: Tauri updater against signed GitHub releases                     │
└───────────────────────────────────────────────────────────────────────────────┘
```

No network component touches game state: the dump stays on the user's
machine and inference runs locally.

---

## 4. Tech stack and why

| Layer | Choice | Why | Alternatives rejected |
|---|---|---|---|
| App shell | **Tauri 2** (Rust + native webview) | Small installers (~10–20 MB), Rust core lets us embed the simulator + policy directly, built-in cross-platform updater, per-user installs, no runtime downloads | Electron (300+ MB, Node runtime, worse "contained" story); Flutter (would need FFI for Rust anyway); Qt/C++ (poor web UI ergonomics); Python+PySide (forces Python on end users — unacceptable) |
| UI | Web (HTML/CSS/JS in webview) | Fast to make a friendly UI; reuse the barlo replay viewer styling | Native controls (more platform work) |
| Inference | **candle** (Rust ML) port of the Policy | No Python/torch on user machines, ~1–2 MB model runtime, CPU ~25–50 ms/decision, same language as app | Bundled CPython+torch (~200–400 MB, slower startup, more surface area — kept as **fallback**); ONNX via tract (exporting the 5-step card picker + dynamic masks is painful) |
| Game state → observation | **Embed upstream `sim` crate** (vendored at `vendor/antezero-sim/` from pinned commit, MIT) | We must reproduce the exact 8,282-float observation; `SimGame::from_dump` + `BalEnv` already do this bit-for-bit. Re-implementing the encoder by hand is the #1 way to get subtly wrong advice. One small addition is kept on top of upstream: `BalEnv::from_game(game, cfg)` wraps a dumped `Game` without auto-advancing blind-select, because upstream only builds `BalEnv` from `reset()` | Hand-porting obs.rs (thousands of edge cases) |
| State dump from game | Port of upstream AnteZero `mod/src/state.lua` (MIT, same format `from_dump` expects) | Proven serializer, exact format match with the sim | Writing a new serializer (risk of drift) |
| Mod loading | **Lovely injector** (pinned v0.10.0 from official GitHub releases, checksum-verified) | Community standard, supports Windows/macOS/Linux game builds. v0.10.0 uses `winmm.dll` on Windows (older builds used `version.dll`), `liblovely.dylib` + `run_lovely_macos.sh` on macOS, `liblovely.so` + `run_lovely_linux.sh` on Linux | Steamodded (heavier, more update churn; not needed for a read-only mod) |
| Mod↔app channel (v1) | **File-based JSON in Balatro's save dir** (`barlo_state.json` + `.lock`), polled | Zero socket libraries in LuaJIT, works on all OSes, trivially debuggable, no port conflicts | LuaJIT TCP server (needs bundled luasocket per-platform; v2 upgrade path) |
| App updates | **Tauri updater** + GitHub Releases | Signed, built-in, tiny | Custom downloader (reinventing) |
| Model distribution | Existing HF `nickzltk/barlo` + `models/registry.json` | Already pinned/verified | New CDN |
| CI | GitHub Actions | Matrix builds/tests for Windows/macOS/Linux, release assets + signatures | — |

**Fallback if the candle port hits a wall (decided in Phase 0):** ship a
"heavy" build that bundles a minimal CPython 3.12 + CPU torch + `barlo`
package as a sidecar process, same UI. The Rust boundary must be isolated
behind an `InferenceEngine` trait so the swap is cheap.

---

## 5. Component specifications

### 5.1 Companion Lua mod (`mod/`)

- UI name: **Client Bridge Mod**. Installed automatically with Lovely once
  Balatro is found (see `docs/AUTO_SETUP_PLAN.md`); there is no install /
  decline choice. Explicit uninstall opts out until Repair/reinstall or the
  game folder is changed.
- Folder `barlo-client/` inside Balatro's `Mods` directory, loaded by Lovely
  via `lovely.toml` module patches + a one-line `G:update(dt)` hook calling
  `require('barlo_client').update(dt)` (same Lovely-only pattern verified by
  `contrafy/balatro`).
- **No Steamodded dependency.** Lovely alone can load mods.
- **Read-only.** Never calls `G.FUNCS.*`, never writes saves/profiles.
- On each game update, if the game is at a **settled decision point**, write
  a snapshot:
  - Decision states (verify empirically in Phase 0, reference upstream
    `mod/src/core.lua` `is_settled()`): `SELECTING_HAND`, `BLIND_SELECT`
    (blind selection), `SHOP`, `TAROT_PACK`, `PLANET_PACK`, `SPECTRAL_PACK`,
    `STANDARD_PACK`, `BUFFOON_PACK` — all gated on `G.STATE_COMPLETE` and
    no open menus.
  - Content = **the exact `H.state` dump shape** produced by upstream
    `mod/src/state.lua` (`az_state`), which `SimGame::from_dump` parses.
    Copy that serializer into `mod/src/state.lua` with its MIT header;
    keep field-for-field compatibility. **Do not "simplify" it.**
  - Metadata wrapper: `{"seq": N, "ts": unix_ms, "state": <az_state>}`.
  - Atomicity: write `barlo_state.lock` → write `barlo_state.json` →
    remove lock. (If `love.filesystem` lacks rename, the lock file is the
    contract; app skips locked files.)
  - Location: `love.filesystem.getSaveDirectory()/barlo_state.json`
    (per-user writable; **never** the game install dir, which may be under
    Program Files).
  - Settings via `barlo_config.json` in the mod folder (written by the app):
    `{"enabled": true, "poll_ms": 200}`.
- Hidden info: the dump contains everything the game knows, but the
  *observation builder* must run with `obs_hide_face_down: true` so the UI
  shows the same view a human has. The mod must also mask face-down jokers
  in any UI-side "state summary" the app shows (reuse the obs decoder rules
  from barlo, or better: always render from the observation, never from the
  raw dump).
- Attribution: MIT header referencing upstream AnteZero in every copied
  file + `THIRD_PARTY_NOTICES.md`.

#### 5.1.1 Existing Lovely / Steamodded coexistence (technical plan)

Many users already have Lovely via Steamodded or another mod manager. Never
overwrite or downgrade a pre-existing Lovely install, and never remove one on
uninstall.

- **Detection (`game/install.rs` or new `game/lovely.rs`):**
  - Inspect each platform injector file (`Platform::lovely_files()`) in
    `game_dir`: missing, valid Lovely (`is_lovely_bytes`), or conflicting
    non-Lovely file (current refusal behavior stays).
  - Detect Steamodded by scanning `Mods/` case-insensitively for a
    `Steamodded` folder (presence is informational/advisory, not required).
  - Classify existing Lovely as `Existing { steamodded: bool, matches_pinned:
    bool }`; `matches_pinned` = bytes equal the pinned v0.10.0 extracted
    asset. Unknown/newer versions are still reused and left untouched.
- **Install flow:**
  - All injector files valid and present → skip downloading Lovely; install
    only the companion mod; record Lovely files as `external` in the manifest
    (no backup, no write).
  - Some valid Lovely files present → keep them; fetch/extract pinned v0.10.0
    only to fill missing platform files; record per-file `source: app |
    existing`.
  - None present → current behavior (pin v0.10.0, verify SHA-256, write files
    as `source: app`).
  - Non-Lovely file at an injector path → refuse before writing anything.
  - Extend `LovelyFileRecord` (serde defaults for old manifests):
    `source: "app" | "existing"`, `had_backup`.
- **Uninstall / health:**
  - Uninstall removes only `source: app` files and restores backups; pre-existing
    `existing` Lovely files and Steamodded are never touched.
  - `ModHealth` adds `lovely_external` / `steamodded_present`; presence of
    existing Lovely is healthy, not an issue.
- **UI:** Setup/health shows "Using existing Lovely install (Steamodded
  detected)" vs "Lovely v0.10.0 will be installed"; Settings managed-files list
  marks external Lovely files as not managed by Barlo.
- **Tests (`tests/mod_install.rs`):** existing Steamodded + Lovely → no Lovely
  write/download, mod installs, uninstall leaves Lovely/Steamodded intact;
  partial existing files fill only missing; non-Lovely conflict refuses; old
  manifest deserializes.

### 5.2 Game watcher + state→observation (Rust)

- Poll the state file (200 ms) when the game process is running; on `seq`
  change: parse, size-cap the JSON (≤ 8 MB), then `SimGame::from_dump`.
- Build observation: `BalEnv::from_game(game, cfg)` (vendored patch: wraps a
  `Game::from_dump` without taking an action) with the same options as published evaluation
  (`max_steps`, `endless_ante` irrelevant for a single decision,
  `obs_hide_face_down: true`, `disable_softlocks`, `reorder_mask: false`).
  Read the exact 8,282-float buffer + 44-float selection + action mask +
  `sel_specs` + `hand_ctx` — same inputs `barlo/play/runner.py::_policy_step`
  builds. Keep `barlo`'s decoder to render friendly names.
- Do NOT re-derive action legality yourself; use the sim's mask.
- Handle: game closed, mid-run loading, paused menus, game version mismatch
  (see §6), corrupted/truncated file (retry 3×, then "waiting for game").

### 5.3 Policy port (candle) + weight export

Reference implementation: upstream
`agent/src/antezero_agent/models/{policy.py,layers.py,hand_select.py}` at the
same pinned commit. Port, in order:

1. `Policy.__init__` — embeddings (center/rank/suit/… vocabularies, deck_emb,
   stake_emb), `FastEncoder`-equivalent 8× layers (d_model 384, 12 heads),
   value head (`value_bins=0` scalar), 152-action head, selection heads
   (`sel_vmap`, `sel_ht`, `sel_cond`, `sel_stop`, `hand_emb`), card picker
   (`pick_cards`).
2. `action_dist` masking (logits + mask → softmax), greedy argmax.
3. Card picker: 5-step loop with `chosen`/`count`/`cond` accumulators,
   stop token, boss `HandMasker` logic over `hctx` (HS_CTX=32 ints,
   `HCTX_FORCED=1<<9`), `hand_info` prep (`_prep_hand_info`, `_eval_hand`).
4. Numeric parity requirements: float32 everywhere, same op order
   (layernorm eps, attention scale, activations, softmax). The **argmax**
   must match torch exactly; logits may differ in last ulp.
5. Weight format: add a Barlo export step (§8) producing
   `model.safetensors` + `model.json` (architecture config + tensor names,
   one-to-one with the torch state_dict). The client loads safetensors with
   `candle`'s loaders. **Do not parse `model.pt`** in the client (torch
   pickle is not a user-facing format). Follow §6.1 for compatibility/schema
   gating; do not hardcode architecture dimensions or accept unknown
   formats/schemas.
6. Golden tests (mandatory gate, see §7 CI):
   - barlo repo generates a corpus: random games across decks/stakes →
     for every decision store (obs, mask, specs, hctx, torch greedy action,
     picks) as JSONL/parquet;
   - client CI replays the corpus through the candle port and requires
     **100% identical actions and picks** on the full corpus before any
     release. Add the corpus as a pinned GitHub release asset.

Fallback (`if Phase 0 shows parity too hard`): `InferenceEngine` trait with a
second implementation spawning a bundled python/torch sidecar; but budget
real effort on the port first — it is the core product risk and also the
biggest long-term win (tiny, fast, contained).

### 5.4 Model manager

- Source of truth: the public barlo repo
  `https://raw.githubusercontent.com/nickzltk/barlo/main/models/registry.json`
  (fetch at startup + manual refresh; keep ETag; schema-validate;
  reject unknown `version`).
- Per model, client needs new fields (added in §8):
  `safetensors_file`, `safetensors_sha256`, `safetensors_bytes`,
  `min_client_version`. Old models without them are shown as
  "update the app/registry" — never guessed.
- Download from `https://huggingface.co/<hf_repo>/resolve/<revision>/<file>`
  with progress + cancel + resume (Range requests), verify SHA-256 & size
  before use, then an internal "ready" marker.
- Storage: `$APPDATA/barlo-client/models/<model-id>/<revision>/…`
  (never overwrite an old revision → old weights preserved per user's
  earlier concern). UI shows size, date, and a delete button.
- Update notifications: persist last-seen `(model_id → revision)`; on change,
  show "New model available: barlo-green v<rev-short> — <headline>" with
  Download/Later. Link to the model card on HF.
- Cache the registry fetch failure silently (offline: use last good copy,
  show "offline" badge).

#### 5.4.1 Model updates, activation & retention (technical plan)

- Storage stays immutable per revision (`models/<id>/<revision>/`); never
  overwrite a revision directory in place.
- On successful `download_model` (SHA-256 + bytes verified and
  `.barlo-ready.json` written): if `settings.selected_model == model_id` (or
  selection was empty), atomically set `selected_model`/`selected_revision`
  to the new revision, drop any cached `CandleEngine` keyed to the old
  revision, persist settings, clear the pending update and `mark_seen(new
  revision)`. UI: "Updated to rev <short> and now active."
- After the new revision is verified **and** selected, prune superseded
  revisions for that `model_id` via `delete_revision` (log the deletion; if
  deletion fails, leave the old dir on disk and surface it in the UI/Delete
  list). Other model ids are untouched. This supersedes the "keep old model
  revisions forever" reading of §11 #9: a user-approved update replaces the
  old revision; different models/decks are never touched.
- Models UI lists every installed revision for a model (revision, size,
  date, select/delete) so orphaned or manually kept revisions are visible
  and removable. `delete_model` already clears the engine cache and selection.
- Tests: update auto-selects new revision; old revision is deleted only after
  the new one is ready+selected; failed/mismatched download leaves old
  revision selected and intact; deleting the selected revision falls back
  cleanly; same-revision re-download is a no-op.

#### 5.4.2 Model integrity: publishing & verification (technical plan)

**Publishing (`nickzltk/barlo` repo + CI):**

- Move `scripts/export_inference.py` into the barlo repo and run it in CI
  with pinned torch/numpy/safetensors. It emits `model.safetensors` +
  `model.json` (`format: barlo-safetensors-v1`, containing source `.pt`
  name/sha256/bytes, safetensors sha256/bytes, config, tensor manifest,
  model_id).
- Publish job (on model release/tag): export → compute sha256 + bytes of
  **both** files → upload both to HF in one commit → capture HF commit SHA →
  query `https://huggingface.co/api/models/<repo>/tree/<rev>?recursive=true`
  and assert each file's `lfs.oid`/size equals the computed values → generate
  the registry entry programmatically (`.pt` `file`/`revision`/`sha256`/
  `bytes`, plus v1.1 `safetensors_file`, `safetensors_sha256`,
  `safetensors_bytes`, `model_json_file`, `model_json_sha256`,
  `model_json_bytes`, `format`, `min_client_version`) and open the
  registry PR. No hand-typed hashes; any HF mismatch aborts before publishing.
- Sign the registry: ed25519/minisign keypair (separate from the updater key),
  private key in CI secrets only; publish `models/registry.json` plus
  `models/registry.json.minisig` (or as release assets). Optionally attach
  GitHub build-provenance attestations to release artifacts.

**Fetching (`barlo-client`):**

- Trust root: registry verification public key embedded in the binary. Fetch
  `registry.json` + `registry.json.minisig`, verify signature before parsing,
  then schema-validate (version, hash lengths, required fields). Reject
  missing/invalid signatures. Offline cache reuses the cached registry only
  after its signature verifies again.
- Require all v1.1 fields for downloadable models (never fall back/guess).
  Download `model.safetensors` and `model.json` only from commit-pinned
  `https://huggingface.co/<hf_repo>/resolve/<revision>/<path>`.
- Stream each artifact to `.part` (Range resume), enforce exact bytes +
  SHA-256 for **both** weights and `model.json`; verify again before atomic
  rename; write `.barlo-ready.json` with model_id, revision, format, and
  artifact hashes/bytes. On mismatch: delete artifact/part, do not mark ready,
  surface error. Refuse to load any model whose files don't match the ready
  marker/registry. Safetensors only; cap `model.json` size; log source URL +
  verification result; show revision + truncated hash in the UI.
- Tests: valid/tampered/missing registry signature; offline cached registry
  signature re-check; `model.json` size/hash mismatch rejected; weights hash
  mismatch rejected; publish script unit-tested against a mock HF tree; old
  registry v1 entries without safetensors remain unavailable.

### 5.5 App shell (Tauri)

Screens:
1. **Onboarding wizard:** find Balatro (Steam libraryfolders.vdf on
   Windows/Linux/Proton paths, common macOS paths, manual browse). Once the
   game is found, Lovely + the Client Bridge Mod install automatically with
   no install choice: one-line disclosure + progress card → "Ready — restart
   Balatro" notice, or an actionable failure card (conflict/offline/io_locked)
   with Retry. The Models tab remains usable without Balatro.
2. **Dashboard:** run summary (deck/stake/ante/blind/score/hand/jokers/$),
   big **What would Barlo do?** button, model selector dropdown, "refresh"
   and "mod health" status chip.
3. **Recommendation panel:** plain-language action ("Play Full House: 9♣
   10♠ 10♦ 10♥ 9♥"), highlighted hand cards, why-information (action type,
   confidence %, critic value if available), disclaimers ("Barlo Green, 36%
   Gold win rate — it's advice, not gospel").
4. **Model manager:** list/install/delete/switch models, update notes.
5. **Settings:** mod install/uninstall (with restore), poll rate, telemetry
   opt-in, logs folder, check for updates.
6. **Error states (designed, not an afterthought):** game not running; mod
   not installed; game version unsupported; state file stale; model not
   downloaded; inference failed → each with a one-click fix.

Non-functional: start to recommendation < 1 s (typical ~50–150 ms); app
idle RAM target < 150 MB; single instance; works offline except model
download/updates.

### 5.6 Auto-update + releases

_Status (2026-12-24): Tauri updater wired in the client, `latest.json`
generation + release signing implemented in `release.yml` /
`scripts/make_latest_json.py`; real release/update verification pending. See
`docs/AUTO_UPDATE_CLEANUP_PLAN.md`._

- Tauri updater plugin; update metadata JSON generated per release; binaries
  signed with a **minisign/ed25519 key kept in CI secrets** (generate
  offline: `scripts/gen_keys.sh`, private key never committed).
- Installers: Windows **NSIS per-user** (no admin), macOS **DMG**
  (universal or arm64+x86_64), Linux **AppImage** + **.deb**.
- Unsigned-build reality check: Windows SmartScreen and macOS Gatekeeper will
  warn until code signing certs exist (EV cert for Windows; Apple Developer
  ID + notarization for macOS). v1.0 must at minimum ship
  SHA-256 checksums + GitHub attestations; signing is a fast-follow.
  **Decision (2026-12-15):** no signing budget for v1.0 — ship unsigned with
  GUI-only first-launch instructions (Windows: SmartScreen → More info → Run
  anyway; macOS: right-click → Open, or System Settings → Privacy & Security →
  Open Anyway) and keep macOS ad-hoc signing working. Signing can be added
  later without changing the app architecture.
- Releases trigger: tag `v*` → CI builds matrix → tests (incl. golden
  inference corpus) → sign → upload assets + updater manifest.

### 5.7 Uninstall and data cleanup (technical plan)

_Status (2026-12-24): implemented — core `cleanup_all`, in-app cleanup
command + Settings button, headless `--uninstall-cleanup`, NSIS pre-uninstall
hook, Linux `.deb` prerm/postrm scripts; real OS-uninstall verification
pending. See `docs/AUTO_UPDATE_CLEANUP_PLAN.md`._

Requirement (§14): uninstalling Barlo removes the app binaries, the app data
dir (all downloaded model weights, settings, logs, registry cache, model
ready markers, mod manifest, Lovely cache) and the companion mod/Lovely
changes (restoring backups; never deleting pre-existing external Lovely per
§5.1.1). No residue.

- **In-app cleanup command** (`cleanup_all`): confirmation dialog listing
  exactly what will be removed; if game paths are known (saved settings or
  detected), call `uninstall_mod` first (manifest-based removal + backup
  restore), then recursively delete the app data dir. Return a per-path
  report. If mod cleanup fails, keep the manifest/data dir and show a
  retryable error rather than deleting the information needed to clean up.
  Expose in Settings as "Remove Barlo data & companion mod".
- **Headless cleanup mode** (`barlo-client --uninstall-cleanup`): no GUI, runs
  the same mod-uninstall + data-dir removal using saved settings/manifest,
  exits nonzero on partial failure; never downloads or touches unrelated
  files. Used by OS uninstall hooks.
- **Windows (NSIS per-user):** Tauri `bundle.windows.nsis.installerHooks`
  custom `.nsh` in `NSIS_HOOK_PREUNINSTALL` invokes the headless cleanup
  before deleting the binary, with fallback recursive delete of
  `$APPDATA\com.nickzltk.barlo-client`; only manifest-listed files are ever
  removed from the Balatro directories.
- **Linux `.deb`:** maintainer `prerm`/`postrm` script invokes cleanup or
  removes `~/.local/share/com.nickzltk.barlo-client`. AppImage has no
  uninstaller: document in-app "Remove all data & companion mod" + deleting
  the AppImage.
- **macOS:** dragging the `.app` to Trash cannot run code; document and
  provide the in-app "Remove all data & companion mod" action covering
  `~/Library/Application Support/com.nickzltk.barlo-client` and the game dir.
- **Tests:** temp-dir unit test for `cleanup_all` with fake game dir +
  manifest + backups: app files removed, backups restored, external Lovely
  and unrelated mod files untouched, data dir gone, failure path preserves
  manifest; clean-VM checklist updated to verify zero residue.

---

## 6. Version compatibility & known risks (Balatro)

- The simulator/observation chain is pinned to **Balatro 1.0.1o**. The app
  reads the installed game version (from the dump if present, else from the
  mod's own `G.GAME` version fields) and shows a yellow warning if it is not
  1.0.1o ("Barlo's training target is 1.0.1o; advice may be off until the
  simulator updates"). The mod must never hard-crash newer versions — wrap
  serialization in `pcall` and report `"error"` in the dump.
- If Balatro 1.1 changed state layout, upstream AnteZero is the lead project
  to track; pin a new upstream commit only after its tests pass and after
  re-running the golden corpus. Never hot-patch format logic.

---

## 6.1 Model/client compatibility protocol (non-negotiable; added 2026-12-22)

Canonical cross-repo text: `barlo/CONTRACTS.md` §Model/client compatibility
protocol. This section is binding for every change in this repo.

**Red line:** a shipped client must never load or run a model whose format,
architecture/runtime, observation schema, action space, environment/legality
semantics or required features it does not fully understand. A faulty
recommendation is worse than an explicit "update Barlo" message.

- **Old client + new model:** must fail closed before download/load. Clients
  already shipped only enforce the registry `format` check
  (`barlo-safetensors-v1`) and `min_client_version` (plus manifest/hash
  checks); new manifest fields are ignored by them. Therefore any incompatible
  model MUST bump `format` and/or raise `min_client_version` above all old
  clients. Never rely only on a new manifest field. The UI/registry flow must
  not auto-select or replace a working cached model with an incompatible
  revision; keep the compatible revision usable and prompt update.
- **New client + old model:** either keep explicit versioned
  observation/action/env encoders + decoders + simulator behavior for old
  schemas (parity-tested) or explicitly refuse the old model. Never run an old
  model through new semantics.
- **Raw data vs model input:** the game dump can grow extra fields freely; the
  client's model-specific observation encoder must build exactly the declared
  observation schema/layout. Never pad, truncate, drop or guess features.
  Unknown action index/mask length mismatch = hard error; never map to another
  action.
- **Manifest/validation:** load only after validating full `model.json`
  contract (`format`, `arch` id/version, `runtime`, `obs_schema`,
  `action_schema`, `env_schema`/sim commit, required/optional features, state
  contract if stateful) **and** tensor names/shapes/dtypes vs config, then at
  inference verify observation length/layout, action count/names/mask length
  and decoder agreement. Currently `policy.rs` accepts only `arch == "policy"`,
  `value_bins == 0`, hardcodes `D = 384` and validates only four tensor
  shapes; fixed obs 8,282/44 and 152 actions/32 verbs — those must become
  config-/schema-driven before supporting new variants.
- **When to bump what:** observation layout/features (e.g. `last_tarot_planet`,
  `deck_stats` 8,282→8,488, stone masking) = obs schema/C1; action ids/protocol
  (e.g. hypothetical missing `SKIP_PACK`) = action schema/C2 (ids append-only,
  never renumber); legality/phase/simulator changes (e.g. using
  tarot/planets at cash-out before shop, skip mechanics) = env/sim contract
  C5/C1/C2 — even if an existing action id just becomes legal in a new phase;
  architecture/runtime/stateful models (e.g. Amber Acorn memory) = arch
  contract C3 + manifest input/output/state contract.
- **Smaller same-family models:** `policy` config variants (`d_model`/
  `layers`/`heads`) are supported by deriving all dims and every expected
  tensor shape from validated config and passing a torch-vs-candle golden
  parity test on a tiny synthetic model (implemented 2026-12-22); new
  architecture families still require explicit arch dispatch + parity tests.
- **Release order:** bump `barlo/CONTRACTS.md` + version stamps → implement
  sim/obs/action changes in a new internal worktree/wheel and train/export →
  **land client support first** with rejection/backward tests → only then may
  the public repo publish models requiring it. Do not edit the vendored sim
  contract ad hoc (keep `BalEnv::from_game` minimal).
- **Testing:** CI must include rejection tests (old client refuses new model /
  unsupported schema/feature), schema validation tests, and golden parity per
  architecture + observation schema; eval/play results must record schema and
  simulator commit so different schemas are never compared as if equivalent.

**Supported contract matrix (this client, v1.3.0):**
- `barlo-safetensors-v1`: policy v1 baseline (scalar value head), actions v1
  (152 ids + 32 selection verbs), env v1, runtime `candle-policy-v1`.
- `barlo-safetensors-v2`: config-driven policy v2 (`d_model`/`layers`/`heads`,
  `deck_emb=true`, scalar or HL-Gauss `value_bins`/`value_range` value head),
  actions v1, env v1, runtime `candle-policy-v2`.
- `barlo-safetensors-v3` (unreleased hand reorder): policy v1, actions v2
  (153 ids + 33 selection verbs; v1 + append-only `REORDER_HAND`), env v2
  (pinned AnteZero commit + `patches/antezero-env-v2.patch`), runtime
  `candle-policy-v1`.
- Obs schema v1 (8,282 + 44 floats); sim commit
  `4475dadcdebca50653143f1a6d8185f82c69ddc3`; state stateless; required
  features none. Manifests without contract fields are accepted only as the
  explicit legacy v1 baseline; formats after v1 require an explicit `contract`
  block. Golden parity fixtures live at
  `tests/data/parity/<arch-id>-<arch-version>/obs-<obs-schema>[/actions-<action-schema>]/golden_fixture.jsonl`
  (current: `policy-v1/obs-v1`, `policy-v1/obs-v1/actions-v2`, and
  `policy-v2/obs-v1`). Community entries may carry optional
  `author`/`author_url`/`source_url`/`license`/`attribution` provenance fields
  (shown/credited in the UI).
`tests/data/parity/<arch-id>-<arch-version>/obs-<obs-schema>/golden_fixture.jsonl`
(current: `policy-v1/obs-v1` and `policy-v2/obs-v1`). Community entries may
carry optional `author`/`author_url`/`source_url`/`license`/`attribution`
provenance fields (shown/credited in the UI).

---

## 7. Security & safety model (must-read)

1. **No admin rights.** Per-user install dirs; NSIS `RequestExecutionLevel
   user`.
2. **Writes are limited to:** app data dir (`$APPDATA/barlo-client`),
   Balatro save dir (the state files + `barlo_config.json`; in opt-in Barlo
   plays mode also `barlo_cmd.json`/`barlo_cmd_ack.json`), and — only during explicit mod
   install — the game dir (`Mods/barlo-client/` and the Lovely
   injector files: `winmm.dll` on Windows, `liblovely.dylib`/`liblovely.so`
   elsewhere). Everything else is read-only.
3. **Backup & restore:** before writing a Lovely injector file (e.g.
   `winmm.dll` on Windows, `liblovely.dylib`/`liblovely.so` elsewhere) the app
   stores `<file>.barlo-backup`; if a non-Lovely file with that name exists,
   it refuses and tells the user. Uninstall removes exactly the files it
   created and restores backups.
4. **Network:** HTTPS only; every download (Lovely, models incl.
   `model.json`, updater artifacts) pinned by URL + SHA-256/size; updater
   artifacts and the model registry manifest additionally
   signature-verified with keys embedded in the app (§5.4.2). No other
   network traffic; no telemetry by default (opt-in anonymous "app version +
   model id" ping only).
5. **Execution of game actions is opt-in only.** Default mode is Ask Barlo
   (advisor only). Barlo plays must be explicitly selected, defaults off each
   launch, validates every action against the model action schema and current
   state, and supports an always-available Stop. See `docs/AUTOPLAY_PLAN.md`.
6. **Game state never leaves the machine.** Inference is local.
7. **Mod is read-only unless Barlo plays is explicitly active:** normally it
   writes only its state files in the save dir. With `allow_actions` enabled by
   the app for Barlo plays, it accepts bounded one-shot whitelisted commands
   (no arbitrary Lua, no unlock/save/eval/inject helpers) and acks them. A hash
   of the mod folder is shown in the app's about box.
8. **Lovely risk disclosure:** Lovely is a DLL loader placed in the game
   dir — exactly what the Balatro modding community uses, but it is still a
   game-folder modification. Pinned official version + checksum; automatic
   setup shows a one-line plain-language disclosure of what is added and how
   uninstall restores it. There is no install/decline choice or "models only"
   mode; the Models tab still works without Balatro, and explicit uninstall
   opts out of automatic reinstall until Repair or a game-folder change.
9. **Robustness:** all mod code in `pcall`; oversized/truncated dumps
   ignored; the app never blocks the game; log rotation; no process
   injection beyond Lovely; no global hotkeys; no autostart without opt-in.

---

## 8. Changes needed in the public `barlo` repo (status 2026-12-21)

1. ✅ `scripts/export_inference.py` now exists in the public repo
   (`nickzltk/barlo` at commit `6d508b1`+, alongside `publish_model.py`,
   `sign_registry.py`, `gen_registry_key.py` and `publish-model.yml`). The
   client copy in `scripts/` is now a duplicate — the public repo owns this
   script; delete the client copy or keep it only as a dev convenience.
2. ⏳ `scripts/dump_inference_corpus.py` — still missing in the public repo;
   the full 960-state corpus was generated locally but is not yet a pinned
   release asset. Fold into the v1.0 release work (CI parity gate).
3. ✅ `models/registry.json` v1.1 fields (`safetensors_file`,
   `safetensors_sha256`, `safetensors_bytes`, `model_json_file`,
   `model_json_sha256`, `model_json_bytes`, `format`, `min_client_version`)
   landed in the public repo (commit `054f7b7`, re-signed). The client
   downloads and verifies all three models from the live registry; the
   local-import workaround was removed in T2.
4. ✅ `model.pt` remains the torch artifact; the client only ever uses
   safetensors.
5. ✅ Registry signing exists: `models/registry.json.minisig` +
   `models/registry.json.pub` are committed in the public repo and the client
   already verifies the signature (§5.4.2).

---

## 9. Repository layout (`nickzltk/barlo-client`)

```
PLAN.md                      # this document (living)
README.md                    # product pitch, download links, screenshots
LICENSE                      # GPL-3.0-or-later (match barlo)
THIRD_PARTY_NOTICES.md       # AnteZero (MIT), Lovely (check license), candle (MIT/Apache)
mod/
  barlo-client/main.lua      # loader
  barlo-client/src/state.lua # ported az_state serializer (MIT header)
  barlo-client/src/config.lua
  barlo-client/mod.json      # mod manifest (Lovely)
src-tauri/
  src/main.rs                # app bootstrap
  src/game/{watcher.rs, install.rs, backup.rs, paths.rs}
  src/inference/{engine.rs, policy/*.rs, obs.rs, parity.rs}
  src/models/{registry.rs, download.rs, store.rs, updates.rs}
  src/updater.rs
  src/logging.rs
  tauri.conf.json
ui/                          # webview frontend (dashboard, ask, models, settings)
tests/
  parity/                    # golden corpus runner (CI-gated)
  unit/
scripts/
  gen_keys.sh                # updater signing keypair
  make_release.sh            # updater manifest + checksums
.github/workflows/
  ci.yml                     # fmt, clippy, unit tests (3 OS)
  parity.yml                 # golden inference parity (blocking)
  release.yml                # build installers, sign, updater manifest
```

---

## 10. Phased roadmap (status 2026-12-21)

### Phase 0 — Feasibility spike — ✅ COMPLETE

1. ✅ **Sim embed spike** — byte-identical obs verified (incl. blind-select
   non-advance patch).
2. ✅ **Policy port spike (candle)** — **960/960 actions + 960/960 picks
   identical** to torch. Candle is the engine; the Python sidecar fallback is
   not needed.
3. ⚠️ **Mod spike (real machine)** — serializer ported + smoke-tested, but
   **NOT yet captured from a real Balatro + Lovely install.** This is the one
   un-validated Phase 0 gate and is now task T1 in §10a. The home desktop has
   Balatro installed (`C:\Program Files (x86)\Steam\steamapps\common\Balatro`)
   — run it there.
4. ✅ **Tauri spike** — shell compiles; watcher, registry, download/import,
   Ask button, mod install/uninstall, settings, logs all wired.

### Phase 1 — MVP — 🟡 Substantially built, not yet acceptance-tested

All listed components exist and are unit-tested (see `docs/PROGRESS.md`).
Outstanding before "MVP done":

- Real-game mod validation (Phase 0 item 3) — task T1 (Linux/Proton leg
  passed; Windows leg pending).
- Model downloader end-to-end against the live registry — ✅ done (T2).
- Fresh-machine walkthrough (Windows 11 + macOS, zero terminal) and the
  clean-VM uninstall checklist — task T3.
- macOS: Lovely requires launching via `run_lovely_macos.sh` (not Steam);
  decide whether the app adds a "Launch game" helper — task T4.

### Phase 2 — Ship v1.0 (unchanged in substance)

Signed auto-update (minisign) + release runbook; SmartScreen/Gatekeeper
handling documented; crash/error telemetry (opt-in); Steam Deck/Linux
(Proton path) polish — Proton `winmm` DLL override automated on install/uninstall
(2026-12-22); performance pass (< 1 s, < 150 MB RAM); website or
README download page; Nexus Mods submission review.

**Acceptance:** `make_release.sh v1.0.0` produces signed artifacts + updater
manifest; an installed v0.9 updates itself to v1.0.0 silently; a model
registry bump produces an in-app notification.

### Phase 3 — Later (not planned now)

Apply/auto-play mode (default off), in-game overlay panel, search assist,
more model metadata (changelogs), mobile companion (read-only), Nexus Mods
listing.

---

## 10a. Task list (execute now; one cheap agent per task, in order)

Rules: work on the machine that has the resources (T1 needs a machine with
Balatro + Steam — both the desktop (Windows) and laptop (Linux) qualify; T3's
Windows leg can run on the desktop). Every task ends with a commit + push, and
a checkbox update in `docs/PROGRESS.md`. Do not start T2 before the public
repo's registry T1 merges.

### T1 — Real-game mod validation (needs Balatro + Steam; run on BOTH machines)

Balatro + Steam are installed on **both** the home desktop (Windows) and the
laptop (Linux). The validation must pass on both; each leg also covers a
different platform path (Windows `winmm.dll` Lovely loader vs Linux
`liblovely.so` + `run_lovely_linux.sh` + Proton save-dir detection). A Mac
leg stays open until a Mac is available.

Per machine:
1. Build the app (`cargo build -p barlo-client` in the `barlo-client`
   checkout) or run the existing dev build.
2. Install Lovely 0.10.0 + the mod into the real Balatro install using the
   app's own installer flow (this is also its first end-to-end run). On
   Linux/Proton, confirm the save-dir autodetection finds the game's save
   directory under `compatdata/2379780/pfx/...` (pitfall #17).
3. Start a run; at every decision state (blind select, hand select, shop,
   each of the five pack types, boss blinds incl. a face-down state like The
   House/Amber Acorn), confirm `barlo_state.json` appears in the save
   directory and the app shows the recommendation within 1 s.
4. Validate: `SimGame::from_dump` parses every dump (the app already fails
   loudly on parse errors — capture and fix any); face-down jokers/hand cards
   are masked (`obs_hide_face_down: true` — compare a face-down state's
   recommendation against the raw dump to prove nothing hidden is used);
   heartbeat does not clear the recommendation; closing the game goes stale
   after 10 s.
5. Fix any mod serialization issues (in `mod/barlo-client/src/state.lua`,
   keeping field-for-field compatibility with upstream) and re-test.
Acceptance per machine: a 15-minute real-game session produces a log of ≥ 20
   settled decision points, all parsed, all recommended in < 1 s, with zero
   hidden-info leaks. Update PROGRESS.md row "Mod spike (real Balatro)" to ✅
   only when **both** the Windows and Linux legs pass.

### T2 — Remove the local-import workaround (after public repo T1 merges) — ✅ DONE (2026-12-22)

1. Delete the UI's local safetensors-import path (search `ui/` and
   `crates/barlo-core/src/models/` for "import"/"workaround").
2. Verify against the live registry: all three models download with
   SHA-256 + revision pinning and load in the candle engine; update
   notifications fire on a registry revision bump (test with a local file
   server if needed).
3. Run `cargo test -p barlo-core` + the parity CI gate.
Acceptance: fresh machine (or wiped `$APPDATA/barlo-client`) can install and
   run all three models with no workaround, no terminal.

### T3 — Fresh-machine walkthrough + clean-VM uninstall checklist — 🟡 CHECKLIST WRITTEN (2026-12-22); EXECUTION PENDING

1. ✅ Write `scripts/clean_vm_checklist.md`: exact steps to verify on a fresh
   Windows 11 VM and a macOS VM (or borrowed machines): install → onboarding →
   mod install → run → uninstall → verify zero residue (no `Mods/barlo-client`,
   Lovely injector files restored from `.barlo-backup`, `$APPDATA/barlo-client`
   removable).
2. ⏳ Execute the Windows leg on the desktop (a real machine is acceptable for
   the first pass; note any VM-only caveats).
Acceptance: checklist exists and the Windows leg is executed with results
   recorded in PROGRESS.md; macOS leg is scheduled (needs a Mac).

### T4 — macOS Lovely launch helper (decide, then maybe implement) — ✅ IMPLEMENTED (2026-12-22); macOS verification pending

Decided option (a): the app offers a **Launch Balatro (Lovely)** button that
runs `run_lovely_macos.sh` (no admin rights needed). Implemented the Tauri
`launch_game_lovely` command (macOS only, script presence checked, spawns via
`/bin/bash` detached) and the button on Play/Setup. Folded into T3's checklist
for real-Mac verification.

### T5 — Release infrastructure (Phase 2 start, after T1–T3)

Follow §10 Phase 2: generate updater keys via `scripts/gen_keys.sh` (private
key → CI secrets only), wire the Tauri updater, publish the full 960-state
inference corpus as a pinned release asset (needs the public repo's
`dump_inference_corpus.py` first), test the tamper path (bad signature must
refuse), and run `make_release.sh` for a v0.9.x or v1.0.0 tag.

---

## 11. Pitfall checklist (give this to whoever builds it)

1. **Never re-implement the observation encoder** — embed the pinned
   upstream `sim` crate and call its `BalEnv`. This is the single most
   common way AI-advice projects drift from their trained model.
2. **Pin everything:** upstream commit, Lovely version, candle version,
   Cargo.lock, registry revision. Update deliberately + re-run parity.
3. **Write the state file to the save directory, not the game directory**
   (Program Files is not writable without admin).
4. **Atomic file writes** (lock file or tmp+rename); the app must survive
   torn files and game crashes.
5. **Hidden info:** build obs with `obs_hide_face_down: true`; never render
   UI from the raw dump; face-down jokers show as "?".
6. **Only act at settled decision points**; ignore dumps during
   transitions/menus or you will advise on a half-updated state.
7. **Numerical parity is a release gate**, not a nice-to-have: float32,
   same op order, same layernorm eps/attention scale; test on ≥ thousands of
   decisions incl. packs, bosses (The Eye/The Mouth), Blueprint/Brainstorm,
   reorder states, and hidden cards.
8. **Registry schema versioning:** clients reject unknown registry versions;
   never silently reinterpret fields.
9. **Never overwrite a model revision in place** — store per revision. A
   user-approved update activates the new verified revision and prunes the
   superseded revision for that model (§5.4.1); different models are never
   touched. Update activation/cleanup must be verified by tests.
10. **Backup before touching Lovely injector files (`winmm.dll` on Windows,
    `liblovely.dylib`/`liblovely.so` elsewhere)**; refuse to overwrite a
    non-Lovely file; uninstall restores exactly.
11. **Balatro version check** (1.0.1o) with a soft warning, never a crash;
    `pcall` the whole mod update body.
12. **Signing keys:** updater private key in CI secrets only; test the
    tamper path (bad signature must refuse).
13. **Windows SmartScreen / macOS Gatekeeper** expectations documented; do
    not ship a "run this terminal command" workaround — that defeats the
    product goal. Unsigned v1.0 relies on GUI-only "Run anyway" / "Open"
    steps and SHA-256 checksums; signing is a fast-follow.
14. **No admin rights anywhere** in the install/run path.
15. **Local-only by design:** no cloud inference, no state uploads; if
    telemetry is added, opt-in and audited.
16. **Attribution:** MIT headers for ported AnteZero files; license check
    for Lovely distribution before bundling (Phase 0 task: read its license;
    if it forbids redistribution, download it from the official release in
    the installer instead of bundling).
17. **Cross-platform file paths:** use `dirs`/`pathbuf` everywhere; Proton
    save dirs differ (`compatdata/2379780/pfx/...`) — autodetect from
    `libraryfolders.vdf`.
18. **Multiple profiles:** the save dir is shared; the mod writes one file,
    include profile id (`G.SETTINGS.profile`) in the wrapper so the app can
    show which run it is reading.
19. **UI language:** plain words, no ML jargon, always show the current
    model name and its win rate as context.
20. **Logs:** everything the app does is in a local log with rotation; the
    "report a problem" button bundles it (opt-in).

---

## 12. Decisions log (updated 2026-12-21)

- **Signing:** DECIDED — no budget for v1.0; ship unsigned with GUI-only
  SmartScreen/Gatekeeper instructions + SHA-256 checksums + GitHub
  attestations. Revisit after release (Windows standard cert; Apple Developer
  ID $99/yr).
- **Updater signing (minisign/ed25519):** DECIDED — private key generated
  offline (`scripts/gen_keys.sh`), stored only in CI secrets; tamper path must
  be tested before release (task T5).
- **Telemetry:** DECIDED — none by default; opt-in anonymous "app version +
  model id" ping only. Local-only otherwise; game state never leaves the
  machine.
- **Nexus Mods:** review submission rules in Phase 2.
- **App icon/branding:** OPEN — needed before release.
- **Replay viewer for non-owners:** OPEN — likely yes, cheap (reuse barlo's
  HTML viewer); note as Phase 1/2 stretch.
- **macOS Lovely launch helper:** DECIDED + implemented (option a: **Launch
  Balatro (Lovely)** button runs `run_lovely_macos.sh`); real macOS
  verification pending in T3.
- **"Submit your runs" opt-in data collection:** DEFERRED — design the
  submission schema later (see `barlo-internal/PLAN.md` §7); it must remain
  opt-in and explicitly consented; do not build in v1.0.

---

## 13. Pinned references (verify before starting)

- Upstream AnteZero: `github.com/namecallfilter/antezero`, commit
  `4475dadcdebca50653143f1a6d8185f82c69ddc3` — `sim/` (crate with
  `from_dump` + `BalEnv` obs), `agent/src/antezero_agent/models/` (Policy),
  `mod/src/state.lua` (serializer), `mod/src/core.lua` (settled checks).
- Lovely injector: `github.com/ethangreen-dev/lovely-injector` v0.10.0
  (MIT; pinned release asset URLs + SHA-256 checksums live in
  `crates/barlo-core/src/game/paths.rs`).
- candle: `github.com/huggingface/candle` (MIT/Apache-2.0).
- Contrafy bridge (read-only HTTP mod pattern, MIT):
  `github.com/contrafy/balatro` (`game_mod/`).
- Barlo public repo: `github.com/nickzltk/barlo` — `models/registry.json`,
  `src/barlo/play/decoder.py` (friendly names), `docs/SEED-HYGIENE.md`.
- HF models: `huggingface.co/nickzltk/barlo`.

---

## 14. Definition of done (v1.0)

A non-technical person with Steam + Balatro can: download one installer →
click install (no admin) → open app → Balatro is found and the Client Bridge
Mod + Lovely set up automatically (no install choice) → restart Balatro →
start a run → press **What would Barlo do?** → read an
understandable recommendation in < 1 s → get a friendly toast when a new
model drops → click download → app auto-updates itself. Everything it ever
writes is removable via the app's Uninstall, including the mod and backups.
No terminal, no Python, no admin rights, no state leaving the machine.
