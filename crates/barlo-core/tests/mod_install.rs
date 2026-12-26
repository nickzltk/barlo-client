use std::io::Write;
use std::path::PathBuf;

use barlo_core::game::install::{
    LovelyFileSource, detect_lovely, extract_lovely_archive, install_mod, install_mod_with_lovely,
    install_mod_with_lovely_version, load_manifest, mod_health, uninstall_mod, write_mod_config,
};
use barlo_core::game::paths::{
    ArchiveKind, GamePaths, Platform, macos_lovely_script, mods_dir_for, mods_dir_for_game,
    parse_library_folders,
};

fn test_paths(game_dir: &std::path::Path, save_dir: &std::path::Path) -> GamePaths {
    GamePaths {
        game_dir: game_dir.to_path_buf(),
        mods_dir: mods_dir_for(save_dir, Platform::Windows),
        save_dir: save_dir.to_path_buf(),
        platform: Platform::Windows,
        via_proton: false,
    }
}

fn lovely_payload() -> Vec<(String, Vec<u8>)> {
    vec![("winmm.dll".to_string(), b"NEW LOVELY WINMM v2".to_vec())]
}

#[test]
fn installs_lovely_when_missing_and_uninstall_removes_app_files() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let paths = test_paths(&game_dir, &save_dir);

    let report = install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    assert_eq!(report.mod_version, "0.4.1");
    assert_eq!(report.lovely_version, "0.10.0");
    assert!(!report.lovely_reused);
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"NEW LOVELY WINMM v2"
    );
    assert!(!game_dir.join("winmm.dll.barlo-backup").exists());
    let mod_dir = paths.mods_dir.join("barlo-client");
    for f in [
        "lovely.toml",
        "main.lua",
        "src/state.lua",
        "src/act.lua",
        "src/json.lua",
        "src/config.lua",
        "mod.json",
    ] {
        assert!(mod_dir.join(f).is_file(), "missing {f}");
    }
    assert!(save_dir.join("barlo_config.json").is_file());

    let health = mod_health(&paths, &app_data);
    assert!(health.installed, "health: {health:?}");
    assert!(health.hash_match);
    assert!(health.mod_dir_present);
    assert!(health.lovely_present);
    assert!(!health.lovely_external);
    assert!(!health.steamodded_present);
    assert!(health.issues.is_empty());

    // Changing one mod file makes health report drift.
    std::fs::write(mod_dir.join("main.lua"), b"-- tampered").unwrap();
    let health = mod_health(&paths, &app_data);
    assert!(!health.installed);
    assert!(!health.hash_match);

    // Uninstall removes exactly its files.
    write_mod_config(&save_dir, false, 400).unwrap();
    std::fs::write(save_dir.join("barlo_state.json"), b"{}").unwrap();
    std::fs::write(save_dir.join("barlo_state.lock"), b"1").unwrap();
    std::fs::write(save_dir.join("barlo_cmd.json"), b"{}").unwrap();
    std::fs::write(save_dir.join("barlo_cmd_ack.json"), b"{}").unwrap();
    std::fs::create_dir_all(paths.mods_dir.join("lovely/log")).unwrap();
    std::fs::write(paths.mods_dir.join("lovely/log/lovely.log"), b"log").unwrap();
    let changed = uninstall_mod(&paths, &app_data).unwrap();
    assert!(!changed.is_empty());
    assert!(!game_dir.join("winmm.dll").exists());
    assert!(!mod_dir.exists());
    assert!(!save_dir.join("barlo_config.json").exists());
    assert!(!save_dir.join("barlo_state.json").exists());
    assert!(!save_dir.join("barlo_state.lock").exists());
    assert!(!save_dir.join("barlo_cmd.json").exists());
    assert!(!save_dir.join("barlo_cmd_ack.json").exists());
    assert!(!paths.mods_dir.join("lovely").exists());
    assert!(!paths.mods_dir.exists());
    assert!(!app_data.join("barlo_mod_manifest.json").exists());
    assert!(!mod_health(&paths, &app_data).installed);
}

#[test]
fn config_writes_preserve_allow_actions_flag() {
    let dir = tempfile::tempdir().unwrap();
    let save_dir = dir.path().join("save");
    std::fs::create_dir_all(&save_dir).unwrap();
    barlo_core::game::install::write_mod_config_full(&save_dir, true, true, 300).unwrap();
    let (enabled, allow, poll) = barlo_core::game::install::read_mod_config(&save_dir);
    assert!(enabled);
    assert!(allow);
    assert_eq!(poll, 300);
    // Updating watch settings keeps the action permission.
    write_mod_config(&save_dir, false, 450).unwrap();
    let (enabled, allow, poll) = barlo_core::game::install::read_mod_config(&save_dir);
    assert!(!enabled);
    assert!(allow);
    assert_eq!(poll, 450);
    // Disabling actions preserves watch settings.
    barlo_core::game::install::set_mod_actions_allowed(&save_dir, false).unwrap();
    let (enabled, allow, poll) = barlo_core::game::install::read_mod_config(&save_dir);
    assert!(!enabled);
    assert!(!allow);
    assert_eq!(poll, 450);

    // AI-supported runs counting is off by default and preserved across the
    // other config writes; toggling it preserves watch/action settings.
    let (_, _, ai_runs_count, _) = barlo_core::game::install::read_mod_config_full(&save_dir);
    assert!(!ai_runs_count);
    barlo_core::game::install::set_ai_runs_count(&save_dir, true).unwrap();
    let (enabled, allow, ai_runs_count, poll) =
        barlo_core::game::install::read_mod_config_full(&save_dir);
    assert!(!enabled);
    assert!(!allow);
    assert!(ai_runs_count);
    assert_eq!(poll, 450);
    barlo_core::game::install::write_mod_config(&save_dir, true, 500).unwrap();
    let (enabled, allow, ai_runs_count, poll) =
        barlo_core::game::install::read_mod_config_full(&save_dir);
    assert!(enabled);
    assert!(!allow);
    assert!(ai_runs_count);
    assert_eq!(poll, 500);
}

#[test]
fn reuses_existing_lovely_with_steamodded_and_leaves_it_on_uninstall() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    std::fs::write(game_dir.join("winmm.dll"), b"OLD LOVELY v1").unwrap();
    let paths = test_paths(&game_dir, &save_dir);
    std::fs::create_dir_all(paths.mods_dir.join("Steamodded")).unwrap();

    let detected = detect_lovely(&paths);
    assert!(detected.complete());
    assert!(detected.steamodded_present);
    assert_eq!(detected.valid_files.len(), 1);

    // Complete existing Lovely: no download is attempted.
    let report = install_mod(&paths, &app_data).unwrap();
    assert!(report.lovely_reused);
    assert_eq!(report.lovely_external_count, 1);
    assert_eq!(report.lovely_written_count, 0);
    assert_eq!(report.lovely_version, "existing");
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"OLD LOVELY v1"
    );
    assert!(!game_dir.join("winmm.dll.barlo-backup").exists());
    let manifest = load_manifest(&app_data).unwrap().unwrap();
    assert_eq!(manifest.lovely_files[0].source, LovelyFileSource::Existing);

    let health = mod_health(&paths, &app_data);
    assert!(health.installed, "health: {health:?}");
    assert!(health.lovely_present);
    assert!(health.lovely_external);
    assert!(health.steamodded_present);
    assert!(health.issues.is_empty());

    // Uninstall removes the mod but never touches Lovely or Steamodded.
    std::fs::create_dir_all(paths.mods_dir.join("lovely")).unwrap();
    std::fs::write(paths.mods_dir.join("lovely/existing.log"), b"keep").unwrap();
    uninstall_mod(&paths, &app_data).unwrap();
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"OLD LOVELY v1"
    );
    assert!(paths.mods_dir.join("Steamodded").is_dir());
    assert!(paths.mods_dir.join("lovely/existing.log").is_file());
    assert!(!paths.mods_dir.join("barlo-client").exists());
    assert!(!app_data.join("barlo_mod_manifest.json").exists());
}

#[test]
fn reinstall_preserves_ownership_of_barlo_installed_lovely() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let paths = test_paths(&game_dir, &save_dir);

    let first = install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    assert_eq!(first.lovely_external_count, 0);
    assert_eq!(first.lovely_written_count, 1);
    let second_payload = vec![("winmm.dll".to_string(), b"ANOTHER LOVELY v3".to_vec())];
    let report = install_mod_with_lovely(&paths, &app_data, &second_payload).unwrap();
    assert!(report.lovely_reused);
    assert_eq!(report.lovely_external_count, 0);
    assert_eq!(report.lovely_written_count, 1);
    // Barlo-owned Lovely files are refreshed from the pinned payload.
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"ANOTHER LOVELY v3"
    );
    assert_eq!(report.lovely_version, "0.10.0");
    let manifest = load_manifest(&app_data).unwrap().unwrap();
    assert_eq!(manifest.lovely_files[0].source, LovelyFileSource::App);
    let health = mod_health(&paths, &app_data);
    assert!(health.installed, "health: {health:?}");
    assert!(!health.lovely_external);

    uninstall_mod(&paths, &app_data).unwrap();
    assert!(!game_dir.join("winmm.dll").exists());
    assert!(!paths.mods_dir.join("barlo-client").exists());
}

#[test]
fn partial_existing_lovely_fills_only_missing_files() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    std::fs::write(game_dir.join("liblovely.so"), b"existing lovely library").unwrap();
    let paths = GamePaths {
        game_dir: game_dir.clone(),
        mods_dir: save_dir.join("Mods"),
        save_dir: save_dir.clone(),
        platform: Platform::Linux,
        via_proton: false,
    };
    let payload = vec![
        (
            "liblovely.so".to_string(),
            b"pinned lovely library".to_vec(),
        ),
        (
            "run_lovely_linux.sh".to_string(),
            b"#!/bin/sh\necho lovely\n".to_vec(),
        ),
    ];

    let report = install_mod_with_lovely(&paths, &app_data, &payload).unwrap();
    assert!(report.lovely_reused);
    assert_eq!(report.lovely_external_count, 1);
    assert_eq!(report.lovely_written_count, 1);
    assert_eq!(report.lovely_version, "0.10.0");
    assert_eq!(
        std::fs::read(game_dir.join("liblovely.so")).unwrap(),
        b"existing lovely library"
    );
    assert_eq!(
        std::fs::read(game_dir.join("run_lovely_linux.sh")).unwrap(),
        b"#!/bin/sh\necho lovely\n"
    );
    let manifest = load_manifest(&app_data).unwrap().unwrap();
    let record = |name: &str| {
        manifest
            .lovely_files
            .iter()
            .find(|f| f.path.file_name().and_then(|s| s.to_str()) == Some(name))
            .unwrap()
    };
    assert_eq!(record("liblovely.so").source, LovelyFileSource::Existing);
    assert_eq!(record("run_lovely_linux.sh").source, LovelyFileSource::App);
    let health = mod_health(&paths, &app_data);
    assert!(health.installed, "health: {health:?}");
    assert!(health.lovely_present);
    assert!(health.lovely_external);
    assert!(health.issues.is_empty());

    uninstall_mod(&paths, &app_data).unwrap();
    assert!(game_dir.join("liblovely.so").is_file());
    assert!(!game_dir.join("run_lovely_linux.sh").exists());
    assert!(!paths.mods_dir.join("barlo-client").exists());
}

#[test]
fn old_manifest_without_source_deserializes_and_uninstalls_as_app() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    std::fs::create_dir_all(&app_data).unwrap();
    std::fs::write(game_dir.join("winmm.dll"), b"NEW LOVELY WINMM v2").unwrap();
    std::fs::write(game_dir.join("winmm.dll.barlo-backup"), b"OLD LOVELY v1").unwrap();
    let paths = test_paths(&game_dir, &save_dir);
    let manifest = serde_json::json!({
        "mod_version": "0.1.0",
        "mod_dir": paths.mods_dir.join("barlo-client"),
        "mod_hash": "deadbeef",
        "files": [],
        "lovely_files": [{
            "path": game_dir.join("winmm.dll"),
            "sha256": "legacy",
            "had_backup": true
        }],
        "lovely_version": "0.10.0",
        "created_save_config": false
    });
    std::fs::write(
        app_data.join("barlo_mod_manifest.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let loaded = load_manifest(&app_data).unwrap().unwrap();
    assert_eq!(loaded.lovely_files.len(), 1);
    assert_eq!(loaded.lovely_files[0].source, LovelyFileSource::App);

    uninstall_mod(&paths, &app_data).unwrap();
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"OLD LOVELY v1"
    );
    assert!(!game_dir.join("winmm.dll.barlo-backup").exists());
    assert!(!app_data.join("barlo_mod_manifest.json").exists());
}

#[test]
fn refuses_to_overwrite_non_lovely_file() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    std::fs::write(game_dir.join("winmm.dll"), b"some unrelated DLL").unwrap();
    let paths = test_paths(&game_dir, &save_dir);

    let err = install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap_err();
    assert!(err.to_string().contains("refusing to overwrite"));
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"some unrelated DLL"
    );
    assert!(!paths.mods_dir.join("barlo-client").exists());
    assert!(!app_data.join("barlo_mod_manifest.json").exists());
}

#[test]
fn extracts_lovely_tar_gz_and_lists_expected_files() {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    {
        let mut tar = tar::Builder::new(&mut gz);
        for (name, data) in [
            ("liblovely.so", &b"lovely binary"[..]),
            ("run_lovely_linux.sh", &b"#!/bin/sh\necho lovely\n"[..]),
            ("readme.txt", &b"ignored"[..]),
        ] {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            tar.append_data(&mut h, name, data).unwrap();
        }
        tar.finish().unwrap();
    }
    gz.flush().unwrap();
    let bytes = gz.finish().unwrap();
    let out = extract_lovely_archive(Platform::Linux, &bytes, ArchiveKind::TarGz).unwrap();
    let names: Vec<&str> = out.iter().map(|(n, _)| n.as_str()).collect();
    assert!(names.contains(&"liblovely.so"));
    assert!(names.contains(&"run_lovely_linux.sh"));
    assert!(!names.contains(&"readme.txt"));
    assert_eq!(
        out.iter().find(|(n, _)| n == "liblovely.so").unwrap().1,
        b"lovely binary"
    );

    // Missing required file is an error.
    let err = extract_lovely_archive(Platform::MacOs, &bytes, ArchiveKind::TarGz).unwrap_err();
    assert!(err.to_string().contains("did not contain"));
    for p in [Platform::Windows, Platform::MacOs, Platform::Linux] {
        let asset = p.lovely_asset();
        assert_eq!(asset.sha256.len(), 64, "{:?}", p);
        assert!(asset.url.contains("v0.10.0"));
    }
}

#[test]
fn path_helpers_and_vdf_parser() {
    let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path" "C:\\Program Files (x86)\\Steam"
        "label" ""
    }
    "1"
    {
        "path" "/home/user/.local/share/Steam"
    }
}
"#;
    let libs = parse_library_folders(vdf);
    assert_eq!(libs.len(), 2);
    assert_eq!(libs[0], PathBuf::from("C:\\Program Files (x86)\\Steam"));
    assert_eq!(libs[1], PathBuf::from("/home/user/.local/share/Steam"));
    assert_eq!(
        mods_dir_for(
            std::path::Path::new("/home/u/.local/share/Balatro"),
            Platform::Linux
        ),
        PathBuf::from("/home/u/.local/share/love/Mods")
    );
    assert_eq!(
        mods_dir_for(
            std::path::Path::new("/home/u/.local/share/love"),
            Platform::Linux
        ),
        PathBuf::from("/home/u/.local/share/love/Mods")
    );
    assert_eq!(
        mods_dir_for(
            std::path::Path::new("/home/u/.local/share/Balatro"),
            Platform::Windows
        ),
        PathBuf::from("/home/u/.local/share/Balatro/Mods")
    );
    assert_eq!(
        macos_lovely_script(std::path::Path::new("/Applications/Balatro")),
        PathBuf::from("/Applications/Balatro/run_lovely_macos.sh")
    );
}

#[test]
fn proton_linux_install_uses_windows_lovely_and_save_dir_mods() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir
        .path()
        .join("pfx/drive_c/users/steamuser/AppData/Roaming/Balatro");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let mods_dir = mods_dir_for_game(&save_dir, Platform::Linux, true);
    assert_eq!(mods_dir, save_dir.join("Mods"));
    let paths = GamePaths {
        game_dir: game_dir.clone(),
        mods_dir,
        save_dir: save_dir.clone(),
        platform: Platform::Linux,
        via_proton: true,
    };
    assert_eq!(paths.lovely_platform(), Platform::Windows);

    let report = install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"NEW LOVELY WINMM v2"
    );
    assert!(!game_dir.join("liblovely.so").exists());
    assert!(!game_dir.join("run_lovely_linux.sh").exists());
    assert!(save_dir.join("Mods/barlo-client/main.lua").is_file());
    assert!(!save_dir.join("love/Mods").exists());
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("WINEDLLOVERRIDES"))
    );

    let health = mod_health(&paths, &app_data);
    assert!(health.installed, "health: {health:?}");
    assert!(health.lovely_present);
    assert!(health.issues.is_empty());

    uninstall_mod(&paths, &app_data).unwrap();
    assert!(!game_dir.join("winmm.dll").exists());
    assert!(!save_dir.join("Mods/barlo-client").exists());
    assert!(!save_dir.join("barlo_config.json").exists());
}

fn proton_prefix_fixture(reg_contents: &str) -> (tempfile::TempDir, GamePaths, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let prefix = dir.path().join("pfx");
    let save_dir = prefix.join("drive_c/users/steamuser/AppData/Roaming/Balatro");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(prefix.join("drive_c")).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let reg = prefix.join("user.reg");
    std::fs::write(&reg, reg_contents).unwrap();
    let paths = GamePaths {
        game_dir,
        mods_dir: save_dir.join("Mods"),
        save_dir,
        platform: Platform::Linux,
        via_proton: true,
    };
    (dir, paths, reg)
}

#[test]
fn proton_install_writes_and_restores_winmm_override() {
    let original = "\
[Software\\\\Wine\\\\AppDefaults\\\\Balatro.exe] 1700000000
\"Version\"=\"win11\"

[Software\\\\Wine\\\\DllOverrides] 1700000000
#time=1dcb20f70d350bc
\"api-ms-win-crt-heap-l1-1-0\"=\"native,builtin\"

[Software\\\\Wine\\\\Other] 1700000000
\"keep\"=\"yes\"
";
    let (dir, paths, reg) = proton_prefix_fixture(original);
    let app_data = dir.path().join("appdata");

    let report = install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    assert!(
        !report
            .warnings
            .iter()
            .any(|w| w.contains("WINEDLLOVERRIDES")),
        "override should remove the launch-option warning: {:?}",
        report.warnings
    );
    let after = std::fs::read_to_string(&reg).unwrap();
    assert!(after.contains("\"winmm\"=\"native,builtin\""));
    assert!(after.contains("\"api-ms-win-crt-heap-l1-1-0\"=\"native,builtin\""));
    assert!(after.contains("\"keep\"=\"yes\""));
    let manifest = load_manifest(&app_data).unwrap().unwrap();
    let record = manifest.proton_override.expect("proton override record");
    assert_eq!(record.previous, None);
    assert!(record.section_existed);

    uninstall_mod(&paths, &app_data).unwrap();
    let restored = std::fs::read_to_string(&reg).unwrap();
    assert_eq!(restored, original);
}

#[test]
fn proton_install_restores_previous_winmm_value() {
    let original = "\
[Software\\\\Wine\\\\DllOverrides] 1700000000
\"winmm\"=\"builtin\"
\"api-ms-win-crt-heap-l1-1-0\"=\"native,builtin\"
";
    let (dir, paths, reg) = proton_prefix_fixture(original);
    let app_data = dir.path().join("appdata");

    install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    let after = std::fs::read_to_string(&reg).unwrap();
    assert!(after.contains("\"winmm\"=\"native,builtin\""));
    let manifest = load_manifest(&app_data).unwrap().unwrap();
    assert_eq!(
        manifest.proton_override.unwrap().previous.as_deref(),
        Some("builtin")
    );

    uninstall_mod(&paths, &app_data).unwrap();
    assert_eq!(std::fs::read_to_string(&reg).unwrap(), original);
}

#[test]
fn proton_install_creates_and_removes_missing_dlloverrides_section() {
    let original = "\
[Software\\\\Wine\\\\AppDefaults\\\\Balatro.exe] 1700000000
\"Version\"=\"win11\"
";
    let (dir, paths, reg) = proton_prefix_fixture(original);
    let app_data = dir.path().join("appdata");

    install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    let after = std::fs::read_to_string(&reg).unwrap();
    assert!(after.contains("[Software\\\\Wine\\\\DllOverrides]"));
    assert!(after.contains("\"winmm\"=\"native,builtin\""));
    let manifest = load_manifest(&app_data).unwrap().unwrap();
    assert!(!manifest.proton_override.unwrap().section_existed);

    uninstall_mod(&paths, &app_data).unwrap();
    let restored = std::fs::read_to_string(&reg).unwrap();
    assert!(!restored.contains("DllOverrides"));
    assert!(restored.contains("\"Version\"=\"win11\""));
}

#[test]
fn extracts_lovely_windows_zip() {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("winmm.dll", options).unwrap();
        zip.write_all(b"lovely dll").unwrap();
        zip.finish().unwrap();
    }
    let bytes = cursor.into_inner();
    let out = extract_lovely_archive(Platform::Windows, &bytes, ArchiveKind::Zip).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, "winmm.dll");
    assert_eq!(out[0].1, b"lovely dll");
}
#[test]
fn installs_readonly_version_and_switches_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let paths = test_paths(&game_dir, &save_dir);

    let report =
        install_mod_with_lovely_version(&paths, &app_data, "0.1.0", &lovely_payload()).unwrap();
    assert_eq!(report.mod_version, "0.1.0");
    let mod_dir = paths.mods_dir.join("barlo-client");
    assert!(mod_dir.join("main.lua").is_file());
    assert!(!mod_dir.join("src/act.lua").exists());
    let health = mod_health(&paths, &app_data);
    assert!(health.installed, "health: {health:?}");
    assert_eq!(health.mod_version.as_deref(), Some("0.1.0"));

    let report =
        install_mod_with_lovely_version(&paths, &app_data, "0.4.1", &lovely_payload()).unwrap();
    assert_eq!(report.mod_version, "0.4.1");
    assert!(mod_dir.join("src/act.lua").is_file());
    assert_eq!(
        mod_health(&paths, &app_data).mod_version.as_deref(),
        Some("0.4.1")
    );

    let report =
        install_mod_with_lovely_version(&paths, &app_data, "0.1.0", &lovely_payload()).unwrap();
    assert_eq!(report.mod_version, "0.1.0");
    assert!(!mod_dir.join("src/act.lua").exists());
    let health = mod_health(&paths, &app_data);
    assert!(health.installed, "health: {health:?}");
    assert_eq!(health.mod_version.as_deref(), Some("0.1.0"));
    assert!(
        !load_manifest(&app_data)
            .unwrap()
            .unwrap()
            .files
            .iter()
            .any(|f| f.path == "src/act.lua")
    );

    uninstall_mod(&paths, &app_data).unwrap();
    assert!(!mod_dir.exists());
    assert!(!app_data.join("barlo_mod_manifest.json").exists());
}
#[test]
fn uninstall_restores_steam_launch_options() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    std::fs::create_dir_all(&app_data).unwrap();
    let paths = test_paths(&game_dir, &save_dir);
    let config = dir.path().join("localconfig.vdf");
    let original = "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n\t\t\t\t\t\"2379780\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"WINEDLLOVERRIDES=\\\"winmm=n,b\\\" %command%\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";
    let updated = original.replace(
        "WINEDLLOVERRIDES=\\\"winmm=n,b\\\" %command%",
        "WINEDLLOVERRIDES=\\\"winmm=n,b\\\" %command% --disable-console",
    );
    std::fs::write(&config, &updated).unwrap();
    let manifest = serde_json::json!({
        "mod_version": "0.4.1",
        "mod_dir": paths.mods_dir.join("barlo-client"),
        "mod_hash": "",
        "files": [],
        "lovely_files": [],
        "lovely_version": "existing",
        "created_save_config": false,
        "steam_launch_options": [{
            "path": config,
            "app_id": "2379780",
            "previous": "WINEDLLOVERRIDES=\"winmm=n,b\" %command%"
        }]
    });
    std::fs::write(
        app_data.join("barlo_mod_manifest.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let changed = uninstall_mod(&paths, &app_data).unwrap();
    assert!(changed.contains(&config));
    assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
    assert!(!app_data.join("barlo_mod_manifest.json").exists());
}

#[test]
fn helper_setup_check_classifies_fresh_installed_conflict_and_tamper() {
    use barlo_core::game::install::helper_setup_check;

    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let paths = test_paths(&game_dir, &save_dir);

    let check = helper_setup_check(&paths, &app_data);
    assert!(check.needs_install);
    assert!(!check.current_version);
    assert!(check.conflict_files.is_empty());
    assert!(!check.mod_dir_present);
    assert!(!check.lovely_present);
    assert_eq!(check.mod_version, None);

    // A pre-existing non-Lovely injector file is reported and blocks writes.
    std::fs::write(game_dir.join("winmm.dll"), b"NOT A LOADER").unwrap();
    let check = helper_setup_check(&paths, &app_data);
    assert!(check.needs_install);
    assert_eq!(check.conflict_files, vec![game_dir.join("winmm.dll")]);
    let err = install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap_err();
    assert!(err.to_string().contains("refusing to overwrite"), "{err}");
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"NOT A LOADER"
    );
    assert!(!paths.mods_dir.join("barlo-client").exists());

    // Remove the conflict, install, then check is clean.
    std::fs::remove_file(game_dir.join("winmm.dll")).unwrap();
    install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    let check = helper_setup_check(&paths, &app_data);
    assert!(!check.needs_install);
    assert!(check.current_version);
    assert!(check.conflict_files.is_empty());
    assert!(check.mod_dir_present);
    assert!(check.lovely_present);
    assert_eq!(check.mod_version.as_deref(), Some("0.4.1"));

    // Drift in a mod file triggers a repair.
    std::fs::write(paths.mods_dir.join("barlo-client/main.lua"), b"-- tampered").unwrap();
    let check = helper_setup_check(&paths, &app_data);
    assert!(check.needs_install);
    assert!(check.mod_dir_present);
}

#[test]
fn helper_setup_check_upgrades_old_version_and_keeps_newer_version() {
    use barlo_core::game::install::{MOD_VERSION, helper_setup_check};

    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let paths = test_paths(&game_dir, &save_dir);

    install_mod_with_lovely_version(&paths, &app_data, "0.1.0", &lovely_payload()).unwrap();
    let check = helper_setup_check(&paths, &app_data);
    assert!(check.needs_install);
    assert!(!check.current_version);
    assert_eq!(check.mod_version.as_deref(), Some("0.1.0"));

    install_mod_with_lovely_version(&paths, &app_data, MOD_VERSION, &lovely_payload()).unwrap();
    let check = helper_setup_check(&paths, &app_data);
    assert!(!check.needs_install);
    assert!(check.current_version);

    // Simulate a newer installed mod version: never auto-downgrade it.
    let manifest_path = app_data.join("barlo_mod_manifest.json");
    let mut manifest = load_manifest(&app_data).unwrap().unwrap();
    manifest.mod_version = "0.5.0".into();
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let check = helper_setup_check(&paths, &app_data);
    assert!(!check.needs_install);
    assert!(!check.current_version);
    assert_eq!(check.mod_version.as_deref(), Some("0.5.0"));
}

#[test]
fn helper_setup_check_reuses_external_lovely_with_steamodded() {
    use barlo_core::game::install::helper_setup_check;

    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    std::fs::write(game_dir.join("winmm.dll"), b"OLD LOVELY v1").unwrap();
    let paths = test_paths(&game_dir, &save_dir);
    std::fs::create_dir_all(paths.mods_dir.join("Steamodded")).unwrap();

    let check = helper_setup_check(&paths, &app_data);
    assert!(check.needs_install);
    assert!(check.lovely_present);
    assert!(check.conflict_files.is_empty());
    assert!(!check.mod_dir_present);

    let report = install_mod(&paths, &app_data).unwrap();
    assert!(report.lovely_reused);
    assert_eq!(report.lovely_written_count, 0);
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"OLD LOVELY v1"
    );
    let check = helper_setup_check(&paths, &app_data);
    assert!(!check.needs_install);
    assert!(check.current_version);
    assert!(check.conflict_files.is_empty());
}

#[test]
fn cleanup_all_removes_mod_and_data_dir_but_preserves_unrelated_files() {
    use barlo_core::game::install::cleanup_all;

    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let paths = test_paths(&game_dir, &save_dir);

    install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    std::fs::create_dir_all(paths.mods_dir.join("OtherMod")).unwrap();
    std::fs::write(paths.mods_dir.join("OtherMod/main.lua"), b"-- keep").unwrap();
    std::fs::write(save_dir.join("profile.save"), b"keep saves").unwrap();
    std::fs::create_dir_all(app_data.join("models/barlo-green/rev")).unwrap();
    std::fs::write(
        app_data.join("models/barlo-green/rev/model.safetensors"),
        b"w",
    )
    .unwrap();
    std::fs::write(app_data.join("settings.json"), b"{}").unwrap();

    let report = cleanup_all(Some(&paths), &app_data).unwrap();
    assert!(!report.mod_paths.is_empty());
    assert!(report.data_dir_removed);
    assert!(!app_data.exists());
    assert!(!paths.mods_dir.join("barlo-client").exists());
    assert!(!game_dir.join("winmm.dll").exists());
    assert!(!save_dir.join("barlo_config.json").exists());
    assert!(paths.mods_dir.join("OtherMod/main.lua").is_file());
    assert_eq!(
        std::fs::read(save_dir.join("profile.save")).unwrap(),
        b"keep saves"
    );
}

#[test]
fn cleanup_all_preserves_external_lovely_and_steamodded() {
    use barlo_core::game::install::cleanup_all;

    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    std::fs::write(game_dir.join("winmm.dll"), b"OLD LOVELY v1").unwrap();
    let paths = test_paths(&game_dir, &save_dir);
    std::fs::create_dir_all(paths.mods_dir.join("Steamodded")).unwrap();
    std::fs::write(paths.mods_dir.join("Steamodded/keep.lua"), b"-- keep").unwrap();

    install_mod(&paths, &app_data).unwrap();
    let report = cleanup_all(Some(&paths), &app_data).unwrap();
    assert!(report.data_dir_removed);
    assert!(!app_data.exists());
    assert!(!paths.mods_dir.join("barlo-client").exists());
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"OLD LOVELY v1"
    );
    assert!(paths.mods_dir.join("Steamodded/keep.lua").is_file());
}

#[test]
fn cleanup_all_failure_preserves_manifest_and_data_dir() {
    use barlo_core::game::install::cleanup_all;

    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let paths = test_paths(&game_dir, &save_dir);
    install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    let manifest_path = app_data.join("barlo_mod_manifest.json");
    assert!(manifest_path.is_file());

    // Without game paths the mod cannot be cleaned safely: keep manifest/data.
    let err = cleanup_all(None, &app_data).unwrap_err();
    assert!(err.to_string().contains("game folder"), "{err}");
    assert!(manifest_path.is_file());
    assert!(app_data.is_dir());
    assert!(paths.mods_dir.join("barlo-client").exists());

    // With no manifest and no paths, only the data dir is removed.
    let dir2 = tempfile::tempdir().unwrap();
    let data2 = dir2.path().join("appdata");
    std::fs::create_dir_all(data2.join("logs")).unwrap();
    std::fs::write(data2.join("logs/barlo-client.log"), b"log").unwrap();
    let report = cleanup_all(None, &data2).unwrap();
    assert!(report.mod_paths.is_empty());
    assert!(report.data_dir_removed);
    assert!(!data2.exists());
}

#[test]
fn reinstall_preserves_created_save_config_ownership() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    let paths = test_paths(&game_dir, &save_dir);

    install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    assert!(
        load_manifest(&app_data)
            .unwrap()
            .unwrap()
            .created_save_config
    );
    assert!(save_dir.join("barlo_config.json").is_file());

    // A reinstall/upgrade must not forget that Barlo created the save config.
    install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    assert!(
        load_manifest(&app_data)
            .unwrap()
            .unwrap()
            .created_save_config
    );
    uninstall_mod(&paths, &app_data).unwrap();
    assert!(!save_dir.join("barlo_config.json").exists());
}
