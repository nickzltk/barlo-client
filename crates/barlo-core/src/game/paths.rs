//! Locating a Balatro installation, its mods directory and save directory on
//! Windows, macOS and Linux (native and Steam/Proton).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const STEAM_APP_ID: &str = "2379780";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Windows,
    MacOs,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Linux
        }
    }

    /// The Lovely injector files placed in the game directory on this platform.
    pub fn lovely_files(self) -> &'static [&'static str] {
        match self {
            Platform::Windows => &["winmm.dll"],
            Platform::MacOs => &["liblovely.dylib", "run_lovely_macos.sh"],
            Platform::Linux => &["liblovely.so", "run_lovely_linux.sh"],
        }
    }

    /// The pinned Lovely release asset for this platform.
    pub fn lovely_asset(self) -> LovelyAsset {
        match self {
            Platform::Windows => LovelyAsset {
                url: "https://github.com/ethangreen-dev/lovely-injector/releases/download/v0.10.0/lovely-x86_64-pc-windows-msvc.zip",
                sha256: "7f481f984ab8ee633c90ce18220c88a2da8f93ca86b6c3e3ff70a725c05807ab",
                bytes: 1_830_980,
                archive: ArchiveKind::Zip,
            },
            Platform::MacOs => {
                if cfg!(target_arch = "aarch64") {
                    LovelyAsset {
                        url: "https://github.com/ethangreen-dev/lovely-injector/releases/download/v0.10.0/lovely-aarch64-apple-darwin.tar.gz",
                        sha256: "77aeab72adb4e89a5ff6f4df17c4035236d047f46f7513092b042b1558302436",
                        bytes: 1_722_082,
                        archive: ArchiveKind::TarGz,
                    }
                } else {
                    LovelyAsset {
                        url: "https://github.com/ethangreen-dev/lovely-injector/releases/download/v0.10.0/lovely-x86_64-apple-darwin.tar.gz",
                        sha256: "0c9e08cac8837b500290a4106221da364ce3610bc0d4a927ba02d6c48e84cf5a",
                        bytes: 1_852_625,
                        archive: ArchiveKind::TarGz,
                    }
                }
            }
            Platform::Linux => LovelyAsset {
                url: "https://github.com/ethangreen-dev/lovely-injector/releases/download/v0.10.0/lovely-x86_64-unknown-linux-gnu.tar.gz",
                sha256: "436879f4951cbff9fb5075484bd924fb9ad028495b73c59b07c78f9da4b53675",
                bytes: 1_999_582,
                archive: ArchiveKind::TarGz,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    Zip,
    TarGz,
}

#[derive(Clone, Copy, Debug)]
pub struct LovelyAsset {
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
    pub archive: ArchiveKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GamePaths {
    pub game_dir: PathBuf,
    pub mods_dir: PathBuf,
    pub save_dir: PathBuf,
    pub platform: Platform,
    pub via_proton: bool,
}

impl GamePaths {
    /// The platform whose Lovely injector and Mods layout Balatro actually
    /// uses. A Linux Steam install running through Proton executes the Windows
    /// `Balatro.exe`, so it needs the Windows `winmm.dll` injector and
    /// `%APPDATA%/Balatro/Mods` — not the native Linux `liblovely.so` setup.
    pub fn lovely_platform(&self) -> Platform {
        if self.platform == Platform::Linux && self.via_proton {
            Platform::Windows
        } else {
            self.platform
        }
    }
}

/// Default per-user save directory for Balatro (without the game install).
pub fn default_save_dir(platform: Platform) -> PathBuf {
    match platform {
        Platform::Windows => dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Balatro"),
        Platform::MacOs => dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Balatro"),
        Platform::Linux => {
            // LÖVE stores saves under XDG data dir; Balatro's identity is
            // "Balatro" (native) and Steam/Proton redirects APPDATA into the prefix.
            if let Some(data) = dirs::data_dir() {
                let balatro = data.join("Balatro");
                if balatro.is_dir() {
                    return balatro;
                }
                let love_balatro = data.join("love").join("Balatro");
                if love_balatro.is_dir() {
                    return love_balatro;
                }
                let love = data.join("love");
                if love.join("Mods").is_dir() || love.join("save").is_dir() {
                    return love;
                }
                return balatro;
            }
            PathBuf::from(".")
        }
    }
}

/// The mods directory corresponding to a save directory (Lovely reads Mods
/// from the game's save directory on Windows/macOS and `love/Mods` on Linux).
pub fn mods_dir_for(save_dir: &Path, platform: Platform) -> PathBuf {
    match platform {
        Platform::Windows | Platform::MacOs => save_dir.join("Mods"),
        Platform::Linux => {
            if save_dir.file_name().and_then(|s| s.to_str()) == Some("Balatro")
                && save_dir
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    != Some("love")
            {
                // Native Linux save dir chosen as data/Balatro; Lovely looks in
                // data/love/Mods. Prefer the save dir's sibling love/Mods when
                // the game uses LÖVE's save root.
                let love_mods = save_dir
                    .parent()
                    .map(|p| p.join("love").join("Mods"))
                    .unwrap_or_else(|| save_dir.join("Mods"));
                if love_mods.exists() || !save_dir.join("Mods").exists() {
                    love_mods
                } else {
                    save_dir.join("Mods")
                }
            } else {
                save_dir.join("Mods")
            }
        }
    }
}

fn steam_roots(platform: Platform) -> Vec<PathBuf> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let mut roots = Vec::new();
    match platform {
        Platform::Windows => {
            for var in ["PROGRAMFILES(X86)", "PROGRAMFILES"] {
                if let Ok(dir) = std::env::var(var) {
                    roots.push(PathBuf::from(dir).join("Steam"));
                }
            }
            roots.push(PathBuf::from("C:\\Program Files (x86)\\Steam"));
            roots.push(PathBuf::from("C:\\Program Files\\Steam"));
        }
        Platform::MacOs => {
            roots.push(home.join("Library/Application Support/Steam"));
        }
        Platform::Linux => {
            roots.push(home.join(".steam/steam"));
            roots.push(home.join(".local/share/Steam"));
            roots.push(home.join(".steam/root"));
            roots.push(home.join(".var/app/com.valvesoftware.Steam/.steam/steam"));
            roots.push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));
        }
    }
    roots
}

/// Parse every `"path" "..."` entry from a Steam `libraryfolders.vdf` file.
pub fn parse_library_folders(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("\"path\"") {
            continue;
        }
        let mut parts = trimmed.split('"');
        // parts: ["", "path", " ", "/some/path", ""] — take the fourth field.
        let _ = parts.next();
        let _ = parts.next();
        if let Some(path) = parts.nth(1)
            && !path.is_empty()
        {
            out.push(PathBuf::from(path.replace("\\\\", "\\")));
        }
    }
    out
}

fn steam_libraries(platform: Platform) -> Vec<PathBuf> {
    let mut libs = Vec::new();
    for root in steam_roots(platform) {
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf) {
            for p in parse_library_folders(&text) {
                if !libs.contains(&p) {
                    libs.push(p);
                }
            }
        }
        if !libs.contains(&root) {
            libs.push(root);
        }
    }
    libs
}

fn find_game_in(root: &Path) -> Option<PathBuf> {
    let common = root.join("steamapps").join("common");
    let candidates = ["Balatro", "Balatro/Contents/Resources"];
    for c in candidates {
        let dir = common.join(c);
        if dir.is_dir()
            && (dir.join("Balatro.exe").is_file()
                || dir.join("Balatro").is_file()
                || dir.join("Balatro.app").is_dir())
        {
            return Some(common.join("Balatro"));
        }
    }
    let direct = root.join("Balatro");
    if direct.is_dir()
        && (direct.join("Balatro.exe").is_file()
            || direct.join("Balatro").is_file()
            || direct.join("Balatro.app").is_dir())
    {
        return Some(direct);
    }
    None
}

/// Detect the game directory from Steam libraries and common paths.
pub fn detect_game_dir(platform: Platform) -> Option<PathBuf> {
    for lib in steam_libraries(platform) {
        if let Some(dir) = find_game_in(&lib) {
            return Some(dir);
        }
    }
    None
}

/// Mods directory for a detected install, accounting for Proton running the
/// Windows build inside a Linux Steam prefix.
pub fn mods_dir_for_game(save_dir: &Path, platform: Platform, via_proton: bool) -> PathBuf {
    if platform == Platform::Linux && via_proton {
        save_dir.join("Mods")
    } else {
        mods_dir_for(save_dir, platform)
    }
}

/// Locate Steam/Proton save directories for the given platform, if any.
fn proton_save_dirs(platform: Platform) -> Vec<PathBuf> {
    if platform != Platform::Linux {
        return Vec::new();
    }
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let mut out = Vec::new();
    let mut steam_dirs = vec![
        home.join(".steam/steam"),
        home.join(".local/share/Steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/.steam/steam"),
    ];
    for root in steam_dirs.clone() {
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf) {
            for p in parse_library_folders(&text) {
                steam_dirs.push(p);
            }
        }
    }
    for root in steam_dirs {
        let p = root
            .join("steamapps")
            .join("compatdata")
            .join(STEAM_APP_ID)
            .join("pfx/drive_c/users/steamuser/AppData/Roaming/Balatro");
        if p.is_dir() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Detect full paths (game directory, mods directory, save directory).
/// `custom_game_dir` lets the onboarding wizard use a manually chosen folder.
pub fn detect_paths(custom_game_dir: Option<&Path>) -> Option<GamePaths> {
    let platform = Platform::current();
    let game_dir = match custom_game_dir {
        Some(p) if p.is_dir() => normalize_game_dir(p).unwrap_or_else(|| p.to_path_buf()),
        _ => detect_game_dir(platform)?,
    };
    let (save_dir, via_proton) = if platform == Platform::Linux {
        if let Some(p) = proton_save_dirs(platform).into_iter().next() {
            (p, true)
        } else {
            (default_save_dir(platform), false)
        }
    } else {
        (default_save_dir(platform), false)
    };
    let mods_dir = mods_dir_for_game(&save_dir, platform, via_proton);
    Some(GamePaths {
        game_dir,
        mods_dir,
        save_dir,
        platform,
        via_proton,
    })
}

/// Accept either the folder with Balatro.app or its inner macOS bundle path.
pub fn normalize_game_dir(p: &Path) -> Option<PathBuf> {
    if p.join("Balatro.exe").is_file()
        || p.join("Balatro").is_file()
        || p.join("Balatro.app").exists()
    {
        return Some(p.to_path_buf());
    }
    if p.file_name().and_then(|s| s.to_str()) == Some("Balatro.app") {
        return p.parent().map(Path::to_path_buf);
    }
    None
}

fn steam_root_from_game_dir(game_dir: &Path) -> Option<PathBuf> {
    game_dir.ancestors().find_map(|ancestor| {
        (ancestor.file_name().and_then(|s| s.to_str()) == Some("steamapps"))
            .then(|| ancestor.parent().map(Path::to_path_buf))
            .flatten()
    })
}

fn userdata_configs_in_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for root in roots {
        let userdata = root.join("userdata");
        let Ok(entries) = std::fs::read_dir(&userdata) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for user_dir in dirs {
            let config = user_dir.join("config").join("localconfig.vdf");
            if !config.is_file() {
                continue;
            }
            let key = config.canonicalize().unwrap_or_else(|_| config.clone());
            if seen.insert(key) {
                out.push(config);
            }
        }
    }
    out
}

/// Existing Steam `userdata/<id>/config/localconfig.vdf` files for this
/// platform's Steam install(s).
pub fn steam_userdata_configs(platform: Platform) -> Vec<PathBuf> {
    userdata_configs_in_roots(&steam_roots(platform))
}

/// Same as [`steam_userdata_configs`], also checking the Steam root inferred
/// from the detected game folder (a custom Steam install/library path).
pub fn steam_userdata_configs_for_game(paths: &GamePaths) -> Vec<PathBuf> {
    let mut roots = steam_roots(paths.platform);
    if let Some(root) = steam_root_from_game_dir(&paths.game_dir) {
        roots.insert(0, root);
    }
    userdata_configs_in_roots(&roots)
}

/// Windows/Proton launch option Lovely needs on Steam Deck/Proton.
pub fn proton_launch_option() -> &'static str {
    "WINEDLLOVERRIDES=\"winmm=n,b\" %command%"
}

/// macOS Lovely launch helper installed next to the game.
pub fn macos_lovely_script(game_dir: &Path) -> PathBuf {
    game_dir.join("run_lovely_macos.sh")
}
