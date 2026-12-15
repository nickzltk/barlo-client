//! Small rotating local file logger (app data dir/logs/barlo-client.log).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const ROTATED_KEEP: usize = 3;

pub struct FileLogger {
    path: PathBuf,
    lock: Mutex<()>,
}

impl FileLogger {
    pub fn new(app_data_dir: &Path) -> std::io::Result<Self> {
        let dir = app_data_dir.join("logs");
        std::fs::create_dir_all(&dir)?;
        Ok(Self {
            path: dir.join("barlo-client.log"),
            lock: Mutex::new(()),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn log(&self, level: &str, message: &str) {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(meta) = std::fs::metadata(&self.path)
            && meta.len() > MAX_BYTES
        {
            self.rotate();
        }
        let line = format!("{} [{level}] {message}\n", timestamp());
        if let Ok(mut f) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = f.write_all(line.as_bytes());
        }
    }

    fn rotate(&self) {
        for i in (0..ROTATED_KEEP).rev() {
            let from = if i == 0 {
                self.path.clone()
            } else {
                self.path.with_extension(format!("log.{i}"))
            };
            let to = self.path.with_extension(format!("log.{}", i + 1));
            if from.exists() {
                let _ = std::fs::rename(from, to);
            }
        }
        let _ = File::create(&self.path);
    }

    /// Bundle the current log + rotations for an opt-in "report a problem".
    pub fn read_all(&self) -> String {
        let mut out = String::new();
        let mut paths = vec![self.path.clone()];
        for i in 1..=ROTATED_KEEP {
            paths.push(self.path.with_extension(format!("log.{i}")));
        }
        for p in paths {
            if let Ok(text) = std::fs::read_to_string(&p) {
                out.push_str(&format!("--- {} ---\n{}\n", p.display(), text));
            }
        }
        out
    }
}

fn timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // UTC HH:MM:SS for a compact local log line.
    let day = secs % 86400;
    format!(
        "{} {:02}:{:02}:{:02}Z",
        secs,
        day / 3600,
        (day % 3600) / 60,
        day % 60
    )
}
