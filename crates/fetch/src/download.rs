use std::collections::HashSet;
use std::fmt::Write as _;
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

use crate::{FileIndex, HttpClient, hash::hex_encode};

const RETRIES: u32 = 3;

/// One managed file: where it comes from, where it goes, how to check it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub url: String,
    #[serde(default)]
    pub fallback_urls: Vec<String>,
    pub dest: PathBuf,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    #[serde(default)]
    pub executable: bool,
}

impl Item {
    /// Creates an [`Item`] with no fallback URLs.
    pub fn new(
        url: String,
        dest: PathBuf,
        sha1: Option<String>,
        size: Option<u64>,
        executable: bool,
    ) -> Self {
        Self {
            url,
            fallback_urls: Vec::new(),
            dest,
            sha1,
            size,
            executable,
        }
    }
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
        // Avoid write-lock contention by collecting newly verified hashes and
        // inserting them in one batch after the parallel scan completes.
        let checker = index.clone();
        let stop = cancel.clone();
        let missing: Vec<Item> = tokio::task::spawn_blocking(move || {
            let mut seen = HashSet::with_capacity(items.len());
            let mut unique = Vec::with_capacity(items.len());
            unique.extend(items.into_iter().filter(|i| seen.insert(i.dest.clone())));
            drop(seen);
            let outcomes: Vec<(Option<Item>, Option<(PathBuf, String)>)> = unique
                .into_par_iter()
                .map(|i| {
                    if stop.is_cancelled() {
                        return (None, None);
                    }
                    let (ok, newly_verified) = checker.verify_without_recording(
                        &i.dest,
                        i.sha1.as_deref(),
                        i.size,
                        rehash,
                    );
                    if ok {
                        set_executable(&i);
                        let record = newly_verified.map(|hash| (i.dest, hash));
                        (None, record)
                    } else {
                        (Some(i), None)
                    }
                })
                .collect();
            let outcome_count = outcomes.len();
            let mut missing = Vec::with_capacity(outcome_count);
            let mut newly_verified = Vec::with_capacity(outcome_count);
            for (miss, rec) in outcomes {
                if let Some(item) = miss {
                    missing.push(item);
                }
                if let Some(entry) = rec {
                    newly_verified.push(entry);
                }
            }
            checker.record_batch(newly_verified);
            missing
        })
        .await?;
        if cancel.is_cancelled() {
            bail!("cancelled");
        }

        let count = missing.len();
        progress.files_total.store(count as u64, Ordering::Relaxed);
        if count == 0 {
            progress.bytes_total.store(0, Ordering::Relaxed);
            return Ok(0);
        }
        let bytes = missing.iter().filter_map(|i| i.size).sum();
        progress.bytes_total.store(bytes, Ordering::Relaxed);

        let max_in_flight = self.concurrency.clamp(1, 64);
        let mut downloads = stream::iter(missing)
            .map(|item| {
                let (index, progress, cancel) = (index.clone(), progress.clone(), cancel.clone());
                async move {
                    let sha1 = self.fetch_with_retry(&item, &progress, &cancel).await?;
                    set_executable(&item);
                    index.record(&item.dest, sha1);
                    progress.files_done.fetch_add(1, Ordering::Relaxed);
                    anyhow::Ok(())
                }
            })
            .buffer_unordered(max_in_flight);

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

    async fn fetch_with_retry(
        &self,
        item: &Item,
        progress: &Progress,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let mut last = anyhow!("no attempt made");
        let part = PartGuard(part_path(&item.dest));
        let mut urls: Vec<&str> = Vec::with_capacity(1 + item.fallback_urls.len());
        urls.push(item.url.as_str());
        for fallback in &item.fallback_urls {
            if !fallback.is_empty() && !urls.contains(&fallback.as_str()) {
                urls.push(fallback.as_str());
            }
        }

        for url in urls {
            let mut next_delay: Option<Duration> = None;
            for attempt in 0..=RETRIES {
                if cancel.is_cancelled() {
                    bail!("cancelled");
                }
                if attempt > 0 {
                    let sleep_for = next_delay
                        .take()
                        .unwrap_or_else(|| Duration::from_millis(250 << attempt));
                    tokio::select! {
                        _ = cancel.cancelled() => bail!("cancelled"),
                        _ = tokio::time::sleep(sleep_for) => {}
                    }
                }
                let mut received = 0;
                let mut added_total = 0;
                match self
                    .fetch_once(
                        item,
                        url,
                        progress,
                        &part.0,
                        &mut received,
                        &mut added_total,
                        cancel,
                    )
                    .await
                {
                    Ok(sha1) => return Ok(sha1),
                    Err(AttemptError { error, retry_after }) => {
                        progress.bytes_done.fetch_sub(received, Ordering::Relaxed);
                        if added_total > 0 {
                            progress
                                .bytes_total
                                .fetch_sub(added_total, Ordering::Relaxed);
                        }
                        if cancel.is_cancelled() {
                            bail!("cancelled");
                        }
                        if !should_retry(&error) {
                            last = error.context(format!("download failed: {url}"));
                            break;
                        }
                        next_delay = retry_after;
                        last = error.context(format!("download failed: {url}"));
                    }
                }
            }
        }
        Err(last)
    }

    /// Streams into `<dest>.part`, verifies, then renames into place.
    #[allow(clippy::too_many_arguments)]
    async fn fetch_once(
        &self,
        item: &Item,
        url: &str,
        progress: &Progress,
        part: &Path,
        received: &mut u64,
        added_total: &mut u64,
        cancel: &CancellationToken,
    ) -> std::result::Result<String, AttemptError> {
        let parent = item
            .dest
            .parent()
            .context("destination has no parent")
            .map_err(AttemptError::plain)?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| AttemptError::plain(e.into()))?;
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(AttemptError::plain(anyhow!("cancelled"))),
            res = self.client.inner().get(url).send() => res.map_err(|e| AttemptError::plain(e.into()))?,
        };
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry_after = parse_retry_after(response.headers());
            let err = response.error_for_status().unwrap_err();
            return Err(AttemptError {
                error: err.into(),
                retry_after,
            });
        }
        let response = response
            .error_for_status()
            .map_err(|e| AttemptError::plain(e.into()))?;
        if item.size.is_none()
            && let Some(content_len) = response.content_length()
        {
            progress
                .bytes_total
                .fetch_add(content_len, Ordering::Relaxed);
            *added_total = content_len;
        }
        let mut body = response.bytes_stream();
        let mut file = tokio::fs::File::create(&part)
            .await
            .map_err(|e| AttemptError::plain(e.into()))?;
        let mut hasher = Sha1::new();
        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => return Err(AttemptError::plain(anyhow!("cancelled"))),
                chunk = body.next() => chunk,
            };
            let Some(chunk) = next else {
                break;
            };
            let chunk = chunk.map_err(|e| AttemptError::plain(e.into()))?;
            hasher.update(&chunk);
            file.write_all(&chunk)
                .await
                .map_err(|e| AttemptError::plain(e.into()))?;
            *received += chunk.len() as u64;
            progress
                .bytes_done
                .fetch_add(chunk.len() as u64, Ordering::Relaxed);
        }
        file.flush()
            .await
            .map_err(|e| AttemptError::plain(e.into()))?;
        drop(file);

        let sha1 = hex_encode(&hasher.finalize());
        let wrong_size = item.size.is_some_and(|s| s != *received);
        let wrong_hash = item
            .sha1
            .as_ref()
            .is_some_and(|s| !s.eq_ignore_ascii_case(&sha1));
        if wrong_size || wrong_hash {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(AttemptError::plain(anyhow!("size or SHA-1 mismatch")));
        }
        tokio::fs::rename(part, &item.dest)
            .await
            .map_err(|e| AttemptError::plain(e.into()))?;
        Ok(sha1)
    }
}

struct AttemptError {
    error: anyhow::Error,
    retry_after: Option<Duration>,
}

impl AttemptError {
    fn plain(error: anyhow::Error) -> Self {
        Self {
            error,
            retry_after: None,
        }
    }
}

/// Parses an HTTP `Retry-After` header (integer seconds), clamped to `1..=15` seconds.
pub fn parse_retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let raw = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim();
    let secs: u64 = raw.parse().ok()?;
    Some(Duration::from_secs(secs.clamp(1, 15)))
}

static PART_ID: AtomicU64 = AtomicU64::new(0);
struct PartGuard(PathBuf);

impl Drop for PartGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let id = PART_ID.fetch_add(1, Ordering::Relaxed);

    let mut name = dest.as_os_str().to_owned();
    let mut suffix = String::with_capacity(32);
    let _ = write!(suffix, ".{}.{}.part", std::process::id(), id);
    name.push(suffix);

    name.into()
}

fn should_retry(error: &anyhow::Error) -> bool {
    let Some(request_error) = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<reqwest::Error>())
    else {
        // Local validation errors (for example a checksum mismatch) are
        // retried as a fresh download attempt.
        return true;
    };

    // A body read can fail after the server has already returned HTTP 200.
    // In that case `status()` may still be present, so successful response
    // statuses must remain retryable when reading the body failed.
    if request_error.is_timeout() || request_error.is_connect() || request_error.is_body() {
        return true;
    }

    // These errors are caused by the request itself and will not improve
    // when the same request is sent again.
    if request_error.is_builder() || request_error.is_redirect() {
        return false;
    }

    match request_error.status() {
        Some(status) if status.is_success() => true,
        Some(status) => {
            status == reqwest::StatusCode::TOO_MANY_REQUESTS
                || status == reqwest::StatusCode::REQUEST_TIMEOUT
                || status.is_server_error()
        }
        // No HTTP response generally means a transient protocol or transport
        // failure. Let the bounded retry loop make another attempt.
        None => true,
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};

    #[test]
    fn parses_and_clamps_retry_after_header() {
        let mut headers = HeaderMap::new();
        assert_eq!(parse_retry_after(&headers), None);

        headers.insert(RETRY_AFTER, HeaderValue::from_static("3"));
        assert_eq!(parse_retry_after(&headers), Some(Duration::from_secs(3)));

        headers.insert(RETRY_AFTER, HeaderValue::from_static("0"));
        assert_eq!(parse_retry_after(&headers), Some(Duration::from_secs(1)));

        headers.insert(RETRY_AFTER, HeaderValue::from_static("120"));
        assert_eq!(parse_retry_after(&headers), Some(Duration::from_secs(15)));

        headers.insert(RETRY_AFTER, HeaderValue::from_static("not-a-number"));
        assert_eq!(parse_retry_after(&headers), None);
    }

    #[test]
    fn item_deserializes_without_fallback_urls() {
        let raw =
            r#"{"url":"https://a.example/x.jar","dest":"/tmp/x.jar","sha1":null,"size":null}"#;
        let item: Item = serde_json::from_str(raw).expect("deserialize");
        assert!(item.fallback_urls.is_empty());
        assert!(!item.executable);
    }
}
