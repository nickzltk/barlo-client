# Client TODO — compatibility protocol + T1 follow-ups

Scope: **`barlo-client` only**. Cross-repo contract reference:
`barlo/CONTRACTS.md` §Model/client compatibility protocol and `PLAN.md` §6.1.
Work top to bottom; finish and test each task before starting the next.

## A. Model/client compatibility (near-release priority)

- [x] **1. Contract constants + `model.json` manifest validator**
  - Add a client compatibility module (`crates/barlo-core/src/compat.rs`)
    with supported contract constants (format, arch id/version, runtime,
    obs/action/env schema, pinned sim commit, state contract, required
    features).
  - Parse and strictly validate the full manifest contract; treat manifests
    with no new contract fields as the explicit **legacy v1 baseline** only
    after validating format/arch/config/tensors; reject partial/unknown
    contracts with a clear “unsupported model — update Barlo Client” error.
  - Validate state contract (stateless only for now; reject stateful),
    required/optional features, tensor spec shape/dtype, optional
    `min_client_version`.
  - Unit tests for legacy, new v1, missing fields, unknown arch/runtime/schema/
    feature, stateful rejection, bad tensor specs.
- [x] **2. Wire manifest validation into model load + policy loading**
  - Use the manifest validator in `Policy::load` and `ModelStore`
    verify/download paths; validate config/arch and all tensors (names,
    shapes, dtypes) against the manifest before loading weights.
  - Reject unsupported/mismatched models before inference; fail closed.
  - Tests: legacy v1 model loads, unsupported manifest/config/tensor fails,
    manifest-vs-safetensors mismatch fails.
- [x] **3. Inference-boundary schema validation**
  - Validate observation length/layout, selection vector, action count/names,
    mask length, specs/hctx dimensions and decoder agreement before
    inference.
  - Unknown action index or mismatched action/decoder schema = hard error,
    never fallback mapping or padding/truncation.
  - Tests for obs/action/mask/decoder mismatches and unknown action.
- [x] **4. Registry/model-manager compatibility gating + UI**
  - Filter/reject incompatible models before download, selection and load;
    show a clear “unsupported model / update Barlo Client” state in Models/Play.
  - Never auto-replace/auto-activate a working cached compatible revision;
    keep the last compatible revision usable and prompt for app update.
  - Compatibility metadata mirrored from registry/manifest when present;
    tests for old-client/new-model gate (`format`/`min_client_version`),
    legacy v1, unsupported registry/model entry.
- [x] **5. Compatibility test matrix + parity fixtures**
  - Add rejection/backward tests for both directions and a golden parity
    fixture path per architecture + observation schema; keep existing 43-state
    fixture green.
  - Document supported contract matrix in `docs/PROGRESS.md`/`PLAN.md`.
- [x] **6. Config-driven same-family models + arch dispatch (future-ready)**
  - Remove hardcoded `D = 384` assumptions where feasible, derive dims from
    validated config, validate every tensor shape, dispatch by arch id/version,
    and parity-test a tiny synthetic model; new arch families remain explicit
    fail-closed until implemented.

## B. T1 real-game client follow-ups (from `docs/REAL_GAME_T1_VERIFICATION.md`)

- [x] **7. Reorder filtering + ping-pong guard**
  - Expose `reorder_may_matter` in the observation path and mask
    `REORDER_JOKERS` when false (re-ask once, like no-op skip).
  - Add ping-pong guard / show best non-reorder action when the user just
    followed a reorder and the board otherwise has not changed.
  - Tests with captured real-game states (shop/pack/blind-select,
    Duo+Mystic Summit order-sensitive board).
- [x] **8. T1 display fixes**
  - Cerulean Bell: include forced card(s) in `picked`/order label and
    highlighting.
  - Death: label picks as `copy #source → #target`.
  - Packs: decode/display remaining choices (`s[30]`, e.g. “Pick 1 of 2 left”)
    and make `SKIP_PACK` clearly visible.
  - The Fool: read `last_tarot_planet` from the dump and show what Fool will
    create in the HUD (display-only hint; model still does not see it).
  - Optional: show Blueprint/Brainstorm current copy target.
- [x] **9. T1 offline replay + regression fixtures**
  - Replay the 720 captured dumps offline with the real model and assert
    reorder filtering, second pick/skip, targeted picks, and non-reorder
    recommendations unchanged except where masked.
  - Add small synthetic/trimmed fixtures for pack choices=2, forced card,
    Death, face-down, stone; update T1 verification docs.

## Notes

- Reorder advisor behavior (updated 2026-12-22): `CandleEngine::recommend`
  returns the model's best action; meaningful `REORDER_JOKERS` recommendations
  are returned together with the best non-reorder `alternate_action` (mask
  `REORDER_JOKERS` once), while identity/no-op reorders are never shown — the
  best non-reorder action is promoted to primary.
- Do not edit `vendor/antezero-sim` contract behavior ad hoc; any obs/action/
  env change is a coordinated cross-repo contract bump.
- Do not change `barlo` or `barlo-internal` from this checklist; their work is
  tracked there.
- New manifest contract fields follow `barlo/CONTRACTS.md`: `format`,
  `arch: {id, version}`, `runtime`, `obs_schema`, `action_schema`,
  `env_schema`/`sim_commit`, `state`, `required_features`,
  `optional_features`, `config`, `tensors`; legacy v1 manifests without these
  fields map to the v1 baseline only after strict validation.
