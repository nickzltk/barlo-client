# Barlo Client — Clean-Install Checklist

Documentation only. This checklist describes what a **human tester** must
verify on a clean machine or virtual machine; no installation testing has
been performed yet. Requirements come from `PLAN.md` §1, §5.5, §5.6 and §14.

Do not use terminal workarounds for first-launch warnings. The product goal is
a zero-terminal experience, so every first-launch step below is GUI-only.

---

## A. Windows 11

### A.1 Fresh installation

- [ ] Start from a clean machine or virtual machine.
- [ ] Download the installer (NSIS, per-user).
- [ ] Verify that the installer can be launched.
- [ ] Verify that installation does not require administrator privileges
      (no UAC elevation prompt).
- [ ] Verify that the application starts successfully.

Expected SmartScreen warning (unsigned build): Windows may show
"Windows protected your PC". GUI-only instructions to document and follow:

1. Click **More info**.
2. Click **Run anyway**.

Do not document or use a terminal/PowerShell workaround.

### A.2 First launch

- [ ] Verify that the application opens.
- [ ] Verify that Balatro can be detected (Steam library paths are searched
      automatically).
- [ ] Verify that manual folder selection is available (browse/input
      fallback).
- [ ] Verify that the user can proceed without manually editing
      configuration files.

### A.3 Model management

- [ ] Verify that installed models are displayed.
- [ ] Verify that model selection works.
- [ ] Verify that model download progress is displayed.
- [ ] Verify that an installed model can be selected.

**Important:** verify the signed public Barlo registry still serves the
required safetensors fields before claiming public model downloads work.

### A.4 Client Bridge Mod (automatic setup)

- [ ] Verify that once Balatro is detected, the Client Bridge Mod + Lovely 0.10.0 install automatically with no install button or models-only choice (progress card shown).
- [ ] Verify that success shows a "restart Balatro" notice and Setup reports the Client Bridge Mod ready/health.
- [ ] Verify that optimistic/offline/conflict failures show an actionable card with Retry and Details (e.g. rename/remove a non-Lovely `winmm.dll`, then Retry succeeds without overwriting it).
- [ ] Verify that an existing Steamodded/Lovely install is reused and reported as existing.

### A.5 Main application

- [ ] Verify that the dashboard opens.
- [ ] Verify that game status is displayed.
- [ ] Verify that model status is displayed.
- [ ] Verify that Settings opens.
- [ ] Verify that logs can be viewed.
- [ ] Verify Settings → Updates shows current version, **Check for updates**, and **Check for updates on startup**.
- [ ] Verify a newer published release shows the update banner (Download & install / Later); Later hides it until a newer version.
- [ ] Verify a tampered/invalid update signature is refused and nothing is installed; verify a real vN → vN+1 update installs/restarts.

### A.6 Uninstallation

- [ ] Verify that the application can uninstall the Client Bridge Mod (Setup → **Uninstall Client Bridge Mod & restore backups**).
- [ ] Verify that original files are restored.
- [ ] Verify that an explicit uninstall stays uninstalled after relaunching the app (no automatic reinstall) until Repair/Set up is pressed.
- [ ] Verify Settings → **Remove all Barlo data & Client Bridge Mod** lists removed paths, restores backups, deletes the app data dir and quits.
- [ ] Verify uninstalling Barlo via Windows Settings runs `--uninstall-cleanup` (NSIS pre-uninstall hook) and leaves no app data/mod residue (fallback `%APPDATA%\com.nickzltk.barlo-client` removed).
- [ ] Verify that application data can be removed as intended.
- [ ] Verify that no unrelated game files are deleted.

### A.7 Results

- Operating system version: ______________________
- Application version: ______________________
- Tester: ______________________
- Date: ______________________

| Stage | Pass | Fail | Notes |
|---|---|---|---|
| A.1 Fresh installation | [ ] | [ ] | |
| A.2 First launch | [ ] | [ ] | |
| A.3 Model management | [ ] | [ ] | |
| A.4 Client Bridge Mod | [ ] | [ ] | |
| A.5 Main application | [ ] | [ ] | |
| A.6 Uninstallation | [ ] | [ ] | |

**Problems encountered:**

1. ____________________________________________________________
2. ____________________________________________________________
3. ____________________________________________________________

---

## B. macOS

### B.1 Fresh installation

- [ ] Start from a clean machine or virtual machine.
- [ ] Download the installer (DMG).
- [ ] Verify that the installer can be launched.
- [ ] Verify that installation does not require administrator privileges.
- [ ] Verify that the application starts successfully.

Expected Gatekeeper warning (unsigned/ad-hoc-signed build): GUI-only
instructions to document and follow:

1. Right-click the application and choose **Open**, or
2. Open **System Settings → Privacy & Security** and click **Open Anyway**.

Do not document or use a terminal workaround (for example, no
`xattr`/`codesign`/`spctl` commands).

### B.2 First launch

- [ ] Verify that the application opens.
- [ ] Verify that Balatro can be detected (common macOS paths are searched
      automatically).
- [ ] Verify that manual folder selection is available (browse/input
      fallback).
- [ ] Verify that the user can proceed without manually editing
      configuration files.

### B.2b App auto-update

- [ ] Verify Settings → Updates shows the current version, **Check for updates**, and **Check for updates on startup**.
- [ ] Verify a newer published release shows the update banner with Download & install / Later; Later hides it until a newer version.
- [ ] Verify a tampered/invalid update signature is refused with a clear error and nothing is installed.
- [ ] Verify a real update from vN to vN+1 installs and restarts on Windows/Linux.

### B.3 Model management

- [ ] Verify that installed models are displayed.
- [ ] Verify that model selection works.
- [ ] Verify that model download progress is displayed.
- [ ] Verify that an installed model can be selected.

**Important:** the public Barlo registry currently lacks the required
safetensors fields. Do not claim that public model downloads work until this
dependency is resolved in the separate `nickzltk/barlo` repository.

### B.4 Client Bridge Mod (automatic setup)

- [ ] Verify that once Balatro is detected, the Client Bridge Mod + Lovely install automatically with no install button or models-only choice.
- [ ] Verify that success shows a "restart Balatro" notice and Setup reports the Client Bridge Mod ready/health.
- [ ] Verify that failures show an actionable card with Retry and Details.
- [ ] Verify that uninstall stays uninstalled after relaunch until Repair/Set up is pressed.
- [ ] Verify Settings → **Remove all Barlo data & Client Bridge Mod** works and removes app data.

macOS Lovely launch-script requirement: Lovely on macOS requires launching
Balatro via `run_lovely_macos.sh`, not through Steam (see
`docs/PROGRESS.md`). The setup screen notes this; verify that the note is
present and understandable.

### B.5 Main application

- [ ] Verify that the dashboard opens.
- [ ] Verify that game status is displayed.
- [ ] Verify that model status is displayed.
- [ ] Verify that Settings opens.
- [ ] Verify that logs can be viewed.

### B.6 Uninstallation

- [ ] Verify that the application can uninstall the Client Bridge Mod.
- [ ] Verify that original files are restored.
- [ ] Verify that an explicit uninstall stays uninstalled after relaunching the app (no automatic reinstall) until Repair/Set up is pressed.
- [ ] Verify Settings → **Remove all Barlo data & Client Bridge Mod** removes app data and quits.
- [ ] Verify that application data can be removed as intended.
- [ ] Verify that no unrelated game files are deleted.

### B.7 Results

- Operating system version: ______________________
- Application version: ______________________
- Tester: ______________________
- Date: ______________________

| Stage | Pass | Fail | Notes |
|---|---|---|---|
| B.1 Fresh installation | [ ] | [ ] | |
| B.2 First launch | [ ] | [ ] | |
| B.3 Model management | [ ] | [ ] | |
| B.4 Client Bridge Mod | [ ] | [ ] | |
| B.5 Main application | [ ] | [ ] | |
| B.6 Uninstallation | [ ] | [ ] | |

**Problems encountered:**

1. ____________________________________________________________
2. ____________________________________________________________
3. ____________________________________________________________
