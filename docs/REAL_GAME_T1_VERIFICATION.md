# Real-game T1 verification and follow-up fixes

_Status as of 2026-12-22._

This note records what we verified after the first Linux/Proton real-game
session, what the remaining issues are, and which fixes belong to
**`barlo-client`** versus **`barlo-internal`** (ML/sim/training).

## What was tested

- Balatro `1.0.1o-FULL` via Steam Proton 11, `barlo-client` at commit
  `3b806b7`, model `barlo-green`.
- Capture: **720 settled dumps**, **282 recommendations** (25.6–42.4 ms each,
  avg 35.4 ms). Covered blind select, hand select, shop, all five pack types
  and The Wheel face-down state.
- ML-side notes and raw trace paths:
  `barlo-internal/docs/real-game-t1-findings.md`
  (trace under `artifacts/tmp/t1-linux-real-game-2026-12-22/` on the laptop).

We verified these six questions against the vendored sim, the observation
builder, the client decoder/engine and the captured trace:

1. Can it skip booster packs?
2. Can it select/order hand cards, play order and tarot/spectral targets
   (e.g. Death)?
3. Can it pick/use/skip the second card in a pick-2-of-5 pack?
4. Does it know what The Fool creates?
5. Does it handle the final bosses (Cerulean Bell, Verdant Leaf, Amber Acorn,
   Crimson Heart)?
6. Does Blueprint + Business Card money copying work?

## Issue list and status

| Item | What is happening | Owner | Status / next step |
|---|---|---|---|
| **`REORDER_JOKERS` over-selection** | **165 of 282 recommendations** were `REORDER_JOKERS` across 75 states. **21/165** were literal no-ops (identity order); **106/165** were in shop, packs or blind select where joker order cannot affect the next action on those boards. The policy treats the free, always-legal reorder action as a safe default. | Client (display/inference) + internal (training eval) | Client (2026-12-22): identity/no-op reorders are never shown — the best non-reorder action is promoted to primary. Meaningful reorders are always returned with the best non-reorder action as `alternate_action` (computed by masking `REORDER_JOKERS` once), so the UI can show both. `PolicyInput.reorder_may_matter` remains exposed for replay/diagnostics. Internal: training/eval experiments continue in `barlo-internal`. |
| **Skip booster packs** | `SKIP_PACK` (id 40) is legal in every pack state and is labelled "Skip pack", but it was **never recommended** in the 282 recs (pack states got `PICK_*`, `SELL_CONS_*` or `REORDER_JOKERS`). | Client UX + internal behaviour check | No sim/obs gap. Client: make “Skip pack” clear and surface remaining picks in pick-2 packs. Internal: offline replay with reorder masked to check whether the policy uses skip. |
| **Card selection / ordering** | Ordered picks work: trace shows targeted `PICK_2 [1,2]` (Magician on two cards), `PICK_1 [1]`, `USE_CONS_0 [5,3]` and ordered plays (`PLAY_TWO_PAIR [7,2,1,4,3]`). For Death, pick 1 = source/copy-from, pick 2 = target (replaced); not exercised in the trace. Hand plays use pick order as scoring order. There is no hand-sort/reorder action. | Client labels + internal tests | Client: label Death picks as source→target (not just "on X Y"). Internal: add sim regression tests for Death order. |
| **Pick-2-of-5 packs (second pick/use/skip)** | Sim supports it: `pack.choices` is in obs (`s[30]`), picking a pack card decrements choices, and `PICK_i` / `SKIP_PACK` stay legal with one choice left. Trace reached `choices 1` after a first Standard pack pick (`seq 138→139`), but the old client showed `REORDER_JOKERS` there, so second pick/skip was never observed live. | Client UX + verification | Client: show “N picks remaining” and keep Skip visible. Internal: no feature gap; retest after reorder filtering. |
| **The Fool target** | `history.last_tarot_planet` is in the game dump and sim, so the sim knows what The Fool creates. It is **not written into the 8,282-float observation** the model reads, and the client HUD does not show it. The model cannot know what Fool will make. | Internal (obs/version) + client HUD hint | Client: show a HUD hint from the dump (`last_tarot_planet`) so the user can see it. Internal: add the feature in a future obs version and retrain; do not change existing model contract here. |
| **Final bosses** | Sim and obs implement all four: Cerulean Bell forces a hand card (`f[30]` + `HCTX_FORCED`); Verdant Leaf debuffs all cards until a joker is sold (`SELL_JOKER_i` triggers disable, obs exposes `blind.disabled` and card debuff); Crimson Heart debuffs one joker per hand (joker `f[6]` is visible); Amber Acorn flips jokers face down and hides their identity (`f[7]`). Caveats: Cerulean Bell labels omit the forced card because sim picks exclude it; Amber Acorn identity is hidden from a stateless policy, so the model cannot remember its own jokers. Trace never reached the final bosses (only early bosses + The Wheel). | Client display + internal eval/feature | Client: include forced cards in Cerulean Bell action labels/order slots. Internal: evaluate final-boss states; Amber Acorn memory is a future model/obs question. Retest live at ante 8. |
| **Blueprint + Business Card** | Sim mechanics are correct: Blueprint copies the joker to its right (Brainstorm copies leftmost); Business Card rolls per scored face card and both trigger independently (two rolls, expected $2 per face card instead of $1). Joker order and ids are in obs. Neither joker appeared in the trace. Money is observable, but training/eval uses `reward_money: false` and prior offer audits showed economy jokers under-bought. | Internal valuation + optional client HUD | No sim bug. Internal: decide whether a money-reward A/B is worth running; record negative unless fresh panels beat v2. Client (optional): show Blueprint/Brainstorm copy target in HUD. |
| **Stone-card hidden identity** | The client renders stone cards only as "Stone", but the 8,282-float observation still encodes the underlying rank/suit for stone cards (`f[2]`, `f[3]`, suit flags, rank-based chips). So the model can see under the stone even though the UI does not. Face-down hand rows/hctx are masked correctly; deck rows use the unseen pool with full features (not bound to a hand slot). | Internal (obs fairness) | Client: no change needed (already hides display). Internal: mask stone identity in a future obs version if we want it hidden; add tests. |

## What is `barlo-client` work

Do these here; they are UI/decoder/inference-wrapper changes and do not need a
new model.

### Already done

- C1: decode `REORDER_JOKERS` picks as joker positions and show the resulting
  full joker order (`1185c2e`, visual slots `5ef1348`).
- C2: show dynamic joker values in the HUD (Popcorn mult, Invisible Joker
  progress, etc.) (`841974c`).
- C3: clean up uninstall residue (`841974c`).
- Render stone cards as only "Stone" (`b808120`).
- Skip literal no-op joker reorders and re-ask for the next-best action once
  (`1ebe754`, `CandleEngine::is_noop_reorder` in
  `crates/barlo-core/src/inference/engine.rs`).
- Auto-advise toggle for new game states (`b2c7a13`).
- Reorder advisor behavior (`0d9cf15`, updated 2026-12-22):
  `PolicyInput.reorder_may_matter` comes from the sim. `CandleEngine::recommend`
  always returns the model's best action; if it is a meaningful
  `REORDER_JOKERS`, it masks `REORDER_JOKERS` once to compute
  `alternate_action` (the best non-reorder action) and returns both. Identity
  (no-op) reorders are never shown: the best non-reorder action is promoted to
  primary. The earlier suppress-when-`reorder_may_matter`-is-false/ping-pong
  behavior was replaced by this dual-recommendation UX.
- Display fixes (`36e2d0e`): Cerulean Bell forced cards included in picks/order/
  highlighting; Death labelled `copy #source → #target`; pack remaining picks
  from `s[30]` + Skip-pack hint; The Fool HUD hint from the raw dump's
  `last_tarot_planet`; Blueprint/Brainstorm copy-target hints.
- T1 fixtures + offline replay (`tests/data/t1/`, `examples/replay_t1.rs`):
  720 dumps replayed with `barlo-green`; raw `REORDER_JOKERS` 284 → 77 identity
  reorders replaced by the best non-reorder action, 207 meaningful reorders
  kept with a non-reorder `alternate_action` (including all 10 pack reorders);
  non-reorder recommendations unchanged (0); errors 0.
- Play tab + advisor UI (2026-12-22, refined 2026-12-23): model dropdown
  top-left, Ask Barlo + Auto switch and ms badge top-right, table-style board
  with jokers/consumables at top and hand at bottom, in-place hand pick halos,
  organized shop layout, compact footer (no planet/hand stats), minimizable
  sidebar keeping the logo. Floating recommendation cards ("Top engine move" /
  "Second engine move") use blue outlines (dark blue for a dual-move reorder,
  red for discard), plain confidence + bar, single-line order rows, and
  refresh icons only after hand/joker order-only changes. Booster/pack labels
  and hand play/discard labels are shortened.

### Offline replay result (client, 2026-12-22)

Command:
`cargo run --release -p barlo-core --example replay_t1 -- <model_dir> <dump_dir>...`

- 720 captured dumps replayed with `barlo-green` (obs v1 / sim `4475dadc…`).
- Raw `REORDER_JOKERS`: 284 (`selecting_hand` 234, `shop` 31, `blind_select` 9,
  packs 10).
- 77 identity/no-op reorders replaced by the best non-reorder action
  (`PLAY_PAIR` 49, `PLAY_TWO_PAIR` 14, `DISCARD` 8, `REROLL` 2,
  `SELECT_BLIND` 2, `END_SHOP` 1, `OPEN_0` 1).
- 207 meaningful reorders kept, each with a non-reorder `alternate_action`
  (`PLAY_PAIR` 102, `DISCARD` 31, `PLAY_TWO_PAIR` 22, `PLAY_FULL_HOUSE` 8,
  `OPEN_0` 8, `SELECT_BLIND` 7, `END_SHOP` 6, `BUY_*` 5, `REROLL` 4,
  `PICK_*` 9, `OPEN_1` 3, `SELL_JOKER_2` 1, `USE_CONS_0` 1).
- Pack reorders: 10 raw → 0 replaced, all 10 shown with non-reorder
  alternatives (picks/opens/use consumable); non-reorder recommendations
  changed: 0; errors: 0.
- Fixtures: `tests/data/t1/` (real captured dumps) + synthetic decoder tests
  for forced cards, Death, stone, face-down and Blueprint/Brainstorm hints.

### Client follow-up items (status 2026-12-22: implemented; real-game rerun pending)

1. **Reorder recommendations (P1) — implemented**
   - `PolicyInput.reorder_may_matter` is exposed from the sim
     (`observe.rs` builds `BalEnv::from_game`; the env has
     `reorder_may_matter()`).
   - `CandleEngine::recommend` returns the model's best action. If it is a
     meaningful `REORDER_JOKERS`, it masks `REORDER_JOKERS` once and returns
     the best non-reorder action as `alternate_action`, so the UI shows both.
   - Identity/no-op reorders are never shown: the best non-reorder action is
     promoted to primary instead.
   - Tests use captured real-game states (2-joker shop, pack states,
     `Duo + Mystic Summit` board where order really matters vs boards where it
     does not).

2. **Display fixes (P1)**
   - **Cerulean Bell:** include forced card(s) in `picked`/`order` label and
     highlighting (`decoder.rs` currently only lists non-forced picks;
     `summary.forced` marks them separately).
   - **Death:** label picks as `copy #source → #target` (pick order is
     source first, target second).
   - **Packs:** decode and display remaining choices from observation scalar
     `s[30]` (e.g. "Pick 1 of 2 left"), and make `SKIP_PACK` clearly visible
     in pack states.
   - **The Fool:** read `last_tarot_planet` from the dump and show what Fool
     will create in the HUD (display-only hint; the model still does not see
     it).
   - Optional: show which joker Blueprint/Brainstorm currently copies.

3. **Verification (P2)**
   - Replay the 720 captured dumps offline with a real model and assert the
     new behavior (no identity reorders; meaningful reorders carry a
     non-reorder alternate; second pick / skip and targeted picks surface;
     non-reorder recommendations unchanged).
   - Add a small T1 regression fixture to `tests/` (synthetic or trimmed dumps
     for pack choices=2, forced card, Death, face-down, stone).
   - Rerun the real-game T1 session with the current client + model and
     capture a fresh trace exercising skip pack, second pick, Death, Fool and
     late bosses.

### Not `barlo-client` work (context only)

- Retraining/config experiments (`reorder_mask`, reward/money experiments),
  simulator/observation changes (The Fool feature, stone-card masking, Amber
  Acorn memory, extra sim tests), model publishing and GPU runs are owned by
  `barlo-internal`.
- Do not edit the vendored `vendor/antezero-sim` behavior for model semantics
  here; keep the vendored patch minimal (`BalEnv::from_game`) and let
  internal drive any obs/sim version that needs a new model. Client-side
  filtering and display labels are enough for the T1 issues.

## What `barlo-internal` is doing (full context, not client work)

See `barlo-internal/docs/real-game-t1-next-steps.md` for details. Summary:

- Offline replay/diagnostics on the captured real-game dumps with the current
  model, including action distribution after reorder filtering.
- A one-variable training A/B with `reorder_mask: true` (keep default only if
  fresh paired 14B/300 fp32 beats/matches `barlo_general_v2`).
- Continue the queued GPU experiments (`general_gold_cardquality` evaluation,
  then `general_gold_combo`, `general_gold_ds`, `general_gold_deckthin`).
- A future obs version for `last_tarot_planet`, stone-card masking and
  Amber Acorn evaluation, plus sim regression tests for the six verified
  capabilities.
- Optional money-valuation experiment for Business Card/Blueprint only if
  diagnostics show it matters.
