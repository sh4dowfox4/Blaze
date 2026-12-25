//! Appends to `logs/launcher.log`. Callers never pass tokens.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) struct Logger(Option<Mutex<File>>);

impl Logger {
    pub fn open(dir: &Path) -> Self {
        let path = dir.join("launcher.log");
        let _ = fs::create_dir_all(dir);
        if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
            let _ = fs::rename(&path, dir.join("launcher.old.log"));
        }
        let file = OpenOptions::new().create(true).append(true).open(path);
        Self(file.ok().map(Mutex::new))
    }

    pub fn log(&self, message: &str) {
        let Some(file) = &self.0 else { return };
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let _ = writeln!(file.lock().unwrap(), "{time} {message}");
    }
}
