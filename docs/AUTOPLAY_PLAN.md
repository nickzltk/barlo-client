# Barlo plays: autoplay analysis and implementation plan

_Status: M0–M5 implemented in code with unit/Lua/fake-protocol tests (2026-12-23); follow-up fixes for blind-select prep, immediate mod acks, state-signature matching, Play-mode recommendation preview, adjustable auto delay, move history, versioned mod install, developer trace logging, model-neutral labels, Endless Mode/new-run control screens, Auto interruption handling and AI-supported run protection are included (mod 0.4.1, client 1.3.0). Real-game end-to-end verification (M6) still pending._

This document examines what is required to let the Barlo desktop client execute
the model's recommended move in the running Balatro game ("Barlo plays"),
including manual one-move-per-click and Auto-play, plus the joker-reorder loop
protection requested for both advisor and autoplay modes.

The short verdict: **technically feasible**, and the upstream AnteZero mod
already contains a proven action-injection mechanism we can adapt. It is,
however, a deliberate expansion of the current product/security model: today
the companion mod is read-only and `PLAN.md` lists executing actions as a v1
non-goal. This plan keeps the change opt-in, bounded, versioned and fail-closed.

---

## 1. Current state (what exists today)

### 1.1 Client (`barlo-client`)

- `crates/barlo-core/src/game/watcher.rs`: polls `barlo_state.json` from the
  Balatro save directory, parses wrapper `{seq, ts, profile, game_version, state}`,
  builds `PolicyInput` via the vendored sim (`observation_from_dump`), hashes
  it, and sends `WatchEvent::New` to `src-tauri/src/lib.rs`.
- `crates/barlo-core/src/inference/engine.rs`:
  - `CandleEngine::recommend(input, ...) -> Recommendation`.
  - `Recommendation` has `action_index`, `action: FriendlyAction`, `confidence`,
    `value`, `state: StateSummary`, `inference_ms`, and `alternate_action`
    (best non-reorder action when primary is a meaningful `REORDER_JOKERS`).
  - Identity/no-op reorders are replaced by the best non-reorder action.
- `FriendlyAction` (`crates/barlo-core/src/inference/decoder.rs`) contains:
  - `action` (e.g. `PLAY_TWO_PAIR`, `DISCARD`, `USE_CONS_0`, `BUY_1`,
    `REORDER_JOKERS`), `picks` (raw model picks, non-forced, hand or joker
    positions), `picked` (display labels, includes forced cards), `pick_area`
    (`hand`, `jokers`, `none`), `order: Vec<OrderSlot>` (`from` 1-based
    position + label; full target order for jokers, ordered picks incl. forced
    cards for hand actions).
- `src-tauri/src/lib.rs`:
  - Background watcher stores `Latest {seq, ts, input, summary, stale,
    fingerprint, decision_fingerprint}`.
  - `ask_barlo` command loads/validates the selected model, runs
    `engine.recommend`, returns `AskResponse {ok, recommendation, error...}`.
  - Frontend polls `get_state` every 500 ms; `ui/app.js` handles manual Ask,
    Auto-advise, display, reorder memory for seen joker orders, and round-eval
    prompts.
- `mod/barlo-client/` (version `0.1.1`):
  - `main.lua`: per-frame `update(dt)`, reads `barlo_config.json`, waits for
    `B.quiet >= 3` (`quiet_now()`), and at decision states writes the atomic
    state snapshot (`barlo_state.lock` -> `barlo_state.json`) every 2 s as a
    heartbeat.
  - `src/state.lua`: ports the AnteZero/harness state dump. Decision states:
    `SELECTING_HAND`, `BLIND_SELECT`, `SHOP`, `ROUND_EVAL`, and pack states.
  - `B.stable_state()`, `B.quiet_now()`, `B.is_settled()` already encode the
    settle condition (no blocking events in `G.E_MANAGER.queues.base`, no
    controller locks, stable state, `STOP_USE == 0`, not paused/menu).
  - **No action execution code at all.** The mod never calls `G.FUNCS.*`.
- `ui/app.js` topbar currently has: model picker, Ask Barlo button, ms badge,
  Auto switch. Ask mode is advisor-only.

### 1.2 Upstream AnteZero reference (available in sibling repo, MIT)

`barlo/.third_party/antezero/mod/src/` already implements the hard part for
automation:

- `act.lua`: action preparation/execution against `G.FUNCS.*` with harness
  timing protocol:
  - highlight cards -> settle -> press button -> settle
  - actions: `select_blind`, `skip_blind`, `reroll_boss`, `play`, `discard`,
    `use` (consumable + hand targets), `sell_joker`, `sell_consumable`, `buy`,
    `buy_and_use`, `redeem`, `open`, `reroll`, `end_shop`, `cash_out`, `pick`,
    `skip_pack`, `move_joker`, `move_hand`, `sort_hand`.
  - uses `G.FUNCS.play_cards_from_highlighted()`,
    `discard_cards_from_highlighted()`, `use_card`, `sell_card`,
    `buy_from_shop`, `reroll_shop`, `toggle_shop`, `cash_out`, `skip_booster`,
    `select_blind`, `skip_blind`, `reroll_boss`.
  - validates phase/index/forced-card inclusion before touching the game.
- `core.lua`: `rebase()`, `stable_state()`, `quiet_now()`, `when_settled()`,
  save guards, `unlock_all`, SMODS compatibility shims.
- `server.lua` / `endpoints.lua`: JSON-RPC over localhost HTTP using LuaSocket
  (`az_act`, `az_state`, `az_legal`, etc.); also bot protections in `bot.lua`.
- `bridge/src/antezero_bridge/actions.py`: maps the sim action vocabulary to
  1-based harness Lua actions; documents exact action semantics.
- `sim/oracle/lua/harness.lua`: reference timing/action protocol.
- Simulator behavior to match (`vendor/antezero-sim/src/balatro/bal_env.rs`):
  - `hs_order_play`: reorders selected hand cards into pick order before
    playing; pick order is scoring order.
  - `apply_death_reorder`: handles Death source -> target ordering.
  - `reorder_jokers`: moves picked jokers to the front in pick order.
  - `show_forced_cards`: forced cards (Cerulean Bell) are always part of the
    selection; picks exclude them by design.
- **Important**: upstream's developer-bot extras are not appropriate for the
  user-facing client: `unlock_all`, save guards, SMODS compatibility shims,
  `az_inject`, arbitrary `az_eval`, and the "run doesn't count" profile
  protection. We should port only action execution + settle detection, keeping
  normal game/save behavior.

### 1.3 Existing safety/design constraints

From `PLAN.md` §7 and the current mod/README:

- v1 is advisor-only; executing actions is a non-goal for v1.0.
- Companion mod is read-only and only writes state files in the save dir.
- Model compatibility protocol must remain fail-closed; never guess/truncate
  observations/actions.
- User wants an opt-in switch between **Ask Barlo** and **Barlo plays**; Auto
  switch controls whether play mode runs automatically or one move per press.

---

## 2. What "Barlo plays" must do

### 2.1 Modes and interaction

Define two orthogonal controls:

| Control | Values | Behaviour |
|---|---|---|
| Mode | **Ask Barlo** (default) / **Barlo plays** | Ask = current advisor only. Plays = button executes one recommended move (manual), or Auto executes automatically. |
| Auto switch | off / on | In Ask mode: auto-advise on new state (current behaviour). In Barlo plays mode: automatically execute the next move whenever the game settles at a new decision point. |

- In **Ask Barlo** mode the primary button stays "Ask Barlo" (gray while Auto
  on) and never touches the game.
- In **Barlo plays** mode:
  - Manual (Auto off): button becomes **Play move** (or **Barlo plays**);
    pressing it once computes/reuses the recommendation and executes exactly
    one move, then waits for the game to settle. One press = one move.
  - Auto (Auto on): after each settled decision state the client plans and
    executes one move automatically, then waits for the next settled state.
    A stop/turn-off control must always be reachable.
- Round-eval (cash-out): model is not trained on it; in Play mode the
  deterministic move is `CASH_OUT` ("Cash out" button / automatic in Auto),
  then wait for shop. Ask mode keeps the existing "press Cash Out in Balatro"
  message.
- Win/game over/paused/menu/stale: do not act; show clear status and stop
  automatic execution when appropriate.
- Default mode on launch: **Ask Barlo**, Auto off or remembered? Recommend:
  mode resets to Ask on app launch (safety); Auto may remember previous choice
  but only takes effect after user selects Barlo plays.

### 2.2 Action plan representation

Autoplay needs a machine-readable action plan, not display labels. Add a
canonical `PlayAction` (Rust) / `ExecutorAction` (serialized to mod), derived
from `Recommendation` or `AlternateAction`:

```rust
enum PlayAction {
    SelectBlind,
    SkipBlind,
    RerollBoss,
    Play { cards: Vec<u16> },       // 1-based hand positions, ordered scoring order (incl. forced)
    Discard { cards: Vec<u16> },
    UseConsumable { index: u16, cards: Vec<u16> }, // 1-based consumable + hand targets
    SellJoker { index: u16 },
    SellConsumable { index: u16 },
    BuyShopCard { index: u16 },
    BuyAndUse { index: u16, cards: Vec<u16> },
    RedeemVoucher { index: u16 },
    OpenBooster { index: u16 },
    RerollShop,
    EndShop,
    CashOut,
    PickPack { index: u16, cards: Vec<u16> },
    SkipPack,
    ReorderJokers { target: Vec<u16> }, // full desired joker order (or picks)
    // internal helpers (not model actions): MoveHand, MoveJoker if needed
}
```

Each command sent to the mod must include:

- `id` (monotonic client id), `ts`, protocol version.
- `action` (above, validated against current state).
- Expected state identity: `seq`, raw `fingerprint`, decision fingerprint,
  phase, and maybe `jokers_order`/`hand_order` where relevant.
- Optional timeout/action note.

Client-side validation before sending (fail closed):

- recommendation belongs to the current raw state fingerprint/decision key;
- action index maps to known action schema and is legal in current mask;
- `FriendlyAction.picks`/`order` indices are in bounds and match
  `pick_area`; forced cards are handled exactly as decoder/sim defines;
- area indices for shop/pack/consumables/jokers are in bounds;
- reorder target differs from current order and is not a seen/forbidden order;
- no other action in flight; game is settled/ready/not stale.

---

## 3. Action mapping: model action -> mod operation

A model has 152 action IDs (153 from action schema v2); the mod needs the subset that can be executed.
Mapping table (mod indices are **1-based** positions in the current game area):

| Model action(s) | Mod action | Payload / notes |
|---|---|---|
| `SELECT_BLIND` | `select_blind` | Current `G.GAME.blind_on_deck`; use `G.FUNCS.select_blind` with blind key/UIBox. |
| `SKIP_BLIND` | `skip_blind` | Small/Big only; `G.FUNCS.skip_blind`. |
| `REROLL_BOSS` | `reroll_boss` | Only if legal (Director's Cut/Retcon); `G.FUNCS.reroll_boss`. |
| `PLAY`, `PLAY_*` | `play` | `cards`: ordered 1-based hand positions, forced cards included. Need hand-order semantics (see §4.2). |
| `DISCARD` | `discard` | `cards`: 1-based hand positions incl. forced cards. |
| `USE_CONS_i` | `use` | `index = i + 1`; `cards` = ordered hand targets if any (Death source→target, Hanged Man, Magician, etc.). |
| `SELL_JOKER_i` | `sell_joker` | `index = i + 1`. |
| `SELL_CONS_i` | `sell_consumable` | `index = i + 1`. |
| `BUY_i` | `buy` | `index = i + 1`; `G.FUNCS.buy_from_shop`. |
| `BUY_USE_i` | `buy_and_use` | `index = i + 1`; optional ordered hand `cards`; highlight first. |
| `REDEEM_i` | `redeem` | `index = i + 1`; `G.FUNCS.use_card` on voucher. |
| `OPEN_i` | `open` | `index = i + 1`; `G.FUNCS.use_card` on booster. |
| `REROLL` | `reroll` | `G.FUNCS.reroll_shop`. |
| `END_SHOP` | `end_shop` | `G.FUNCS.toggle_shop` ("Next Round"). |
| `CASH_OUT` | `cash_out` | `G.FUNCS.cash_out({config={}})` at `ROUND_EVAL`. |
| `PICK_i` | `pick` | `index = i + 1`; optional ordered hand targets; `G.FUNCS.use_card` on pack card. |
| `SKIP_PACK` | `skip_pack` | `G.FUNCS.skip_booster`. |
| `REORDER_JOKERS` | `reorder_jokers` (or `move_joker` sequence) | Model picks jokers to move to front in pick order; `FriendlyAction.order` gives full desired order. Port sim `reorder_jokers` logic; if order already satisfied treat as no-op/satisfied. |
| `REORDER_HAND` (action schema v2) | `reorder_hand` | `cards`: 1-based hand positions moved to the front of the hand in this order; nothing is selected. Mod 0.4.1. |
| `JOKER_RIGHT/FRONT/BACK_i` | — | Never legal in sim mask; reject. |

`action_names()` and `validate_action_schema()` remain the source of truth. Do
not add a fallback mapping for unknown action names/indices.

---

## 4. Required changes by component

### 4.1 Companion mod: write-side action channel

Add a new mod capability, version `0.2.0` (or `1.0.0` for the action protocol),
while keeping the mod read-only when no autoplay command is pending.

#### 4.1.1 Transport: file-based command channel (recommended)

Why file-based:

- Existing mod already reads/writes save-directory files via
  `love.filesystem`; no LuaSocket dependency/ports/firewall concerns across
  Windows/Linux-Proton/macOS.
- Matches current watcher/config pattern; easy to test in Rust and Lua mocks.
- Avoids exposing an HTTP endpoint in the game process.

Files in Balatro save directory:

- `barlo_config.json` (existing): add `allow_actions` (boolean, default false).
  Client sets true only while **Barlo plays** is active; false when returning to
  Ask mode, stopping, or on app exit/crash cleanup.
- `barlo_cmd.json`: client writes atomically (`barlo_cmd.tmp` -> rename) with
  `{protocol: 1, id, ts, action, expected: {seq, fingerprint, phase}}`.
- `barlo_cmd_ack.json`: mod writes atomically after validation/execution:
  `{protocol: 1, id, ok, error?, ts, settled, state_ts?, state_seq?}`.
- Mod deletes or marks command handled after ack; client deletes command/ack
  after reading; command expiry (`now - ts > 3000 ms` -> reject) prevents
  stale actions after crash/restart. Mod ignores duplicate IDs.
- On startup/client launch, client removes leftover `barlo_cmd.json` and
  `barlo_cmd_ack.json`; uninstall removes them too.
- Optionally write `barlo_mod_info.json` or add capability fields to the state
  wrapper (`mod_version`, `action_protocol`, `can_act`) for capability
  handshake; simplest is adding optional fields to the wrapper or a separate
  info file. Client must disable Barlo plays with "update/reinstall companion
  mod" if missing/unsupported.

#### 4.1.2 Mod executor modules

Add e.g. `mod/barlo-client/src/act.lua` (port/adapt upstream `act.lua`, MIT
notice retained) and protocol handling in `main.lua`:

- Non-blocking per-frame state machine in `update(dt)`:
  1. If `allow_actions` false: never read/execute commands (still state dump).
  2. Read fresh `barlo_cmd.json`; validate protocol/expiry/duplicate ID and
     `allow_actions`; validate current game state matches expected fingerprint
     (if supplied), phase and action preconditions; ack error if invalid.
  3. Prepare action:
     - validate indices/area bounds;
     - include forced cards and validate `acts_on_cards` requirements;
     - for ordered hand actions, perform required `move_hand` adjustments;
     - highlight hand cards in the exact desired order (preserve order; verify
       against `G.hand.highlighted` semantics for play vs consumables/Death);
     - wait until settled (`B.quiet_now`/quiet frames) before pressing.
  4. Execute via `G.FUNCS.*` (same entry points as upstream `act.lua`):
     - `select_blind`, `skip_blind`, `reroll_boss`
     - `play_cards_from_highlighted`, `discard_cards_from_highlighted`
     - `use_card` for consumables/vouchers/boosters/pack cards
     - `sell_card`, `buy_from_shop`, `reroll_shop`, `toggle_shop`
     - `cash_out`, `skip_booster`
     - `move_joker`/`move_hand` direct table move + `set_ranks()` (or
       equivalent game API) for reorder/ordered play.
  5. Wait for settled state (timeout, e.g. 10–20 s; clear error/ack if not
     settled); write ack; force a fresh state dump immediately (increment seq)
     so client sees the post-action state without waiting for the 2 s
     heartbeat.
- Do **not** port from upstream dev tools:
  - `unlock_all`, save guard/profile protection, `smods_compat` shims,
    `az_inject`, `az_eval`, arbitrary Lua, HTTP server/ports, bot HUD.
  - Avoid `rebase()` by default (it mutates `G.TIMERS.TOTAL` and pending
    timer events; only needed for sim/oracle parity). Use conservative
    settle-before-highlight / highlight / settle / press / settle. If real-game
    testing shows a need for a timing normalization, gate it behind a tested
    flag.
- Keep all hooks `pcall`-wrapped; errors logged once and returned in ack;
  never crash the game; never touch files outside save dir.
- Forced cards: forced selections (Cerulean Bell) are automatically highlighted
  by the game; the executor must ensure every action targeting hand cards
  includes all forced cards in the highlight list (as upstream `act_prepare`
  checks).
- `ROUND_EVAL`: mod already dumps it since 0.1.1; executor supports `cash_out`.
- Packs: preserve `pack_choices` and `SKIP_PACK`; `pick` with hand targets
  highlights targets first; skip/close when pack ends; multiple picks in one
  pack produce successive decision states.

#### 4.1.3 Ordered play, Death, and joker reorder semantics

This is the highest-risk correctness area; the executor must match the
simulator's ordering rules:

- **Hand play scoring order**: the simulator's `hs_order_play` moves selected
  hand cards so their hand order equals the model's pick order, then plays
  them. The real game scores in hand order, so the mod executor must port that
  hand reordering before highlighting/playing (do not assume highlight order
  alone sets scoring order). For `DISCARD`, card order is not meaningful for
  scoring but must include forced cards.
- **Death**: pick order is `source` first, `target` second (source copied onto
  target). Port `apply_death_reorder`/equivalent so real-game target ordering
  matches sim; test both source-left-of-target and source-right-of-target.
- **Hanged Man / multi-target tarots**: preserve ordered target list; verify
  against sim `highlight_order` semantics (which cards are removed/order).
- **Forced cards**: include forced cards in selection and order; ensure
  highlight/play/discard does not leave out held cards.
- **Joker reorder**: model's `REORDER_JOKERS` picks are joker positions moved
  to the front in pick order; full resulting order is in `action.order`.
  Port sim `reorder_jokers` sequence (or send an explicit target permutation
  to mod); validate resulting joker order and never reorder if already target.
  Joker moves are direct game state moves, not a `G.FUNCS` action; after
  moving, force a state dump and wait settled.

### 4.2 Client core: action planner and validator

New module e.g. `crates/barlo-core/src/autoplay.rs` (or
`game/actions.rs`):

- `PlayAction` enum and serialization matching mod protocol.
- `Recommendation::to_play_action(&StateSummary, &PolicyInput)`:
  - maps action name/index to `PlayAction`;
  - extracts 0-based trailing indices -> 1-based mod indices;
  - builds ordered hand card list from `FriendlyAction.order` (includes forced
    cards first in decoder order) or from `picks` + `state.forced`;
  - for `REORDER_JOKERS` uses full `order` target (or picks-to-front
    calculation);
  - rejects unknown/malformed action names, out-of-bounds indices, missing
    required picks, non-hand actions with picks, etc.
- Validate against `PolicyInput`:
  - `input.mask[action_index] == 1`;
  - action index/name agreement; picks/order eligibility consistent with
    `input.specs` / `hctx` where applicable;
  - expected raw fingerprint/seq recorded with plan.
- `AlternateAction` already carries `action_index` + `FriendlyAction`; make
  `to_play_action` work for either primary or alternate.
- **Reorder loop memory** (move/duplicate from current JS or own in backend):
  - Context key per shop or blind, e.g. `shop:{ante}:{round}` /
    `blind:{ante}:{round}`; reset when context changes.
  - Track every observed current joker order in the context (label/identity
    sequence) and recommended target orders when shown/executed.
  - If recommendation is `REORDER_JOKERS` and target equals current order
    (satisfied) or was already seen in this context: do not execute reorder;
    use `alternate_action` (best non-reorder) if available, otherwise
    recompute with `REORDER_JOKERS` masked / stop with clear status.
  - If target is unseen: allow reorder; after execution add target to seen,
    wait for state refresh, then re-infer (the next model decision may be a
    non-reorder move; this avoids assuming alternate is still optimal after
    order changes).
  - Also enforce a hard cap on consecutive reorder-only actions (e.g. 2) as a
    backstop and log.

### 4.3 Client backend: autoplay controller

Add to `src-tauri/src/lib.rs` (or a new module) an authoritative autoplay
controller:

- State:
  ```rust
  enum PlayMode { Ask, Play }
  struct AutoplayState {
      mode: PlayMode,
      auto: bool,
      status: Idle | Thinking | WaitingForAction | WaitingForState | Paused | Stopped(reason),
      in_flight: Option<ActionId>,
      last_action: Option<...>,
      action_count: u64,
      joker_seen: HashMap<Context, HashSet<OrderKey>>,
  }
  ```
- Reuse `Latest`/watcher state and cached `CandleEngine`. Refactor `ask_barlo`
  recommendation computation into a shared helper so UI Ask and autoplay use
  the same validation/cache path.
- Manual `play_move` command:
  - Requires mode Play, fresh ready non-stale state, no in-flight action.
  - If no recommendation for current state, run inference; otherwise use
    current recommendation.
  - If round_eval: create `CashOut` action directly (no inference).
  - Apply reorder/satisfied/seen logic; validate `PlayAction`; write command
    to mod; transition `WaitingForAction`; disable button while in flight.
  - One press = one action; after post-state arrives, stop and wait for next
    press.
- Auto loop:
  - When mode Play && auto && not in flight && fresh ready state changed:
    run one planning/execution cycle; repeat when next settled state arrives.
  - Trigger from watcher `WatchEvent::New` / state updates (or a short timer
    tick), not from the frontend poll.
  - Stop/pause on: stale/error state, game paused/menu/overlay, game over/win,
    action rejected/timeout, missing mod capability, model load/inference
    error, user turns off Play/Auto or presses Stop, max consecutive reorders,
    repeated no-progress state loop (same fingerprint/action after action),
    and when game leaves decision states (e.g. animations in progress).
  - Emit Tauri events (`autoplay-status`, recommendation/action updates) so UI
    can show status without polling inference.
- Mod command handling:
  - Write `barlo_cmd.json` atomically with expected seq/fingerprint/phase and
    action.
  - Poll/read `barlo_cmd_ack.json` (or get ack via state update) with timeout
    (e.g. 5 s ack, 20 s settle).
  - On ack error: log, show error, stop auto, clear in-flight; do not retry
    automatically until state changes or user acts.
  - On success: wait for new state dump from watcher (mod forces dump after
    action). Use raw fingerprint/seq/phase/postcondition to confirm progress;
    for reorder-only actions raw joker order change is expected even though
    decision fingerprint is unchanged.
  - Clear command files; increment action counter.
- Settings/persistence: mode not persisted (default Ask each launch) or
  explicitly confirmed opt-in; Auto maybe persisted separately. Update
  `barlo_config.json` `allow_actions` only when Play mode active; ensure false
  on Ask/exit. Client startup cleans stale cmd/ack files and ensures config
  `allow_actions=false`.
- Logging: log each action (`id`, state fingerprint, action, mod ack, latency,
  result); add action history/status to UI and Settings logs. No arbitrary
  code/eval endpoint.

### 4.4 UI changes

- Topbar:
  - Keep model picker left.
  - Add mode control: segmented toggle/switch **Ask Barlo** vs **Barlo plays**
    (thematic, clear active state, default Ask).
  - Right side: primary button changes based on mode:
    - Ask: `Ask Barlo` (gray/disabled? existing behavior when Auto on; still
      clickable manual refresh; current behavior).
    - Play: `Play move` (manual) / `Stop` when auto is running or action in
      flight? Better: button becomes `Stop` during auto; or separate stop
      control in status strip. Keep `Play move` disabled while busy; show
      `Stop` button while auto active.
  - Auto switch: existing switch; tooltip changes by mode ("Auto-advise" in
    Ask, "Auto-play moves" in Play).
  - ms badge remains from recommendation.
- Play area status:
  - When Play mode active, show a compact status strip/banner:
    `Barlo plays: waiting for game / thinking / playing <action> / waiting for
    game to settle / stopped: <reason>` with Stop button and maybe last action.
  - Round-eval: button label `Cash out` (manual) or automatic in Auto; Ask
    mode keeps current message.
  - Reorder suppressed/loop: show alternate as top engine move and maybe tiny
    note "Reorder skipped (already tried that order)" in status/log, not
    blocking layout.
  - Errors from mod/protocol shown as banner/toast; suggest reinstall/update
    companion mod if capability missing.
- Setup/Models:
  - Mod health shows capability/action protocol/version; Setup gets clear
    "Barlo plays" opt-in explanation and warning that it will click/play in
    Balatro; reinstall prompt when mod < required version.
  - Update onboarding/security copy; maybe a "how to stop" note (toggle mode
    or turn off Auto).
- Frontend must not duplicate action execution logic; backend controller is
  authoritative; frontend just sends commands and renders status/recommendation
  events. Keep existing UI display/reorder memory consistent with backend
  (or move memory to backend and expose status).

---

## 5. Security, safety, and product policy updates

Required before shipping any autoplay build:

1. **Update docs/contracts**: `PLAN.md` §7 items 5/7, README ("read-only"
   claim), `mod/barlo-client/mod.json` description, `docs/CLEAN_INSTALL_CHECKLIST`
   and `docs/REAL_GAME_TEST_CHECKLIST`; add autoplay tests/checklist items.
2. **Opt-in and explicit**: default Ask mode; enabling Barlo plays shows a
   clear explanation that the companion mod will call game actions; Auto is a
   second explicit switch. Never auto-enable Play mode on upgrade.
3. **Least privilege**: mod action whitelist only; no arbitrary Lua, no
   injection, no `unlock_all`, no profile/save rewriting, no network, no
   reading/writing outside save dir + its own mod files. All hooks pcall
   protected. Validate every command's freshness, ID, expected state, phase,
   indices, forced cards, and legal mask/selection before touching the game.
4. **Normal game saves**: decide policy explicitly. Recommended: actions are
   ordinary player actions and normal Balatro saving/profile behavior remains
   (no `save_guard`/protected run), because user is playing their own run.
   Document that autoplay may affect achievements/stats; optionally later add
   a sandbox/no-save mode, but not in first iteration. Do not copy AnteZero
   bot's `protect()`/profile restore logic by default.
5. **Stop/fail closed**: one in-flight command; command expiry; mod only acts
   when `allow_actions` true and game settled; no action when paused/menu/
   stale/error; stop auto on rejection/timeout/loop; clear user-visible
   status; action log for audit.
6. **Version/capability gating**: new mod version + action protocol version;
   client refuses to send actions if mod lacks capability or hash/health is
   mismatched; old client with new mod remains advisor-only (mod ignores
   commands unless allow_actions/valid protocol; old client never writes
   commands). Update mod install/uninstall cleanup for command/ack files and
   bump mod hash/version.
7. **Sim/action contract**: model/action schema v1 unchanged; executor must
   use exact action indices/names and ordered picks; no reinterpretation of
   unknown action names. Any change to action legality/order semantics remains
   a cross-repo contract change.

---

## 6. Testing and verification plan

### 6.1 Rust unit tests (`barlo-core` / `barlo-client`)

- `PlayAction` conversion for every action name in `action_names()`:
  - all action names: executable actions map correctly; non-executable/never
    legal actions reject cleanly;
  - trailing indices 0-based -> 1-based; bounds checks;
  - hand actions: picks + forced cards order; `order` present/absent;
  - `USE_CONS_` targets (Death source→target, Hanged Man, single target,
    targetless);
  - `BUY_USE_`/`PICK_` with and without hand targets;
  - `REORDER_JOKERS` target order conversion, identity/seen suppression;
  - `CASH_OUT` round_eval deterministic path.
- Validation tests: wrong phase, mask bit 0, stale fingerprint, out-of-bounds
  index, unknown action, missing mod capability, malformed ack.
- Reorder loop tests: per-context seen orders; satisfied target; unseen target
  allowed; seen target falls back to alternate; no alternate fails safe;
  context reset across shop/blind; cap on consecutive reorders.
- Autoplay state machine tests with a fake file/mod channel (temp dirs):
  - manual Play mode one command per press; disabled while in flight;
  - Auto loop executes once per new state and stops on win/game over/pause/
    stale/error/rejection;
  - round_eval sends cash_out without inference;
  - reorder action waits for post-state then re-infers;
  - file protocol atomic write/read, duplicate/expired command rejection,
    cleanup on startup/uninstall.
- Frontend smoke tests (node VM): mode switch, button labels, status, round
  eval behavior, no changes to Ask mode.

### 6.2 Mod/Lua tests

- Existing `crates/barlo-core/tests/lua_mod.rs` syntax/smoke plus new pure-Lua
  mock tests for protocol parsing/validation/expiry/duplicate ID, action
  whitelist, phase/index/forced validation, highlight order, move_joker/
  move_hand helpers.
- Real-game integration (Linux/Proton first, then Windows/macOS checklist):
  scripted short autoplay sessions covering:
  - blind select/skip, hand play (ordered scoring-sensitive hand), discard;
  - shop buy, buy & use (targeted tarot), reroll, voucher, open pack, end shop;
  - all pack types including pick-2 packs, pick with targets, skip pack;
  - cash-out/round_eval -> shop transition;
  - Death source→target both orientations; Cerulean Bell forced cards;
  - joker reorder: target order matches, loop suppression, alternate
    execution;
  - pause/menu/overlay during Auto; stale/missing game state; game over/win;
  - stop button/mode switch while action in flight; app crash/restart command
    cleanup;
  - verify normal saves/profile not corrupted; verify mod still read-only when
    Play mode off.
- Regression: replay T1 captured dumps through planner (no mod) and assert
  planned action payloads; compare real-game state transitions to simulator
  where feasible (AnteZero oracle harness can validate action execution/timing
  as a reference, but do not ship dev-tool extras).

---

## 7. Implementation milestones

Each milestone should be independently testable and committed/pushed; stop
and verify before moving to the next.

### M0 — Decisions and guardrails
- Confirm product decision: opt-in experimental feature, default Ask, normal
  saves; update `PLAN.md`/security docs with "future apply/auto-play" rules.
- Decide protocol (file channel), version/capability fields, action payload
  schema; freeze `PlayAction` JSON schema.
- Acceptance: docs/spec reviewed; no behavior change yet.

### M1 — Mod protocol + capability handshake (no actions yet)
- Add mod version/capability info; read `allow_actions` and command file;
  validate/ignore commands safely; ack/reject; startup/cleanup; uninstall
  cleanup; update `MOD_VERSION`/manifest/tests.
- Client reads capability and exposes `can_act` in dashboard/health.
- Acceptance: tests prove old mod/no capability disables Play; malformed/
  expired/duplicate commands are rejected; mod remains read-only when off.

### M2 — Mod action executor
- Port/adapt upstream `act.lua` subset; non-blocking prepare/highlight/press/
  settle state machine; ordered hand play/Death/forced handling; joker
  reorder/move helpers; shop/pack/round_eval actions; force state dump after
  action; ack/error/timeouts.
- Pure Lua mock tests + initial real-game smoke on Linux/Proton.
- Acceptance: each action class executes correctly in a controlled real game;
  no crashes, no unexpected save mutations; forced/Death/order tests pass.

### M3 — Rust action planner + validation + reorder memory
- `PlayAction` conversion/validation from `Recommendation`/`AlternateAction`;
  reorder loop memory/context; unit tests across all action names and T1
  fixtures.
- Acceptance: all conversion/validation/loop tests pass; invalid/stale actions
  fail closed before touching mod.

### M4 — Backend autoplay controller
- `ask_barlo` refactor/shared recommendation; `PlayMode`/`Auto` state machine;
  manual `play_move`; Auto loop; command/ack polling; post-state confirmation;
  round_eval cash_out; stop/error/pause/stale handling; Tauri events/commands;
  logs.
- Fake-channel tests for full state machine.
- Acceptance: manual one-move-per-press and Auto execute exactly one action per
  settled state; all stop conditions tested; no duplicate/stale actions.

### M5 — UI
- Mode switch Ask Barlo / Barlo plays; button labels; Auto tooltips; status
  strip/stop; round_eval play label; capability/reinstall banners; opt-in
  warning/security copy; update logs.
- Frontend smoke tests + manual UX check.
- Acceptance: clear, safe UI; Ask mode unchanged; Play mode requires explicit
  selection; Stop always reachable.

### M6 — End-to-end verification + release hygiene
- Real-game checklist runs (Linux/Proton first; Windows/macOS later) covering
  all phases and failure modes; add regression fixtures/logs; update docs,
  mod version/hash, uninstall cleanup, CI tests; decide whether feature is
  experimental/beta and whether it ships in v1.0 or later.
- Acceptance: full checklist green; no regressions in advisor mode/model
  compatibility; security docs accurate.

---

## 8. Key risks and open questions

1. **Real-game action ordering**: hand scoring order, Death source/target,
   Hanged Man highlight order, forced cards and joker reordering are the
   highest correctness risk. Port exact sim semantics and test on real game
   before trusting autoplay.
2. **Timing/settle differences**: `act.lua` timing protocol includes
   `rebase()` and waits for animations/events. Decide whether rebase is needed
   for non-parity play (recommended: avoid mutating timers; use settle state
   machine; add parity-only flag if needed).
3. **Shop/pack target actions**: `buy_and_use`, `pick` with targets, and
   multi-choice packs must be tested in real UI states; pack-from-tag edge
   cases (e.g. skip tag opens pack) need explicit phase handling.
4. **Save/profile policy**: decide whether autoplay runs count normally
   (recommended yes) and document; do not copy AnteZero dev bot's protected-run
   save manipulation unless explicitly chosen later.
5. **Mod distribution**: new mod version changes bundled hash; existing users
   must reinstall from Setup. Need health check/capability banner and clear
   upgrade path; ensure uninstall cleans new command/ack files.
6. **Reorder loop UX**: whether manual Play mode pressing once on a reorder
   executes only reorder (then requires second press) or chains reorder +
   alternate. Recommended: one press = one model action (reorder), then next
   decision; if reorder target already seen, execute alternate directly. Auto
   continues automatically after reorder.
7. **Model/cash-out**: round_eval is not in training; executor uses
   deterministic `CASH_OUT`; Ask mode keeps prompt. Do not call model there.
8. **Feature scope/release**: `PLAN.md` v1 non-goal says no action execution.
   This should be an explicit post-v1 / experimental opt-in feature with
   updated docs/security review, not silently enabled in a v1.0 build.

---

## 9. File-by-file touch list (expected)

- `mod/barlo-client/src/state.lua` — already dumps round_eval; add capability/
  version helpers if needed.
- `mod/barlo-client/src/act.lua` (new) — action executor/validation/ordered
  highlights/move helpers.
- `mod/barlo-client/src/protocol.lua` (new, optional) — command parsing/ack/
  expiry/validation.
- `mod/barlo-client/main.lua` — non-blocking action state machine, config
  `allow_actions`, command/ack file handling, force state write after action.
- `mod/barlo-client/src/config.lua` — `allow_actions = false` default.
- `mod/barlo-client/mod.json`, `lovely.toml` — version bump/description.
- `crates/barlo-core/src/autoplay.rs` (new) — `PlayAction`, conversion,
  validation, reorder memory, tests.
- `crates/barlo-core/src/game/install.rs` — `MOD_FILES` add act/protocol,
  `MOD_VERSION`, config writer `allow_actions`, uninstall cleanup for cmd/ack.
- `crates/barlo-core/src/game/watcher.rs` / state envelope — optional
  capability/mod info fields if not separate file.
- `src-tauri/src/lib.rs` — autoplay controller/state machine, commands/events,
  shared recommendation helper, mod command/ack I/O, logs.
- `ui/app.js`, `ui/styles.css` — mode switch, Play move/Stop, status strip,
  round_eval Play button, capability/opt-in messaging, Auto tooltips.
- `docs/PROGRESS.md`, `PLAN.md`, `README.md`, test checklists — security/scope/
  capability documentation.
- `crates/barlo-core/tests/*`, `src-tauri` tests, Lua smoke tests — coverage.

---

## 10. Recommended first slice

If implementing incrementally, start with **M1 + M3** (protocol/capability +
Rust action planner/validation/reorder memory) before any action execution.
They are low-risk, testable without Balatro, and produce the exact action
payloads the mod will eventually consume. Then implement **M2** executor on a
real Linux/Proton game with a small scripted action sequence, followed by M4
controller and M5 UI.
