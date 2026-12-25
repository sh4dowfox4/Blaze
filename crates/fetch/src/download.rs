use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{StreamExt, stream};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

use crate::{FileIndex, HttpClient, hash::hex};

const RETRIES: u32 = 3;

/// One managed file: where it comes from, where it goes, how to check it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub url: String,
    pub dest: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    #[serde(default)]
    pub executable: bool,
}

/// Counters read by the UI while a download runs.
#[derive(Default, Debug)]
pub struct Progress {
    pub files_total: AtomicU64,
    pub files_done: AtomicU64,
    pub bytes_total: AtomicU64,
    pub bytes_done: AtomicU64,
}

#[derive(Clone)]
pub struct Downloader {
    pub client: HttpClient,
    pub concurrency: usize,
}

impl Downloader {
    /// Makes every item present and valid. Returns how many were downloaded.
    pub async fn ensure(
        &self,
        items: Vec<Item>,
        index: Arc<FileIndex>,
        rehash: bool,
        progress: Arc<Progress>,
        cancel: CancellationToken,
    ) -> Result<usize> {
        // Verification is disk and CPU bound, so it runs on the rayon pool.
        let checker = index.clone();
        let stop = cancel.clone();
        let missing: Vec<Item> = tokio::task::spawn_blocking(move || {
            let mut seen = HashSet::new();
            let unique: Vec<Item> = items
                .into_iter()
                .filter(|i| seen.insert(i.dest.clone()))
                .collect();
            unique
                .into_par_iter()
                .filter(|i| {
                    if stop.is_cancelled() {
                        return false;
                    }
                    let ok = checker.verify(&i.dest, i.sha1.as_deref(), i.size, rehash);
                    if ok {
                        set_executable(i);
                    }
                    !ok
                })
                .collect()
        })
        .await?;
        if cancel.is_cancelled() {
            bail!("cancelled");
        }

        let count = missing.len();
        progress.files_total.store(count as u64, Ordering::Relaxed);
        let bytes = missing.iter().filter_map(|i| i.size).sum();
        progress.bytes_total.store(bytes, Ordering::Relaxed);

        let mut downloads = stream::iter(missing)
            .map(|item| {
                let (index, progress) = (index.clone(), progress.clone());
                async move {
                    let sha1 = self.fetch_with_retry(&item, &progress).await?;
                    set_executable(&item);
                    index.record(&item.dest, sha1);
                    progress.files_done.fetch_add(1, Ordering::Relaxed);
                    anyhow::Ok(())
                }
            })
            .buffer_unordered(self.concurrency.clamp(4, 64));

        loop {
            tokio::select! {
                _ = cancel.cancelled() => bail!("cancelled"),
                next = downloads.next() => match next {
                    Some(result) => result?,
                    None => return Ok(count),
                }
            }
        }
    }

    async fn fetch_with_retry(&self, item: &Item, progress: &Progress) -> Result<String> {
        let mut last = anyhow!("no attempt made");
        for attempt in 0..=RETRIES {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(250 << attempt)).await;
            }
            let mut received = 0;
            match self.fetch_once(item, progress, &mut received).await {
                Ok(sha1) => return Ok(sha1),
                Err(e) => {
                    progress.bytes_done.fetch_sub(received, Ordering::Relaxed);
                    last = e;
                }
            }
        }
        Err(last.context(format!("download failed: {}", item.url)))
    }

    /// Streams into `<dest>.part`, verifies, then renames into place.
    async fn fetch_once(
        &self,
        item: &Item,
        progress: &Progress,
        received: &mut u64,
    ) -> Result<String> {
        let parent = item.dest.parent().context("destination has no parent")?;
        tokio::fs::create_dir_all(parent).await?;
        let part = part_path(&item.dest);
        let response = self
            .client
            .inner()
            .get(&item.url)
            .send()
            .await?
            .error_for_status()?;
        let mut body = response.bytes_stream();
        let mut file = tokio::fs::File::create(&part).await?;
        let mut hasher = Sha1::new();
        while let Some(chunk) = body.next().await {
            let chunk = chunk?;
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
            *received += chunk.len() as u64;
            progress
                .bytes_done
                .fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        file.flush().await?;
        drop(file);

        let sha1 = hex(&hasher.finalize());
        let wrong_size = item.size.is_some_and(|s| s != *received);
        let wrong_hash = item.sha1.as_ref().is_some_and(|s| *s != sha1);
        if wrong_size || wrong_hash {
            let _ = tokio::fs::remove_file(&part).await;
            bail!("size or SHA-1 mismatch");
        }
        tokio::fs::rename(&part, &item.dest).await?;
        Ok(sha1)
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".part");
    name.into()
}

#[cfg(unix)]
fn set_executable(item: &Item) {
    use std::os::unix::fs::PermissionsExt;
    if item.executable {
        let _ = std::fs::set_permissions(&item.dest, std::fs::Permissions::from_mode(0o755));
    }
}

#[cfg(not(unix))]
fn set_executable(_: &Item) {}
