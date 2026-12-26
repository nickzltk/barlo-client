# Implementation progress

_Last updated: 2026-12-26._

This tracks what has been built against `PLAN.md` and what remains. Phase 0
(feasibility) is complete locally; Phase 1 (MVP) is substantially implemented.
The real-game Linux/Proton validation leg passed on 2026-12-22; Windows
real-game testing on the dev machine passed on 2026-12-23 (clean-VM testing is
not planned).

## Phase 0 — Feasibility spike

| Item | Status | Notes |
|---|---|---|
| Sim embed spike | ✅ Done | `vendor/antezero-sim` (upstream commit `4475dad…`, MIT) with additive `BalEnv::from_game`. `tests/observation.rs` checks byte-identical obs/sel/mask/specs/hctx between live env buffers and `Game::from_dump` → `from_game` on multiple seeds/states, including blind-select not being auto-advanced. |
| Policy port spike (candle) | ✅ Done | `crates/barlo-core/src/inference/{policy.rs,hand_select.rs}`. Verified against upstream torch policy: **960/960 actions and 960/960 picks identical** across blind select, hand select, shop, all five pack types (barlo-green, 8 seeded games). Value logits max abs diff ~1e-5. 43-state golden fixture committed at `tests/data/parity/policy-v1/obs-v1/golden_fixture.jsonl`; script to regenerate in `scripts/make_golden.py`. |
| Weight export | ✅ Done (in barlo repo) | `scripts/export_inference.py` moved to the public `barlo` repo; writes `model.safetensors` + `model.json` from `model.pt` (torch state-dict names preserved, manifest with source/safetensors hashes, config, tensor manifest, model_id). Publishing/CI (`publish-model.yml`, `scripts/publish_model.py`) uploads both files, verifies the HF tree, updates + signs `models/registry.json` (PLAN §5.4.2/§8). |
| Mod spike (real Balatro) | ✅ Done | Windows real-game testing on the dev machine passed (2026-12-23; clean VM not planned). Linux laptop (Balatro 1.0.1o via Steam Proton 11, Plasma deck, barlo-green): fixed Proton install to use Windows `winmm.dll` + `AppData/Roaming/Balatro/Mods`; mod loaded and 720 unique settled dumps across 2 runs parsed with 0 app errors, 282 recommendations 25.6–42.4 ms (avg 35.4 ms). Covered `BLIND_SELECT`, `SELECTING_HAND`, `SHOP`, all 5 pack types, and face-down cards (The Wheel); no hidden info shown; heartbeat stable; stale after >10 s; uninstall removed `winmm.dll`/mod/config/manifest (left `barlo_state.json` + Lovely runtime `Mods/lovely` — noted). |
| Tauri spike | ✅ Done | Tauri 2 shell compiles (`cargo check -p barlo-client`) with background watcher, registry fetch, model download/import, Ask button, mod install/uninstall, settings and logs. |

## Phase 1 — MVP

| Area | Status | Notes |
|---|---|---|
| Onboarding/game detection | ✅ Core + UI | Steam `libraryfolders.vdf` parsing, Windows/macOS/Linux paths, Proton save dir detection, manual folder picker/input fallback. |
| Mod install/backup/restore/health | ✅ Done | Pinned Lovely v0.10.0 assets + SHA-256, tar.gz/zip extraction, refuse non-Lovely `winmm.dll`, existing external Lovely/Steamodded detection + reuse (never overwritten/removed); Barlo-owned Lovely files are refreshed from the pinned v0.10.0 release, `.barlo-backup` restore, manifest with per-file Lovely source, hash health check. Setup installs companion mod v0.5.0 (UI name: **Client Bridge Mod**). Setup checkbox **Hide Lovely console on Balatro startup** (default on) appends/removes `--disable-console` in Steam `localconfig.vdf` LaunchOptions across platforms (and passes it to the macOS Lovely launcher), preserving other options and restoring the prior value on uninstall. Unit/integration tested. Companion mod 0.5.0 dumps decision states plus win/game-over control screens, adds the opt-in action protocol (`allow_actions` + bounded one-shot command/ack files), supports Endless Mode / new-run control actions, and includes the default-off profile/save guard (`ai_runs_count` in `barlo_config.json`). |
| Auto-update (2026-12-24) | ✅ Implemented; real release verification pending | `tauri-plugin-updater` registered with GitHub Releases `latest.json` endpoint + public key in `tauri.conf.json`; `bundle.createUpdaterArtifacts: true`; startup auto-check (configurable) + manual Settings check; top banner with Download & install/Later, progress, restart prompt (Linux; Windows installer auto-restarts); upgrade lockouts while model download/setup runs; `dismissed_update_version`/`auto_check_updates` settings; updater commands (`check_app_update`, `install_app_update`, `dismiss_app_update`, `set_auto_check_updates`, `restart_app`). `release.yml` builds Windows NSIS + Linux AppImage/deb, requires `TAURI_SIGNING_PRIVATE_KEY`, signs deb if needed, generates/uploads `latest.json` via `scripts/make_latest_json.py` (4 unit tests); macOS removed from matrix (Windows/Linux only). Tamper-refusal + real update test pending on built release. |
| Clean uninstall/cleanup (2026-12-24) | ✅ Implemented; real OS-uninstall verification pending | Core `cleanup_all` (uninstall Client Bridge Mod/Lovely + restore backups, preserve external Lovely/Steamodded/unrelated mods, then delete app data dir; aborts before deleting data if mod cleanup fails, preserving manifest); 3 new core tests. In-app `cleanup_all` command (refuses during setup/download/update; stops watcher/autoplay, drops engine cache, logs before delete; UI confirms exact paths, then alerts and quits) + Settings **Remove all Barlo data & Client Bridge Mod**; Setup keeps **Uninstall Client Bridge Mod & restore backups**; headless `barlo-client --uninstall-cleanup` + `run_uninstall_cleanup`; Windows NSIS `NSIS_HOOK_PREUNINSTALL` hook with `%APPDATA%` fallback; Linux `.deb` `prerm`/`postrm` scripts that clean per-user data only on remove/purge (never upgrade) with fallback. 4 `barlo-client` lib tests pass. |
| Automatic Client Bridge Mod setup (2026-12-24) | ✅ Implemented; real-game re-check pending | No install/decline choice: once Balatro is found, Lovely + Client Bridge Mod install/upgrade automatically in the background (startup + game-folder selection). `helper_setup_check` in core classifies missing/drifted/old mod versions vs newer (no downgrade) and conflict files; dashboard exposes `helper_setup` (`installing`/`ready`/`error`/`suppressed`/`idle`, `needs_restart`, structured `conflict`/`offline`/`io_locked`/`other` errors with Retry); one auto attempt per session/version prevents retry loops. Explicit Uninstall persists `helper_auto_suppressed` so it stays uninstalled until Set up/Repair or a game-folder change. UI consolidated to one Client Bridge Mod Setup card (repair/reinstall, uninstall & restore, disclosure line requested, Advanced details/console checkbox); onboarding removes the companion-mod choice and models-only button, shows automatic-setup disclosure; Play shows progress/error/uninstall cards, restart reminder, and success toast. Copy renamed to **Client Bridge Mod**. Tests: 22 `mod_install` tests (incl. 3 setup-check + 3 cleanup tests) + 4 `barlo-client` unit tests pass; manual checklist updated. |
| Game watcher | ✅ Done | 200 ms poll, lock file skip, 8 MB cap, seq tracking, corrupt retries (3 then waiting), stale detection (>10 s), version soft-warning. Unit tested. |
| State → observation | ✅ Done | Exact upstream encoder via vendored sim; `obs_hide_face_down: true`. |
| Inference pipeline | ✅ Done | CPU candle policy, greedy action + 5-step card picker + HandMasker; ~30 ms/decision in release on the dev machine. |
| Ask button + recommendation panel | ✅ Done | Friendly action label, highlighted cards, confidence %, critic value, model name/headline disclaimer, error states. Play tab (2026-12-23 refinement round): custom model dropdown top-left (names only); model-neutral **Advise** / **Play** mode switch, **Ask** (gray when Auto is on) + Auto switch and inference-ms badge top-right; dynamic top row (10 compact joker/consumable cards fit; consumables wrap below jokers if needed; jokers wrap only when full row overflows); hand at bottom with in-place pick highlights; shop recreation with Next Round above Reroll left of a backed shop shelf, dynamically sized voucher and booster-pack panels (min widths, horizontal neighbors, vertical in-panel wrapping, multi-line booster names, prices on their own line and spacing for highlighted cards); floating recommendation cards ("Top engine move" / "Second engine move") with larger order tiles, single-line guidance, no scrollbars (wide dual cards stack), confidence bars pinned to the bottom with the yellow→green fade, blue outlines (dark blue for dual-move reorder, red for discard, full-strength on debuffed cards), no footer blind-progress bar, centered tarot/joker text, and jokers kept in place with only to-move highlights plus removal of satisfied reorder recs. Meaningful joker reorders show the best non-reorder alternate; identity reorders are replaced. Busy-state updates no longer replace the play view; hand-order-only and joker-order-only state changes reuse the last recommendation (`decision_fingerprint`) and show a tiny refresh icon only on the affected recommendation box. Reorder recommendations remember seen joker orders per shop/blind and fall back to the best non-reorder alternate if the model tries to cycle back to an earlier order. Round-eval screens show a “press Cash Out” prompt instead of asking the model. Sidebar chips no longer prefix “Model:” / “Game state:”. Pack/hand labels are concise ("Pick {card}", "Open {pack}", renamed booster packs, no pick-count/skip badges). |
| Play mode (opt-in autoplay) | 🟡 Implemented; real-game verification pending | Model-neutral mode switch **Advise** / **Play** (default Advise), **Preview** (always on in manual play; toggle appears when Auto is on) showing the classic Top engine move recommendation before moves, manual **Play next move**, Auto arming with **Start auto-play** / **STOP** on the same button (STOP stays in Play mode), Auto options **Starts new runs** and **Goes into endless** under Auto, adjustable move delay with live slider, deterministic round-eval cash-out, clickable move history with ante/blind/shop context, status/Stop, capability gating on companion mod 0.5.0 / action protocol 1. Auto stays ticked when execution is interrupted (only user actions uncheck it); stale states wait/resume instead of stopping. Endless Mode and new-run control screens are captured without a model observation and executed via `continue_endless` / `start_new_run`. `crates/barlo-core/src/autoplay.rs` validates all executable action IDs and ordered/forced/Death/reorder payloads; per-shop/blind reorder loop memory suppresses seen/satisfied joker orders and falls back to the best non-reorder alternate. Mod `src/act.lua` validates/executes the whitelisted action subset via `G.FUNCS`, reorders hand cards for play order and Death, supports joker reorder, and uses a non-blocking highlight/settle/press/settle state machine; mod 0.5.0 acks immediately after execution, tolerates harmless sequence bumps when `mod_sig` matches, and force-settles state after actions with longer timeouts. Setup installs Client Bridge Mod v0.5.0 automatically (no install choice). Lua/LuaJIT mocks and core tests pass; real Balatro end-to-end autoplay still needs the M6 checklist in `docs/AUTOPLAY_PLAN.md`. |
| AI-supported run protection | ✅ Implemented; real-game verification pending | Setup checkbox **AI-supported runs count for unlockables, stake stickers, achievements, etc.** (default off) writes `ai_runs_count` to `barlo_config.json`. With it off, the companion mod ports upstream AnteZero's profile/save guard: once you ask the AI in a run, profile progress/unlocks/discoveries/achievements are set aside and restored when the run ends, while next-run choices and player settings are preserved. |
| Model metadata / client separation | ✅ Done | Removed hardcoded Barlo model IDs/win rates from the UI; model cards render generic `benchmarks` metadata from the signed registry (White/Gold win rates with an All decks row and per-deck rows, with "no data" where unavailable), and labels/errors use model-neutral wording. |
| Model manager | ✅ Done | Registry + Minisign signature verification (embedded Ed25519 public key, cached offline/304 copies re-verified before use), strict schema validation, ETag/offline cache, resumable exact-size + SHA-256 verified downloads of both `model.safetensors` and `model.json` (2 MB cap) with progress/cancel, per-revision store, ready-marker/registry verification before select/load, update tracker + UI Download/Later banner. Successful updates to a selected model auto-activate the new revision, clear its engine cache, and prune superseded revisions of that model only; Models UI lists every installed revision with select/delete and shows revision + truncated SHA-256. T2 (2026-12-22): temporary local-import workaround removed; verified live registry downloads + candle load for all three models (`live_registry_downloads_all_models_and_loads_candle`, ignored network test). Local folder import restored (validated manifest + safetensors) 2026-12-23. |
| Error states | ✅ Done | No game, mod not installed, waiting/no state, stale state, game version warning, no model, model load/inference failure; one-click fixes where applicable. |
| Logs | ✅ Done | Rotating local log file, viewable in Settings. Optional **Developer trace** toggle writes JSONL of settled raw states, recommendations and autoplay commands/results to `traces/trace-*.jsonl` for replay/model development (off by default). |
| CI | ✅ Added | `.github/workflows/ci.yml` (fmt, clippy -D warnings, tests, Tauri check across 3 OS), `parity.yml` (downloads pinned model, exports safetensors, runs golden parity gate), `release.yml` (unsigned installers + checksums + attestations). |
| Real-game/manual verification | 🟡 In progress | Linux/Proton leg passed and Windows real-game testing passed on the dev machine (see Phase 0 row). T3 checklist written (`scripts/clean_vm_checklist.md`); clean VM not planned for Windows; remaining: macOS leg. |
| MacOS/Lovely launch | ✅ Implemented (Mac test pending) | Lovely on macOS requires launching via `run_lovely_macos.sh`; T4 option (a) adds a **Launch Balatro (Lovely)** button (Play/Setup) backed by the `launch_game_lovely` Tauri command. Real macOS verification is in `scripts/clean_vm_checklist.md`. |

## Model/client compatibility matrix (2026-12-22)

The client fails closed before downloading/loading/running a model whose
contract it does not understand (`barlo/CONTRACTS.md` protocol; `PLAN.md`
§6.1). Current supported matrix:

| Contract | Supported by this client | Enforcement |
|---|---|---|
| Artifact format (C6) | `barlo-safetensors-v1`, `barlo-safetensors-v2` (policy v2/HL-Gauss), `barlo-safetensors-v3` (unreleased hand reorder) | registry `format` + `contract` gates + `ModelManifest` validation |
| Architecture (C3) | `policy` `v1` (baseline, incl. action schema v2 hand reorder) and `v2` — config-driven `d_model`/`layers`/`heads`, `deck_emb=true`, scalar or HL-Gauss `value_bins`/`value_range` | manifest arch/config validation + full tensor-shape validation in `Policy::load`; synthetic action-schema and policy-v2 parity tests; `policy-v2/obs-v1` fixture |
| Runtime | `candle-policy-v1` / `candle-policy-v2` (Rust CPU; legacy aliases normalized) | manifest `runtime` validation |
| Observation (C1) | `v1` — 8,282 floats + 44 selection floats | manifest `obs_schema` + inference `validate_input` |
| Actions (C2) | `v1` — 152 action ids + 32 selection verbs; `v2` — v1 + `REORDER_HAND` (153 + 33). A v1 model gets exactly the v1 prefix | manifest `action_schema` + `validate_action_schema` + decoder |
| Environment (C5) | `v1` — sim commit `4475dadcdebca50653143f1a6d8185f82c69ddc3`; `v2` — that commit + the hand reorder patch | manifest `env_schema`/`sim_commit` + pinned vendored sim |
| State | stateless | manifest `state`; stateful models rejected |
| Required features | none | manifest `required_features`; unknown required features rejected |
| Legacy manifests | v1 baseline (no new contract fields) | accepted only after full legacy format/arch/config/tensor validation |

- Old client + new model: protected by the already-shipped `format` and
  `min_client_version` registry gates; incompatible models must bump one of
  them. Incompatible revisions are not advertised as updates and never
  auto-replace a working cached compatible revision.
- New client + old model: legacy v1 manifests are accepted as the explicit v1
  baseline; future incompatible contracts must either get versioned
  encoder/decoder support or be refused.
- Golden parity fixtures live per architecture + schemas at
  `tests/data/parity/<arch-id>-<arch-version>/obs-<obs-schema>/golden_fixture.jsonl`,
  in a folder `actions-<action-schema>` there for action schemas after v1
  (current: `tests/data/parity/policy-v1/obs-v1/golden_fixture.jsonl`). No v2
  model exists yet, so `obs-v1/actions-v2/` holds only the torch answers of a
  tiny synthetic model; the first real v2 model needs its own golden fixture.
- Compatibility tests: `crates/barlo-core/tests/compat_matrix.rs`,
  `crates/barlo-core/src/compat.rs`, `crates/barlo-core/tests/models.rs`,
  `crates/barlo-core/src/inference/engine.rs` and `tests/parity.rs`.
- Same-family config variants (`policy` v1 with different `d_model`/`layers`/
  `heads`) are supported by deriving all dimensions and every expected tensor
  shape from validated config; new architecture families still fail closed
  until dispatched/implemented. A tiny synthetic (`d=16`, 1 layer, 2 heads)
  torch-vs-candle parity test guards this path.

## Phase 2 — Ship v1.0 (in progress)

- ✅ Tauri updater plugin wiring + signed updates + `latest.json` generation (2026-12-24); one-time secret/real-update verification pending.
- ✅ Clean uninstall/cleanup: in-app cleanup, headless `--uninstall-cleanup`, Windows NSIS hook, Linux `.deb` prerm/postrm (2026-12-24); real uninstall verification pending.
- Windows EV/standard signing / Apple Developer ID notarization (decided: unsigned v1.0 with GUI-only first-launch instructions + SHA-256 + attestations).
- SmartScreen/Gatekeeper help page, Steam Deck/Linux polish (Proton `winmm` DLL override automated in the prefix on install/uninstall, 2026-12-22), performance/RAM pass, website/README download page, Nexus Mods submission review.
- Optional opt-in telemetry (currently none; local-only by design).

## Phase 3 — Later

Not planned now (PLAN §10).

## Open technical notes

- Upstream `sim` crate did not expose a way to build the observation from a
  dumped `Game`; we vendored the crate and added `BalEnv::from_game` (13 lines
  + doc comment). Keep that patch minimal when re-pinning upstream. The crate
  also has the `barlo-env-v2` patch from the public `barlo` repo.
- `scripts/export_inference.py` now lives in the public `barlo` repo alongside
  `scripts/publish_model.py`, `scripts/sign_registry.py` and
  `models/registry.json.minisig`. The live registry carries the v1.1
  `safetensors_*` / `model_json_*` / `format` / `min_client_version` fields;
  keep `registry.json` and `registry.json.minisig` in sync when publishing.
- Golden fixture in `tests/data/parity/policy-v1/obs-v1/golden_fixture.jsonl` is a 43-state smoke
  corpus (~1.9 MB). The full 960-state corpus was generated and verified
  locally; publish it as a pinned release asset for CI when the release exists.
- The companion mod reads `barlo_config.json` from Balatro's save directory via
  `love.filesystem` (a copy is also kept in the mod folder); the app writes it
  there through the Setup/Settings controls.
- T1 findings from the Linux/Proton real-game session (some may be model
  issues rather than client issues). Client fixes C1 (`REORDER_JOKERS`
  decoding/highlighting/order label), C2 (HUD dynamic joker values) and C3
  (uninstall residue) are done (2026-12-22):
  - `REORDER_JOKERS` is ambiguous and very frequent. The label never states the
    target order; with two jokers either order produces the same instruction.
    In later states it highlighted hand cards and/or all jokers with no clear
    action (possibly hand or joker reordering). **Fixed in the client
    (2026-12-22):** picks now map to joker positions, the label shows the full
    resulting order (`#pos label → …`), and only the jokers area is
    highlighted (`tests/observation.rs` covers 3- and 7-joker cases). The
    model-side over-selection is tracked in `barlo-internal` M1.
  - The same generic `REORDER_JOKERS` prompt appeared when the model may have
    wanted to skip or act in a pack: second pick of a mega Standard pack,
    Celestial/Planet pack, an Arcana pack (where it later correctly picked
    Magician on two specific cards in another pack), and a Spectral pack with
    Ouija/Cryptid (it highlighted 4 hand cards even though Cryptid takes 1
    card and Ouija takes none).
  - Needed reordering use cases the client/decoder can't express clearly:
    moving Blueprint in the shop before opening a pack, reordering hand cards
    before playing (and for Death card targeting), and joker ordering.
  - HUD/decoder question: Popcorn joker's mult was not shown in the app's
    state HUD; it may still be encoded in the model observation. **Fixed in
    the client (2026-12-22):** decoded dynamic joker details from obs columns
    `f[14]`/`f[15]`/`f[17]`/`f[22]`/`f[23]` (Popcorn `+N Mult (-4/round)`,
    Invisible Joker rounds left/ready to sell, chip/round counters, generic
    `+Mult`/`×Mult`) and render them on joker cards.
  - Face-down cards (The Wheel boss, 13 dumps with a `facing: "back"` hand
    card) did not reveal hidden info in the UI; the model asked to discard an
    unknown card and then "reorder jokers" on the remaining unknown card.
    It never suggested sorting by suit/rank to identify the face-down card.
  - Invisible Joker (copies a random Joker on sell) was picked up; the tester
    was unsure whether its state is encoded and it was never recommended to
    sell it (could be model choice or missing encoding).
  - Working correctly in the same session: blind select, hand select, shop,
    Standard pack first pick, Tarot/Arcana Magician on two specific cards,
    a Spectral pack, and using a tarot card on a specific hand card.
  - Uninstall left `barlo_state.json` in the save dir and Lovely's own
    runtime `Mods/lovely/` logs/dumps; `winmm.dll`, mod files, config and
    manifest were removed and saves/profiles were untouched. **Fixed in the
    client (2026-12-22):** uninstall now removes `barlo_state.json`/`.lock`,
    removes `Mods/lovely` when Barlo installed Lovely itself (never when
    reusing an existing external Lovely), and removes the Mods dir if empty;
    tests cover both owned and external-Lovely cases.
  - The tester sometimes intentionally did not follow a recommendation (e.g.
    used The Emperor instead), so later states may diverge from model intent.
- Updater keypair generated 2026-12-24 at `~/.tauri/barlo-updater.key` (public
  key embedded in `src-tauri/tauri.conf.json`). Before the first release, put
  the private key content into GitHub secret `TAURI_SIGNING_PRIVATE_KEY` (no
  password) and keep an offline backup; losing it breaks future updates.
- While settled at a decision point the mod refreshes the wrapper timestamp
  every 2 s with the same `seq` (a heartbeat). The watcher uses the observation
  fingerprint so a heartbeat does not clear the recommendation, while a closed
  game goes stale after 10 s.
