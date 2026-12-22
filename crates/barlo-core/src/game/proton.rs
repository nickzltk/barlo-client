//! Proton/Wine helper for the Linux Steam build of Balatro.
//!
//! On Proton the Windows `winmm.dll` Lovely injector only loads when Wine is
//! told to prefer the native DLL over its builtin one. Instead of asking the
//! user to add a Steam launch option, we write the equivalent override into
//! Balatro's own Proton prefix (`user.reg`) and record enough to restore it on
//! uninstall.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// `Software\\Wine\\DllOverrides` header prefix as it appears in `user.reg`
/// (the file itself uses doubled backslashes).
const SECTION_PREFIX: &str = r"[Software\\Wine\\DllOverrides]";
const WINMM_LINE: &str = "\"winmm\"=\"native,builtin\"\n";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProtonOverrideRecord {
    /// `user.reg` path that was modified.
    pub path: PathBuf,
    /// Previous `winmm` override value, if one existed before Barlo.
    pub previous: Option<String>,
    /// Whether the `DllOverrides` section already existed.
    pub section_existed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProtonOverrideOutcome {
    /// Barlo added/changed the override; the record can restore it.
    Applied(ProtonOverrideRecord),
    /// A suitable native-first `winmm` override was already present.
    AlreadyPresent,
    /// No Proton prefix/user.reg was found beside the save directory.
    NoPrefix,
}

/// Find the Wine/Proton prefix (`pfx`) that contains `save_dir`.
pub fn proton_prefix_from_save_dir(save_dir: &Path) -> Option<PathBuf> {
    for ancestor in save_dir.ancestors() {
        if ancestor.join("drive_c").is_dir() && ancestor.join("user.reg").is_file() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

fn winmm_value(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("\"winmm\"=") {
        return None;
    }
    let rest = trimmed["\"winmm\"=".len()..].trim();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn is_native_first(value: &str) -> bool {
    value
        .split(',')
        .map(str::trim)
        .next()
        .is_some_and(|first| first.eq_ignore_ascii_case("native"))
}

fn find_section(lines: &[String]) -> Option<(usize, usize)> {
    let start = lines
        .iter()
        .position(|l| l.trim_start().starts_with(SECTION_PREFIX))?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map(|i| start + 1 + i)
        .unwrap_or(lines.len());
    Some((start, end))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn write_reg_atomic(path: &Path, lines: &[String]) -> Result<()> {
    let perms = std::fs::metadata(path).ok().map(|m| m.permissions());
    let tmp = path.with_extension("reg.barlo-tmp");
    std::fs::write(&tmp, lines.concat())?;
    if let Some(perms) = perms {
        let _ = std::fs::set_permissions(&tmp, perms);
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Ensure `"winmm"="native,builtin"` is set in `prefix/user.reg`.
pub fn ensure_winmm_override(prefix: &Path) -> Result<ProtonOverrideOutcome> {
    let reg = prefix.join("user.reg");
    if !reg.is_file() {
        return Ok(ProtonOverrideOutcome::NoPrefix);
    }
    let text = std::fs::read_to_string(&reg)?;
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();

    if let Some((start, end)) = find_section(&lines) {
        if let Some(idx) = (start + 1..end).find(|&i| winmm_value(&lines[i]).is_some()) {
            let previous = winmm_value(&lines[idx]).unwrap_or_default();
            if is_native_first(&previous) {
                return Ok(ProtonOverrideOutcome::AlreadyPresent);
            }
            lines[idx] = WINMM_LINE.to_string();
            write_reg_atomic(&reg, &lines)?;
            return Ok(ProtonOverrideOutcome::Applied(ProtonOverrideRecord {
                path: reg,
                previous: Some(previous),
                section_existed: true,
            }));
        }
        let mut insert_at = start + 1;
        if insert_at < end && lines[insert_at].trim_start().starts_with("#time=") {
            insert_at += 1;
        }
        lines.insert(insert_at, WINMM_LINE.to_string());
        write_reg_atomic(&reg, &lines)?;
        return Ok(ProtonOverrideOutcome::Applied(ProtonOverrideRecord {
            path: reg,
            previous: None,
            section_existed: true,
        }));
    }

    // No DllOverrides section yet: append one.
    if let Some(last) = lines.last_mut()
        && !last.ends_with('\n')
    {
        last.push('\n');
    }
    if !lines.is_empty() && lines.last().is_some_and(|l| !l.trim().is_empty()) {
        lines.push("\n".to_string());
    }
    lines.push(format!("{SECTION_PREFIX} {}\n", now_secs()));
    lines.push(WINMM_LINE.to_string());
    write_reg_atomic(&reg, &lines)?;
    Ok(ProtonOverrideOutcome::Applied(ProtonOverrideRecord {
        path: reg,
        previous: None,
        section_existed: false,
    }))
}

/// Undo [`ensure_winmm_override`] using the manifest record.
pub fn restore_winmm_override(record: &ProtonOverrideRecord) -> Result<bool> {
    let text = match std::fs::read_to_string(&record.path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(Error::Io(e)),
    };
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let Some((start, end)) = find_section(&lines) else {
        return Ok(false);
    };
    let Some(idx) = (start + 1..end).find(|&i| winmm_value(&lines[i]).is_some()) else {
        return Ok(false);
    };
    match &record.previous {
        Some(previous) => {
            lines[idx] = format!("\"winmm\"=\"{previous}\"\n");
        }
        None => {
            lines.remove(idx);
            if !record.section_existed
                && let Some((s, e)) = find_section(&lines)
            {
                let has_values = lines[s + 1..e].iter().any(|l| {
                    let t = l.trim();
                    !t.is_empty() && !t.starts_with('#')
                });
                if !has_values {
                    lines.drain(s..e);
                }
            }
        }
    }
    write_reg_atomic(&record.path, &lines)?;
    Ok(true)
}
