use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, anyhow};
use serde::{Serialize, de::DeserializeOwned};

static TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Writes through a temporary file and renames it over the target.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let parent = path.parent().context("path has no parent")?;
    fs::create_dir_all(parent)?;
    let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".tmp-{}-{id}", std::process::id()));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.with_context(|| format!("cannot write {}", path.display()))
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    write_atomic(path, &serde_json::to_vec(value)?)
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let data = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("invalid JSON in {}", path.display()))
}

/// Async counterpart of [`read_json`]: file I/O happens on tokio's blocking pool
/// instead of stalling the async worker thread.
pub async fn read_json_async<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let data = tokio::fs::read(path)
        .await
        .with_context(|| format!("cannot read {}", path.display()))?;
    serde_json::from_slice(&data).with_context(|| format!("invalid JSON in {}", path.display()))
}

/// Async counterpart of [`write_atomic`]. Takes ownership of `data` so it can be
/// written on the blocking pool without an extra copy.
pub async fn write_atomic_async(path: &Path, data: Vec<u8>) -> Result<()> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || write_atomic(&path, &data))
        .await
        .map_err(|error| anyhow!("filesystem task failed: {error}"))?
}

/// Serializes `value` and writes it atomically without blocking the async thread.
pub async fn write_json_async<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let data = serde_json::to_vec(value)?;
    write_atomic_async(path, data).await
}
