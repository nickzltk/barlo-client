# Barlo Client — T3 Clean-Machine / Clean-VM Checklist

Status: checklist written 2026-12-22; **execution pending** on a Windows 11
machine/VM and a macOS machine/VM. Record results at the bottom; do not mark an
item passed without performing it.

Goal: verify the end-user, zero-terminal flow on a clean OS, including
uninstall/restore and zero residue. Tester may use a terminal to prepare the VM
or build the app, but every end-user step in this checklist must be GUI-only.

## 0. Preparation (each target OS)

- [ ] Start from a clean OS install or a fresh VM snapshot with no prior Barlo
      files.
- [ ] Install Steam and Balatro 1.0.1o through the normal Steam UI.
- [ ] Launch Balatro once and confirm it reaches the main menu (so Steam/save
      folders exist).
- [ ] Confirm no `Mods/barlo-client`, no Lovely injector files, and no
      `barlo-client` app-data folder exist before starting.
- [ ] Have the release installer/artifact (or a release build of the app) and
      network access available.
- [ ] Note the OS build, Balatro version, app version, model revision, tester
      and date in the results section.

## A. Windows 11 (real machine or Windows 11 VM)

Use a real Windows 11 machine or a KVM/QEMU Windows 11 VM with Steam + Balatro.

### A.1 Install the app

- [ ] Download the NSIS installer and run it.
- [ ] Confirm installation is per-user and **no UAC/admin prompt** appears.
- [ ] If SmartScreen appears (unsigned build), follow the GUI-only steps:
      **More info → Run anyway**. Do not use a terminal/PowerShell workaround.
- [ ] Confirm Barlo Client starts and shows onboarding/setup.

### A.2 First launch, game detection, model download

- [ ] Confirm Balatro is auto-detected in the usual Steam folder; check the
      displayed game folder and `%APPDATA%\Balatro` save folder.
- [ ] Confirm manual folder browse/input fallback exists.
- [ ] On the Models tab, confirm the signed registry list loads and the
      **Import local model folder…** button is present.
- [ ] Download at least one model from the live registry; confirm progress and
      SHA-256/revision verification completes and the model becomes selected.
- [ ] Confirm no model/settings files are required to be edited by hand.

### A.2b Auto-update

- [ ] Verify Settings → Updates shows current version, **Check for updates**,
      and **Check for updates on startup**; test banner/Later/progress.
- [ ] Verify a tampered/invalid update signature is refused and nothing is
      installed; verify a real vN → vN+1 update installs/restarts.

### A.3 Automatic Client Bridge Mod setup

- [ ] Confirm that once Balatro is detected on first launch, Lovely 0.10.0 +
      the Client Bridge Mod install automatically with no install button or
      models-only choice (progress card shown, then restart-Balatro notice).
- [ ] Verify in Explorer that `winmm.dll` and `Mods\barlo-client\` exist in the
      game folder / `%APPDATA%\Balatro` (not the game install folder for mods).
- [ ] Verify Setup shows the Client Bridge Mod ready/installed, Lovely present,
      hash match, and the disclosure line about what the mod does.
- [ ] (Optional refusal test on a fresh snapshot) Put an unrelated
      non-Lovely `winmm.dll` in the game folder; confirm automatic setup
      refuses to overwrite it, shows the conflict card, and Retry works after
      renaming the file.
- [ ] (Optional coexistence test) With Steamodded/existing Lovely present,
      confirm Barlo reuses it and records it as existing.

### A.4 Run the game and verify the pipeline

- [ ] Launch Balatro normally through Steam (Windows needs no launch option).
- [ ] Start/continue a run and reach a decision point; verify
      `%APPDATA%\Balatro\barlo_state.json` appears (not in the game folder).
- [ ] Confirm the app shows the state summary and **What would Barlo do?**
      returns a recommendation in under 1 second.
- [ ] Confirm a face-down card/joker is shown as `?` and never revealed.
- [ ] Confirm the recommendation survives the mod's 2-second heartbeat.
- [ ] Quit Balatro; wait 12–15 s and confirm the app shows the stale warning
      without crashing.
- [ ] Confirm normal gameplay continues while the app is open (read-only).

### A.5 Uninstall and restore

- [ ] Click **Uninstall Client Bridge Mod & restore backups** and confirm.
- [ ] Relaunch the app and confirm the Client Bridge Mod stays uninstalled
      (no automatic reinstall) until **Set up Client Bridge Mod** / Repair is
      pressed.
- [ ] Verify `Mods\barlo-client\` is gone.
- [ ] Verify Barlo-created `winmm.dll` is removed; if a pre-existing
      `winmm.dll` was backed up as `.barlo-backup`, verify it is restored
      exactly.
- [ ] Verify `barlo_state.json`, `barlo_state.lock`, and Barlo-created
      `barlo_config.json` are gone.
- [ ] Verify `Mods\` is removed if empty and unrelated mods/Steamodded files
      are preserved.
- [ ] Verify Balatro saves/profiles are untouched and the game still launches.

### A.6 App data and zero residue

- [ ] Verify Settings → Updates shows current version, **Check for updates**,
      and **Check for updates on startup**; test banner/Later/progress.
- [ ] Verify a tampered/invalid update signature is refused and nothing is
      installed; verify a real vN → vN+1 update installs/restarts.
- [ ] (Fresh snapshot) Confirm Settings → **Remove all Barlo data & Client
      Bridge Mod** removes the mod + `%APPDATA%\com.nickzltk.barlo-client` and
      quits.
- [ ] Reinstall the app, quit it, then uninstall it via Windows Settings;
      confirm the NSIS pre-uninstall hook runs `--uninstall-cleanup` and leaves
      no app data/mod residue (fallback `%APPDATA%\com.nickzltk.barlo-client`
      removed).
- [ ] Verify no `Mods\barlo-client`, Lovely injector leftovers, state files, or
      Barlo config remain in the game/save folders.
- [ ] Snapshot/record any residue with paths and screenshots.

## B. macOS (borrowed Mac or macOS VM if available)

### B.1 Install the app

- [ ] Download the macOS artifact and open it from Finder.
- [ ] If Gatekeeper blocks the unsigned build, follow the GUI-only
      **Open Anyway** flow (no terminal workaround).
- [ ] Confirm Barlo Client opens and shows onboarding/setup.

### B.2 Detection and model download

- [ ] Confirm Balatro is auto-detected (`Balatro.app` / Steam library path).
- [ ] Download and verify a model from the live registry; confirm selection.
- [ ] Confirm the **Import local model folder…** button is present in Models.

### B.3 Automatic Client Bridge Mod setup and launch via Lovely (T4)

- [ ] Confirm Lovely + the Client Bridge Mod install automatically once
      Balatro is detected (no install button or models-only choice);
      verify `liblovely.dylib`, `run_lovely_macos.sh` and
      `Mods/barlo-client/` are installed.
- [ ] Confirm the app shows the **Launch Balatro (Lovely)** button (Play and
      Setup screens).
- [ ] Click it; verify it starts Balatro via `run_lovely_macos.sh` without
      admin rights or a terminal.
- [ ] Verify the mod loads, `barlo_state.json` appears in the save folder, and
      **What would Barlo do?** works in under 1 second.
- [ ] Verify face-down masking, heartbeat stability, and stale after quitting
      the game (>10 s).

### B.4 Uninstall and zero residue

- [ ] Verify Settings → Updates (check button + banner/tamper refusal/real update).
- [ ] Verify Settings → **Remove all Barlo data & Client Bridge Mod** removes mod + app data and quits.
- [ ] Uninstall the Client Bridge Mod; verify Barlo-installed `liblovely.dylib`,
      `run_lovely_macos.sh`, `Mods/barlo-client`, state files and Barlo config
      are removed, and relaunching the app does not auto-reinstall it.
- [ ] If an existing Lovely was reused, verify it and unrelated mods are
      untouched.
- [ ] Quit/uninstall the app and verify
      `~/Library/Application Support/com.nickzltk.barlo-client` is removed or
      removable.
- [ ] Verify Balatro saves/profiles are untouched and the game still launches.

## C. Linux / Steam Proton (reference; laptop leg already exercised)

- [ ] Auto-detect finds the game and the Proton save dir under
      `compatdata/2379780/pfx/...`.
- [ ] Automatic setup places Windows `winmm.dll` in the game folder and the
      mod in `AppData/Roaming/Balatro/Mods/barlo-client` once the folder is
      chosen/detected (no install button).
- [ ] Install writes the Wine `winmm` override into the Proton prefix
      (`user.reg`); launch Balatro from Steam with **no** launch option and
      verify the mod loads.
- [ ] Uninstall removes/restores the Wine override, mod files, state files,
      config and Lovely runtime files, and preserves unrelated mods.
- [ ] Verify the `.deb` `prerm`/`postrm` scripts do NOT clean on upgrade
      (`apt install ./newer.deb`) but do clean `~/.local/share/com.nickzltk.barlo-client`
      and the Client Bridge Mod on `apt remove`/`purge`; verify AppImage users
      can use Settings → Remove all Barlo data and delete the AppImage.
- [ ] Record the actual Linux distro/Proton version if rerun.

## Results

Fill this in after execution; leave blank until then.

- Operating system / build: ______________________
- Balatro version: ______________________
- Barlo Client version / commit: ______________________
- Model / revision: ______________________
- Tester / date: ______________________

| Area | Pass | Fail | Notes / evidence |
|---|---|---|---|
| A.1 Windows install (no admin/SmartScreen GUI) | [ ] | [ ] | |
| A.2 Windows detection + live model download | [ ] | [ ] | |
| A.3 Windows automatic Client Bridge Mod setup + health | [ ] | [ ] | |
| A.4 Windows real-game run + stale + hidden info | [ ] | [ ] | |
| A.5 Windows uninstall/restore | [ ] | [ ] | |
| A.6 Windows zero residue | [ ] | [ ] | |
| B.1 macOS install/Gatekeeper | [ ] | [ ] | |
| B.2 macOS detection + model download | [ ] | [ ] | |
| B.3 macOS Lovely launch button + run | [ ] | [ ] | |
| B.4 macOS uninstall + zero residue | [ ] | [ ] | |
| C Linux/Proton override + uninstall (optional) | [ ] | [ ] | |

### Problems encountered

1. ____________________________________________________________
2. ____________________________________________________________
3. ____________________________________________________________

### Scheduling notes

- Windows leg: can run on the home desktop or a Windows 11 VM on Linux.
- macOS leg: needs a borrowed Mac or macOS environment; schedule when
  available.
