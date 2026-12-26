# Model next steps — what `barlo-client` workers need to know

Companion to `barlo-internal/docs/NEXT-PLAN-2026-12-23.md` (the training-side
plan; read it first). This file only lists the **client-side** consequences
and requirements. Nothing here blocks current models; everything here must be
done before any obs-v2/action-v2 model can be published.

## Context

- Current models use obs schema v1 (8,282 floats) / action space v1 / sim
  commit `4475dadc…`. `barlo-internal` is building an obs-v2 candidate
  (`antezero_obs2` worktree, 8,282→8,488 base from `deck_stats` plus new
  groups) and possibly cash-out consumable actions.
- Compatibility protocol: `PLAN.md` §6.1 here and `barlo/CONTRACTS.md`
  §Model/client compatibility protocol. Old clients must reject new models;
  new client support must be released before the model is published.

## Client work items (in order)

1. **Vendored sim sync** — when the obs-v2/sim commit is frozen upstream, port
   it into `vendor/antezero-sim` (keep the minimal `BalEnv::from_game` patch)
   and update `crates/barlo-core/src/inference/observe.rs` group handling and
   `PolicyInput` sizes. The candle `Policy` input dims/offsets must match the
   new schema exactly; golden parity fixture must be regenerated
   (`tests/data/golden_fixture.jsonl` via `scripts/make_golden.py` against the
   torch reference).
2. **Decoder/UI for new groups** — decode and display: `recent_hands` (last 3
   hand scores/types), `best_hand` (top-3 run-best hands), `bosses_seen`,
   `last_tarot_planet` (show "The Fool will create X"), stone-card identity
   masked, remaining-deck/joker/consumable stacked counts. Keep the existing
   stone-only rendering consistent with the now-masked observation.
3. **Scored-cards highlight** — mark which picked cards actually score for the
   declared hand (kicker cards do not). Use the same hand-eval logic as the
   policy (`crates/barlo-core/src/inference/hand_select.rs` /
   `decoder.rs`), so users see why e.g. a bonus king kicker is neutral.
4. **Cash-out consumables** — if `barlo-internal` confirms the real game
   allows it (their W1.5): extend `crates/barlo-core/src/autoplay.rs`
   whitelist + `mod/src/act.lua` executor to run `USE_CONS_*`/`SELL_CONS_*`
   during the round-evaluation screen, mirroring the in-game rules exactly.
   Keep capability gating (mod version / action protocol) so old mods fail
   cleanly.
5. **Compatibility gating** — for every model that needs the new obs/action/
   env schema: new `format` or higher `min_client_version`, and new manifest
   fields (`obs_schema`, `action_schema`, `env_schema`, `arch`/`runtime`,
   required features). The client must validate these before load, reject with
   a clear "update Barlo" message, keep cached compatible revisions usable,
   and never pad/truncate/guess inputs or map unknown actions.
6. **Do not regress** — keep the existing `reorder_may_matter` filtering and
   reorder-loop memory (`engine.rs`, autoplay), no-op reorder skipping, and
   the developer-trace toggle (`traces/trace-*.jsonl`). Internal (W1.4) will
   consume those traces to diff sim vs real game; keep the format stable.

## Testing

- Add unit tests for every new decoder group (stone masking, fool target,
  recent/best hands, counts) and for rejection of unsupported
  formats/schemas (old-client-rejects-new-model).
- Regenerate + pin the golden parity fixture for the new schema and run the
  parity CI gate before any release that loads obs-v2 models.
- Re-run the real-game autoplay checklist (M6 in `docs/AUTOPLAY_PLAN.md`)
  before shipping cash-out consumable support.

## Draft obs-v2 layout in progress (2026-12-24, `antezero_obs2` worktree)

Internal has built a draft obs-v2 simulator (`/home/nltk/antezero_obs2`,
wheel `/home/nltk/azm_wheels_obs2`, site `/home/nltk/obs2_site`) and started
training `general_gold_obs2`. This is **not published**; wait for the final
contract bump before syncing the client, but the expected client changes are:

- `OBS_SIZE`: **8,488 → 8,559** (+71 floats, appended after `deck_stats` so
  all existing group offsets stay unchanged), plus the same 44 selection
  floats. New groups in order:
  - `recent_hands`: 3 × 6 — newest first: `ln(1.score)`, `ln(1.chips)`,
    `ln(1.mult)`, `hand_id + 1` (0 = empty), `feat(ante)`, `feat(round)`;
  - `best_hands`: 3 × 6 — same fields, top-3 run hands by score, descending;
  - `boss_seen`: 1 × 30 — `feat(count)` for each `ALL_BLINDS` kind, column
    = `blind_id` (30 kinds; includes the `bosses_used` counters);
  - `tarot_planet`: 1 × 1 — `center_id(history.last_tarot_planet) + 1`
    (0 when none; this is The Fool's copy target);
  - `capacity`: 1 × 4 — exact owned jokers, exact owned consumables,
    negative jokers, negative consumables (beyond the 20/10 row caps).
- **Stone cards now mask hidden identity** for non-vampired stone cards:
  `f[2]` rank, `f[3]` suit, rank-nominal part of `f[16]`, and the rank
  nominal term in the deck_stats chip sum are zero; `f[25..28]` were already
  zero (`is_suit` returns false for stone). Client HUD already renders stone
  as "Stone"; make the decoder consistent.
- **Important client statefulness:** `recent_hands` and `best_hands` are
  **history not present in the current `.bal` game dump**. The client cannot
  compute them from one settled state; it must either track them from the
  consecutive dumps in the watcher/episode (and/or the mod must add history
  counters) before this model can run in real Balatro. `boss_seen` is in the
  real game state (`bosses_used` dumped? verify mod dump includes it) and
  `last_tarot_planet` is already dumped.
- Policy compatibility: model `obs_extras: true` + `deck_stats: true`;
  new `ObsExtras` MLP is zero-last-layer so v2 checkpoints are bit-identical
  at init (missing keys `dstats.*` / `extras.*`). Old clients must reject
  obs-v2 models via a new `format` (not `barlo-safetensors-v2`, which is the hand
  reorder) and/or raised `min_client_version` once
  published; new clients should support old obs-v1 models as before.
- Do not update the client vendored sim until internal freezes the obs-v2
  commit after training/eval; then port the exact worktree patch, regenerate
  the golden parity fixture, and add tests for the new decoder groups +
  stone masking + rejection of unsupported schemas.
