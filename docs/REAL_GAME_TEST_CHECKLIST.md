# Barlo Client — Real-Game Testing Checklist

This checklist is for a **human tester** with a real Balatro installation. It
documents what must be verified; it does not record any results yet. Nothing
in this document has been tested in a real game.

Requirements referenced here come from `PLAN.md` (§5.1, §5.2, §6, §7, §11)
and `docs/PROGRESS.md` (Phase 0 "Mod spike (real Balatro)" is still open).

## 1. Purpose and prerequisites

**Purpose:** verify the companion mod, Lovely injector handling, state
capture, inference and read-only behaviour in a real Balatro installation,
and verify that uninstalling restores the original files.

Prerequisites:

- [ ] Balatro 1.0.1o is installed.
- [ ] Lovely v0.10.0 is available (the application installs the pinned
      version).
- [ ] Barlo Client is installed.
- [ ] At least one usable model is installed.

## 2. Initial installation

- [ ] Detect the game automatically.
- [ ] Verify the detected game directory.
- [ ] Install the companion mod through the application.
- [ ] Confirm successful installation.

## 3. Lovely injector verification

- [ ] Verify the correct platform-specific injector file was installed
      (`winmm.dll` on Windows; `liblovely.dylib` + `run_lovely_macos.sh` on
      macOS; `liblovely.so` + `run_lovely_linux.sh` on Linux).
- [ ] Verify that an existing file is backed up (`.barlo-backup`).
- [ ] Verify that the application does not overwrite an unrelated injector
      file (it must refuse and tell the user if a non-Lovely file with that
      name exists).

## 4. Companion mod verification

- [ ] Verify that the mod is loaded.
- [ ] Verify that the game continues to function normally.
- [ ] Verify that the mod writes `barlo_state.json` into the save directory
      (not the game install directory).
- [ ] Verify that `barlo_state.lock` is removed after writing.

## 5. Game-state capture

- [ ] Verify that the application detects the state file.
- [ ] Verify that the displayed game state changes when the game state
      changes.
- [ ] Verify that the application handles the game being closed (no crash;
      state goes stale after 10 s).

## 6. Decision-state coverage

For each decision state: verify that a valid state is captured and that the
application can process it.

### 6.1 Selecting hand

- [ ] A valid state is captured.
- [ ] The application can process it.

### 6.2 Blind select

- [ ] A valid state is captured.
- [ ] The application can process it.

### 6.3 Shop

- [ ] A valid state is captured.
- [ ] The application can process it.

### 6.4 Tarot pack

- [ ] A valid state is captured.
- [ ] The application can process it.

### 6.5 Planet pack

- [ ] A valid state is captured.
- [ ] The application can process it.

### 6.6 Spectral pack

- [ ] A valid state is captured.
- [ ] The application can process it.

### 6.7 Standard pack

- [ ] A valid state is captured.
- [ ] The application can process it.

### 6.8 Buffoon pack

- [ ] A valid state is captured.
- [ ] The application can process it.

## 7. Recommendation verification

- [ ] Press **Ask**
- [ ] Verify that a recommendation is displayed.
- [ ] Verify that selected cards are highlighted correctly.
- [ ] Verify that the action description is readable.
- [ ] Verify that the displayed model name is correct.

## 8. Hidden information verification

- [ ] Verify that face-down cards are not revealed.
- [ ] Verify that face-down jokers are not revealed.
- [ ] Verify that the displayed information corresponds to what the player
      can actually see.

## 9. Read-only / opt-in action behaviour

- [ ] Verify that in Advise mode the model does not execute game actions.
- [ ] Verify that Barlo does not modify game saves by itself (outside normal
      game actions when Play mode is explicitly enabled).
- [ ] Verify that normal gameplay continues when the application is open.
- [ ] Verify that Play mode is off by default and requires explicit mode
      selection; Stop is always reachable.
- [ ] Verify that Play mode executes one move per Play move press, and Auto
      plays one move per settled state; verify shop, packs, reorder, forced
      card/Death ordering and cash-out.
- [ ] Verify that an old companion mod (< 0.5.1) disables Play mode with a
      reinstall message.
- [ ] Verify win screen: Auto with **Goes into endless** off pauses with Auto
      still ticked; enabling it and pressing **Start auto-play** presses Endless
      Mode and continues the run.
- [ ] Verify game over: Auto with **Starts new runs** off pauses with Auto still
      ticked; enabling it and pressing **Start auto-play** starts a new run on
      the same deck/stake.
- [ ] Verify Auto stays ticked when an action is interrupted (e.g. win screen,
      game over, stale state, rejected action); only unchecking Auto or leaving
      Play mode clears it.
- [ ] Verify Setup checkbox **AI-supported runs count for unlockables, stake
      stickers, achievements, etc.** is off by default; with it off, a run where
      you ask the AI does not change profile unlocks/achievements/stats
      after the run ends, while player settings and next-run choices are kept.
      With it on, AI-supported runs count normally.
- [ ] Verify model-neutral labels (**Advise** / **Play** / **Ask**) and generic
      model info (White/Gold win-rate benchmarks from the registry, first row
      bold with a thick line below it, All decks row for generalists, per-deck
      rows for specialists with generalist rows below, "no data" where
      unavailable, no hardcoded Barlo model names/rates).
- [ ] Verify Setup installs companion mod v0.5.1; there is no
      version dropdown or v0.1.0 option.
- [ ] Verify `reorder_hand` in the real game: the picked cards move to the front
      of the hand in order, nothing is selected, and the next recommendation
      reads the new order.
- [ ] Verify manual Play always previews (no settings icon with Auto off),
      Auto arms without playing, **Start auto-play** starts and becomes
      **STOP**, STOP stays in Play mode and returns to Start auto-play, and
      the settings icon appears only when Auto is on. Verify its popup contains
      Preview, Delay, Goes into endless, Starts new runs in that order, stays
      open while toggling checkboxes, and the delay slider updates live while
      dragging without snapping back.
- [ ] Verify clicking anywhere on the move strip opens the scrollable full move
      history, and each entry shows its Ante/blind/shop context.
- [ ] Verify Settings -> Developer trace writes JSONL state/recommendation/
      action records to the shown file when enabled, and nothing when off.
- [ ] Verify **Hide Lovely console on Balatro startup** is checked by default,
      adds `--disable-console` to Balatro's Steam LaunchOptions (preserving
      existing options), hides Lovely's console after restarting Steam/Balatro,
      and unchecking restores the console.

## 10. Uninstallation and restoration

- [ ] Uninstall the companion mod.
- [ ] Verify that Barlo-created files are removed.
- [ ] Verify that original backed-up files are restored.
- [ ] Verify that unrelated files are preserved.

## 11. Test results

Do not fill this in before running the tests. Never mark an item as passed
without having performed it.

### Environment

- Operating system and version: ______________________
- Balatro version: ______________________
- Barlo Client version: ______________________
- Model used: ______________________
- Tester: ______________________
- Date: ______________________

### Results

Legend: check exactly one of **Pass** or **Fail** per item, and record notes.

| Item | Pass | Fail | Notes |
|---|---|---|---|
| 2. Detect the game automatically | [ ] | [ ] | |
| 2. Verify the detected game directory | [ ] | [ ] | |
| 2. Install the companion mod through the application | [ ] | [ ] | |
| 2. Confirm successful installation | [ ] | [ ] | |
| 3. Correct platform-specific injector file | [ ] | [ ] | |
| 3. Existing file is backed up | [ ] | [ ] | |
| 3. Unrelated injector file is not overwritten | [ ] | [ ] | |
| 4. Mod is loaded | [ ] | [ ] | |
| 4. Game continues to function normally | [ ] | [ ] | |
| 4. `barlo_state.json` written to the save directory | [ ] | [ ] | |
| 4. `barlo_state.lock` removed after writing | [ ] | [ ] | |
| 5. Application detects the state file | [ ] | [ ] | |
| 5. Displayed game state changes with the game | [ ] | [ ] | |
| 5. Application handles the game being closed | [ ] | [ ] | |
| 6.1 Selecting hand: valid state captured | [ ] | [ ] | |
| 6.1 Selecting hand: application processes it | [ ] | [ ] | |
| 6.2 Blind select: valid state captured | [ ] | [ ] | |
| 6.2 Blind select: application processes it | [ ] | [ ] | |
| 6.3 Shop: valid state captured | [ ] | [ ] | |
| 6.3 Shop: application processes it | [ ] | [ ] | |
| 6.4 Tarot pack: valid state captured | [ ] | [ ] | |
| 6.4 Tarot pack: application processes it | [ ] | [ ] | |
| 6.5 Planet pack: valid state captured | [ ] | [ ] | |
| 6.5 Planet pack: application processes it | [ ] | [ ] | |
| 6.6 Spectral pack: valid state captured | [ ] | [ ] | |
| 6.6 Spectral pack: application processes it | [ ] | [ ] | |
| 6.7 Standard pack: valid state captured | [ ] | [ ] | |
| 6.7 Standard pack: application processes it | [ ] | [ ] | |
| 6.8 Buffoon pack: valid state captured | [ ] | [ ] | |
| 6.8 Buffoon pack: application processes it | [ ] | [ ] | |
| 7. Press **Ask** | [ ] | [ ] | |
| 7. Recommendation is displayed | [ ] | [ ] | |
| 7. Selected cards are highlighted correctly | [ ] | [ ] | |
| 7. Action description is readable | [ ] | [ ] | |
| 7. Displayed model name is correct | [ ] | [ ] | |
| 8. Face-down cards are not revealed | [ ] | [ ] | |
| 8. Face-down jokers are not revealed | [ ] | [ ] | |
| 8. Displayed information matches what the player can see | [ ] | [ ] | |
| 9. Ask mode does not execute game actions | [ ] | [ ] | |
| 9. Barlo does not modify game saves by itself | [ ] | [ ] | |
| 9. Normal gameplay continues while the application is open | [ ] | [ ] | |
| 9. Play mode off by default; Stop reachable | [ ] | [ ] | |
| 9. Play mode manual/Auto one move per press/state | [ ] | [ ] | |
| 9. Play mode shop/packs/reorder/forced/Death/cash-out | [ ] | [ ] | |
| 9. Old mod disables Play mode with reinstall message | [ ] | [ ] | |
| 9. Endless Mode control screen / Auto option | [ ] | [ ] | |
| 9. New-run control screen / Auto option | [ ] | [ ] | |
| 9. Auto stays ticked on interruption | [ ] | [ ] | |
| 9. AI-supported runs count off by default / profile guard | [ ] | [ ] | |
| 9. Model-neutral labels and registry benchmarks | [ ] | [ ] | |
| 10. Companion mod uninstalls | [ ] | [ ] | |
| 10. Barlo-created files are removed | [ ] | [ ] | |
| 10. Original backed-up files are restored | [ ] | [ ] | |
| 10. Unrelated files are preserved | [ ] | [ ] | |

### Problems encountered

Describe each problem, the step where it occurred, and any log excerpts or
screenshots attached.

1. ____________________________________________________________
2. ____________________________________________________________
3. ____________________________________________________________
