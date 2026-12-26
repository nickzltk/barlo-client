//! Steam launch-option editing for the Lovely console flag.
//!
//! Lovely's Windows injector (`winmm.dll`, also used under Proton) creates a
//! debug console unless `--disable-console` is present on Balatro's command
//! line. On every Steam platform that option lives in
//! `Steam/userdata/<id>/config/localconfig.vdf` under the app's `LaunchOptions`
//! string. We append/remove just that token, preserving the user's existing
//! options, and record the previous value in the mod manifest so uninstall can
//! restore it.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const DISABLE_CONSOLE_FLAG: &str = "--disable-console";

/// Whether any process with one of `names` is currently running.
fn process_running(names: &[&str]) -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        // Use the Toolhelp API directly instead of spawning a process
        // (`tasklist`) so polling never flashes a console window or pays
        // process-creation overhead once per poll.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snapshot == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut found = false;
            let mut ok = Process32FirstW(snapshot, &mut entry) != 0;
            while ok {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if names.iter().any(|name| exe.eq_ignore_ascii_case(name)) {
                    found = true;
                    break;
                }
                ok = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
            found
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        names.iter().any(|name| {
            std::process::Command::new("pgrep")
                .args(["-x", name])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    }
}

/// Whether the Steam client is currently running. Steam keeps
/// `localconfig.vdf` in memory and rewrites it on exit, so edits made while
/// Steam is running are lost unless they are re-applied after it closes.
pub fn steam_process_running() -> bool {
    #[cfg(target_os = "windows")]
    {
        process_running(&["steam.exe"])
    }
    #[cfg(target_os = "macos")]
    {
        process_running(&["steam_osx"])
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        process_running(&["steam"])
    }
}

/// Whether Balatro is currently running (including under Proton/Wine, where
/// the process is `Balatro.exe`).
pub fn balatro_process_running() -> bool {
    process_running(&["Balatro.exe", "Balatro"])
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamLaunchRecord {
    pub path: PathBuf,
    pub app_id: String,
    #[serde(default)]
    pub previous: Option<String>,
}

#[derive(Clone, Debug)]
struct Quoted {
    decoded: String,
    content_start: usize,
    content_end: usize,
    next: usize,
}

fn parse_quoted(line: &str, start: usize) -> Option<Quoted> {
    if !line.get(start..)?.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut escaped = false;
    for (rel, ch) in line[start + 1..].char_indices() {
        let abs = start + 1 + rel;
        if escaped {
            match ch {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                other => out.push(other),
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(Quoted {
                decoded: out,
                content_start: start + 1,
                content_end: abs,
                next: abs + 1,
            });
        } else {
            out.push(ch);
        }
    }
    None
}

fn encode_vdf_value(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn is_boundary(byte: Option<u8>) -> bool {
    byte.is_none_or(|b| b.is_ascii_whitespace())
}

fn find_flag(s: &str, flag: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let flag_bytes = flag.as_bytes();
    if flag_bytes.is_empty() || bytes.len() < flag_bytes.len() {
        return None;
    }
    let mut from = 0;
    while from + flag_bytes.len() <= bytes.len() {
        let pos = s[from..].find(flag)? + from;
        let before = pos.checked_sub(1).and_then(|i| bytes.get(i).copied());
        let after = bytes.get(pos + flag_bytes.len()).copied();
        if is_boundary(before) && is_boundary(after) {
            return Some(pos);
        }
        from = pos + 1;
    }
    None
}

pub fn add_flag(value: &str) -> String {
    if find_flag(value, DISABLE_CONSOLE_FLAG).is_some() {
        return value.to_string();
    }
    if value.trim().is_empty() {
        DISABLE_CONSOLE_FLAG.to_string()
    } else {
        format!("{} {}", value.trim_end(), DISABLE_CONSOLE_FLAG)
    }
}

pub fn remove_flag(value: &str) -> String {
    let mut out = value.to_string();
    while let Some(pos) = find_flag(&out, DISABLE_CONSOLE_FLAG) {
        let end = pos + DISABLE_CONSOLE_FLAG.len();
        let before = &out[..pos];
        let after = &out[end..];
        let mut next = String::new();
        if !before.is_empty() && before.ends_with(char::is_whitespace) {
            next.push_str(before.trim_end());
            next.push_str(after);
        } else if after.starts_with(char::is_whitespace) {
            next.push_str(before);
            next.push_str(after.trim_start());
        } else {
            next.push_str(before);
            next.push_str(after);
        }
        out = next;
    }
    out.trim().to_string()
}

#[derive(Clone, Debug)]
struct LineSpan<'a> {
    start: usize,
    end: usize,
    text: &'a str,
}

fn line_spans(text: &str) -> Vec<LineSpan<'_>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            out.push(LineSpan {
                start,
                end: i + 1,
                text: &text[start..=i],
            });
            start = i + 1;
        }
    }
    if start < text.len() {
        out.push(LineSpan {
            start,
            end: text.len(),
            text: &text[start..],
        });
    }
    out
}

fn line_without_eol(line: &str) -> (&str, &str) {
    if let Some(stripped) = line.strip_suffix("\r\n") {
        (stripped, "\r\n")
    } else if let Some(stripped) = line.strip_suffix('\n') {
        (stripped, "\n")
    } else {
        (line, "")
    }
}

fn target_path(app_id: &str) -> [&str; 5] {
    ["Software", "Valve", "Steam", "apps", app_id]
}

fn is_target_path(stack: &[String], app_id: &str) -> bool {
    let target = target_path(app_id);
    stack.len() >= target.len()
        && stack[stack.len() - target.len()..]
            .iter()
            .zip(target)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

#[derive(Clone, Debug)]
struct LaunchLocation {
    line_idx: usize,
    content_start: usize,
    content_end: usize,
    decoded: String,
}

#[derive(Clone, Debug)]
struct AppLocation {
    launch: Option<LaunchLocation>,
    close_line_idx: Option<usize>,
}

fn locate_app<'a>(lines: &[LineSpan<'a>], app_id: &str) -> Option<AppLocation> {
    let mut stack: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    let mut launch: Option<LaunchLocation> = None;
    let mut close_line_idx: Option<usize> = None;

    for (idx, line) in lines.iter().enumerate() {
        let (content, _) = line_without_eol(line.text);
        let trimmed = content.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('}') {
            if is_target_path(&stack, app_id) && close_line_idx.is_none() {
                close_line_idx = Some(idx);
            }
            stack.pop();
            pending = None;
            let _ = rest;
            continue;
        }
        if trimmed.starts_with('{') {
            if let Some(key) = pending.take() {
                stack.push(key);
            }
            continue;
        }
        if !trimmed.starts_with('"') {
            continue;
        }
        let key_pos = content.len() - trimmed.len();
        let Some(key) = parse_quoted(content, key_pos) else {
            continue;
        };
        let mut pos = key.next;
        while let Some(ch) = content[pos..].chars().next() {
            if !ch.is_ascii_whitespace() {
                break;
            }
            pos += ch.len_utf8();
        }
        let rest = &content[pos..];
        if rest.is_empty() {
            pending = Some(key.decoded);
            continue;
        }
        if rest.starts_with('{') {
            stack.push(key.decoded);
            continue;
        }
        if rest.starts_with('"') {
            let Some(value) = parse_quoted(content, pos) else {
                continue;
            };
            if is_target_path(&stack, app_id) && key.decoded.eq_ignore_ascii_case("LaunchOptions") {
                launch = Some(LaunchLocation {
                    line_idx: idx,
                    content_start: value.content_start,
                    content_end: value.content_end,
                    decoded: value.decoded,
                });
            }
        } else if rest.starts_with('}') {
            // A value line followed by a closing brace on the same line: rare
            // in Steam's pretty-printed VDF, but close the block if present.
            if is_target_path(&stack, app_id) && close_line_idx.is_none() {
                close_line_idx = Some(idx);
            }
            stack.pop();
        }
    }

    if close_line_idx.is_none() && is_target_path(&stack, app_id) {
        close_line_idx = Some(lines.len());
    }
    if launch.is_none() && close_line_idx.is_none() {
        None
    } else {
        Some(AppLocation {
            launch,
            close_line_idx,
        })
    }
}

fn set_launch_options_text(
    text: &str,
    app_id: &str,
    new_value: Option<&str>,
) -> Result<Option<(String, Option<String>)>, String> {
    let lines = line_spans(text);
    let Some(loc) = locate_app(&lines, app_id) else {
        return Ok(None);
    };
    let old = loc.launch.as_ref().map(|l| l.decoded.clone());
    let new_norm = new_value.map(str::to_string);

    if loc.launch.is_none() && new_norm.is_none() {
        return Ok(Some((text.to_string(), old)));
    }

    if let Some(existing) = &loc.launch {
        let line = &lines[existing.line_idx];
        let (content, _) = line_without_eol(line.text);
        let Some(new_val) = new_norm.as_deref() else {
            let mut out = String::with_capacity(text.len() - line.text.len());
            out.push_str(&text[..line.start]);
            out.push_str(&text[line.end..]);
            return Ok(Some((out, old)));
        };
        let new_content = format!(
            "{}{}{}",
            &content[..existing.content_start],
            encode_vdf_value(new_val),
            &content[existing.content_end..]
        );
        let new_line = if line.text.ends_with("\r\n") {
            format!("{new_content}\r\n")
        } else if line.text.ends_with('\n') {
            format!("{new_content}\n")
        } else {
            new_content
        };
        let mut out = String::with_capacity(text.len() + new_line.len());
        out.push_str(&text[..line.start]);
        out.push_str(&new_line);
        out.push_str(&text[line.end..]);
        return Ok(Some((out, old)));
    }

    // No LaunchOptions line yet: insert one just before the app block closes.
    let Some(close_idx) = loc.close_line_idx else {
        return Err(format!("Steam app block {app_id} has no closing brace"));
    };
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let insert_at = if close_idx < lines.len() {
        lines[close_idx].start
    } else {
        text.len()
    };
    let close_indent = if close_idx < lines.len() {
        let (content, _) = line_without_eol(lines[close_idx].text);
        let n = content.len() - content.trim_start().len();
        &content[..n]
    } else {
        ""
    };
    let new_val = new_norm.as_deref().unwrap_or("");
    let line = format!(
        "{close_indent}\t\"LaunchOptions\"\t\t\"{}\"{eol}",
        encode_vdf_value(new_val)
    );
    let mut out = String::with_capacity(text.len() + line.len());
    out.push_str(&text[..insert_at]);
    out.push_str(&line);
    out.push_str(&text[insert_at..]);
    Ok(Some((out, old)))
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension(format!("barlo-tmp-{}", std::process::id()));
    std::fs::write(&tmp, text.as_bytes()).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    if let Some(perms) = std::fs::metadata(path).ok().map(|m| m.permissions()) {
        let _ = std::fs::set_permissions(&tmp, perms);
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("replacing {}: {e}", path.display())
    })
}

/// Whether every Steam config already has the desired `--disable-console`
/// state. Missing configs count as "flag absent".
pub fn disable_console_matches(configs: &[PathBuf], app_id: &str, hidden: bool) -> bool {
    if configs.is_empty() {
        return !hidden;
    }
    for path in configs {
        let Ok(text) = std::fs::read_to_string(path) else {
            return false;
        };
        let old = match set_launch_options_text(&text, app_id, None) {
            Ok(Some((_, old))) => old,
            Ok(None) => None,
            Err(_) => return false,
        };
        let has = old
            .as_deref()
            .is_some_and(|value| find_flag(value, DISABLE_CONSOLE_FLAG).is_some());
        if has != hidden {
            return false;
        }
    }
    true
}

/// Apply the desired `--disable-console` state to every Steam config file,
/// preserving original values in `records`. Returns user-visible warnings for
/// files that could not be updated; individual failures do not abort the
/// others.
pub fn apply_disable_console(
    configs: &[PathBuf],
    app_id: &str,
    hidden: bool,
    records: &mut Vec<SteamLaunchRecord>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    if configs.is_empty() && hidden {
        warnings.push(
            "Could not find a Steam userdata config to add --disable-console; start Steam/Balatro once and toggle this setting again."
                .into(),
        );
        return warnings;
    }
    for path in configs {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                warnings.push(format!("reading Steam config {}: {e}", path.display()));
                continue;
            }
        };
        let old = match set_launch_options_text(&text, app_id, None) {
            Ok(Some((_, old))) => old,
            Ok(None) => {
                warnings.push(format!(
                    "Steam config {} has no Balatro launch-options entry; skipped.",
                    path.display()
                ));
                continue;
            }
            Err(e) => {
                warnings.push(e);
                continue;
            }
        };
        let old_value = old.clone().unwrap_or_default();
        let desired = if hidden {
            Some(add_flag(&old_value))
        } else {
            let cleaned = remove_flag(&old_value);
            if old.is_some() && !cleaned.is_empty() {
                Some(cleaned)
            } else {
                None
            }
        };
        if desired == old {
            continue;
        }
        let (new_text, _) = match set_launch_options_text(&text, app_id, desired.as_deref()) {
            Ok(Some(v)) => v,
            Ok(None) => continue,
            Err(e) => {
                warnings.push(e);
                continue;
            }
        };
        if let Err(e) = write_atomic(path, &new_text) {
            warnings.push(e);
            continue;
        }
        if let Some(record) = records
            .iter_mut()
            .find(|r| r.path == *path && r.app_id == app_id)
        {
            // Keep the first pre-Barlo value for uninstall.
            let _ = record;
        } else {
            records.push(SteamLaunchRecord {
                path: path.clone(),
                app_id: app_id.to_string(),
                previous: old,
            });
        }
    }
    warnings
}

/// Restore the exact LaunchOptions value recorded before Barlo touched it.
pub fn restore_disable_console(records: &[SteamLaunchRecord]) -> Result<Vec<PathBuf>, String> {
    let mut changed = Vec::new();
    for record in records {
        if !record.path.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&record.path)
            .map_err(|e| format!("reading {}: {e}", record.path.display()))?;
        let (new_text, old) =
            match set_launch_options_text(&text, &record.app_id, record.previous.as_deref())? {
                Some(v) => v,
                None => continue,
            };
        let desired = record.previous.clone();
        if old == desired {
            continue;
        }
        write_atomic(&record.path, &new_text)?;
        changed.push(record.path.clone());
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n\t\t\t\t\t\"2379780\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LastPlayed\"\t\t\"1\"\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"WINEDLLOVERRIDES=\\\"winmm=n,b\\\" %command%\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";

    #[test]
    fn flag_helpers_add_and_remove_without_touching_other_options() {
        let base = "WINEDLLOVERRIDES=\"winmm=n,b\" %command%";
        let with = add_flag(base);
        assert_eq!(with, format!("{base} --disable-console"));
        assert_eq!(add_flag(&with), with);
        assert_eq!(remove_flag(&with), base);
        assert_eq!(add_flag(""), "--disable-console");
        assert_eq!(remove_flag("--disable-console"), "");
        assert_eq!(remove_flag("--disable-console --foo"), "--foo");
        assert_eq!(remove_flag("--foo --disable-console --bar"), "--foo --bar");
        assert_eq!(
            remove_flag("--disable-console-other"),
            "--disable-console-other"
        );
    }

    #[test]
    fn updates_existing_launch_options_and_restores_previous() {
        let (updated, old) = set_launch_options_text(
            SAMPLE,
            "2379780",
            Some("WINEDLLOVERRIDES=\"winmm=n,b\" %command% --disable-console"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            old.as_deref(),
            Some("WINEDLLOVERRIDES=\"winmm=n,b\" %command%")
        );
        assert!(updated.contains(
            "LaunchOptions\"\t\t\"WINEDLLOVERRIDES=\\\"winmm=n,b\\\" %command% --disable-console\""
        ));
        let (restored, old2) = set_launch_options_text(&updated, "2379780", old.as_deref())
            .unwrap()
            .unwrap();
        assert_eq!(
            old2.as_deref(),
            Some("WINEDLLOVERRIDES=\"winmm=n,b\" %command% --disable-console")
        );
        assert_eq!(restored, SAMPLE);
    }

    #[test]
    fn inserts_missing_launch_line_and_removes_it_on_restore() {
        let no_line = SAMPLE.replace(
            "\t\t\t\t\t\t\"LaunchOptions\"\t\t\"WINEDLLOVERRIDES=\\\"winmm=n,b\\\" %command%\"\n",
            "",
        );
        let (inserted, old) =
            set_launch_options_text(&no_line, "2379780", Some("--disable-console"))
                .unwrap()
                .unwrap();
        assert_eq!(old, None);
        assert!(inserted.contains("\t\t\t\t\t\t\"LaunchOptions\"\t\t\"--disable-console\"\n"));
        let (removed, _) = set_launch_options_text(&inserted, "2379780", None)
            .unwrap()
            .unwrap();
        assert_eq!(removed, no_line);
    }

    #[test]
    fn matches_lowercase_steam_key_and_inserts_missing_launch_line() {
        let windows_sample = "\"UserLocalConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"steam\"\n\t\t\t{\n\t\t\t\t\"apps\"\n\t\t\t\t{\n\t\t\t\t\t\"2379780\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LastPlayed\"\t\t\"1\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";
        let (updated, old) =
            set_launch_options_text(windows_sample, "2379780", Some(DISABLE_CONSOLE_FLAG))
                .unwrap()
                .unwrap();
        assert_eq!(old, None);
        assert!(updated.contains("\"LaunchOptions\"\t\t\"--disable-console\""));
        let (restored, old2) = set_launch_options_text(&updated, "2379780", old.as_deref())
            .unwrap()
            .unwrap();
        assert_eq!(old2.as_deref(), Some(DISABLE_CONSOLE_FLAG));
        assert_eq!(restored, windows_sample);
    }

    #[test]
    fn detects_whether_launch_options_already_match() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("localconfig.vdf");
        std::fs::write(&config, SAMPLE).unwrap();
        let configs = std::slice::from_ref(&config);
        assert!(disable_console_matches(configs, "2379780", false));
        assert!(!disable_console_matches(configs, "2379780", true));
        let mut records = Vec::new();
        apply_disable_console(configs, "2379780", true, &mut records);
        assert!(disable_console_matches(configs, "2379780", true));
        assert!(!disable_console_matches(configs, "2379780", false));
        assert!(disable_console_matches(&[], "2379780", false));
        assert!(!disable_console_matches(&[], "2379780", true));
    }

    #[test]
    fn applies_to_file_and_restores() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("localconfig.vdf");
        std::fs::write(&config, SAMPLE).unwrap();
        let mut records = Vec::new();
        let warnings =
            apply_disable_console(std::slice::from_ref(&config), "2379780", true, &mut records);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(records.len(), 1);
        assert_eq!(
            records[0].previous.as_deref(),
            Some("WINEDLLOVERRIDES=\"winmm=n,b\" %command%")
        );
        let after = std::fs::read_to_string(&config).unwrap();
        assert!(after.contains("--disable-console"));
        // Idempotent second application keeps the original previous value.
        assert!(
            apply_disable_console(std::slice::from_ref(&config), "2379780", true, &mut records)
                .is_empty()
        );
        assert_eq!(records.len(), 1);
        assert!(restore_disable_console(&records).unwrap().contains(&config));
        assert_eq!(std::fs::read_to_string(&config).unwrap(), SAMPLE);
    }
}
