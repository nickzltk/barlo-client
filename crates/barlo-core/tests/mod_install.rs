use std::io::Write;
use std::path::PathBuf;

use barlo_core::game::install::{
    extract_lovely_archive, install_mod_with_lovely, mod_health, uninstall_mod, write_mod_config,
};
use barlo_core::game::paths::{
    ArchiveKind, GamePaths, Platform, mods_dir_for, parse_library_folders,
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
fn install_backs_up_and_uninstall_restores() {
    let dir = tempfile::tempdir().unwrap();
    let game_dir = dir.path().join("Balatro");
    let save_dir = dir.path().join("save");
    let app_data = dir.path().join("appdata");
    std::fs::create_dir_all(&game_dir).unwrap();
    std::fs::create_dir_all(&save_dir).unwrap();
    // A pre-existing Lovely DLL must be backed up, not refused.
    std::fs::write(game_dir.join("winmm.dll"), b"OLD LOVELY v1").unwrap();
    let paths = test_paths(&game_dir, &save_dir);

    let report = install_mod_with_lovely(&paths, &app_data, &lovely_payload()).unwrap();
    assert_eq!(report.mod_version, "0.1.0");
    assert_eq!(report.lovely_version, "0.10.0");
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"NEW LOVELY WINMM v2"
    );
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll.barlo-backup")).unwrap(),
        b"OLD LOVELY v1"
    );
    let mod_dir = paths.mods_dir.join("barlo-client");
    for f in [
        "lovely.toml",
        "main.lua",
        "src/state.lua",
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
    assert!(health.issues.is_empty());

    // Changing one mod file makes health report drift.
    std::fs::write(mod_dir.join("main.lua"), b"-- tampered").unwrap();
    let health = mod_health(&paths, &app_data);
    assert!(!health.installed);
    assert!(!health.hash_match);

    // Uninstall removes exactly its files and restores the backup.
    write_mod_config(&save_dir, false, 400).unwrap();
    let changed = uninstall_mod(&paths, &app_data).unwrap();
    assert!(!changed.is_empty());
    assert_eq!(
        std::fs::read(game_dir.join("winmm.dll")).unwrap(),
        b"OLD LOVELY v1"
    );
    assert!(!game_dir.join("winmm.dll.barlo-backup").exists());
    assert!(!mod_dir.exists());
    assert!(!save_dir.join("barlo_config.json").exists());
    assert!(!app_data.join("barlo_mod_manifest.json").exists());
    assert!(!mod_health(&paths, &app_data).installed);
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
