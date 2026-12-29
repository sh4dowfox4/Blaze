use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use stl_fetch::{HttpClient, hex_encode, sha1_bytes, write_atomic_async};

/// Metadata documents kept under `meta/`.
#[derive(Clone)]
pub struct MetaCache {
    pub client: HttpClient,
    pub dir: PathBuf,
}

impl MetaCache {
    fn path(&self, name: &str) -> Result<PathBuf> {
        stl_fetch::safe_join(&self.dir, name)
    }

    /// For documents that change upstream: ask the network first and fall back
    /// to the cached copy. The flag is true when the copy is from the cache.
    pub async fn latest<T: DeserializeOwned>(&self, url: &str, name: &str) -> Result<(T, bool)> {
        let path = self.path(name)?;
        let fresh = async {
            let data = self.client.get_bytes(url).await?;
            let value = serde_json::from_slice(&data)
                .with_context(|| format!("unexpected response from {url}"))?;
            write_atomic_async(&path, data).await?;
            anyhow::Ok(value)
        };
        match fresh.await {
            Ok(value) => Ok((value, false)),
            Err(error) => {
                let cached = tokio::fs::read(&path).await.map_err(|_| error)?;
                Ok((serde_json::from_slice(&cached)?, true))
            }
        }
    }

    /// Uses the cached copy if there is one, so no network is needed.
    pub async fn cached<T: DeserializeOwned>(&self, url: &str, name: &str) -> Result<T> {
        let path = self.path(name)?;
        if let Ok(data) = tokio::fs::read(&path).await
            && let Ok(value) = serde_json::from_slice(&data)
        {
            return Ok(value);
        }
        Ok(self.latest(url, name).await?.0)
    }

    /// For component documents pinned by Prism metadata's SHA-256 checksum.
    pub async fn pinned_sha256<T: DeserializeOwned>(
        &self,
        url: &str,
        name: &str,
        sha256: &str,
    ) -> Result<T> {
        let path = self.path(name)?;
        let valid = |data: &[u8]| {
            let actual = hex_encode(&Sha256::digest(data));
            actual.eq_ignore_ascii_case(sha256)
        };
        let cached = tokio::fs::read(&path).await.ok().filter(|data| valid(data));
        let (data, needs_write) = match cached {
            Some(data) => (data, false),
            None => {
                let data = self.client.get_bytes(url).await?;
                if !valid(&data) {
                    bail!("SHA-256 mismatch for {url}");
                }
                (data, true)
            }
        };
        let value = serde_json::from_slice(&data)
            .with_context(|| format!("unexpected response from {url}"))?;
        if needs_write {
            write_atomic_async(&path, data).await?;
        }
        Ok(value)
    }

    /// For documents with a known hash: the cache is valid while it matches.
    pub async fn pinned<T: DeserializeOwned>(
        &self,
        url: &str,
        name: &str,
        sha1: &str,
    ) -> Result<T> {
        let path = self.path(name)?;
        let cached = tokio::fs::read(&path)
            .await
            .ok()
            .filter(|d| sha1_bytes(d) == sha1);
        let (data, needs_write) = match cached {
            Some(data) => (data, false),
            None => {
                let data = self.client.get_bytes(url).await?;
                if sha1_bytes(&data) != sha1 {
                    bail!("SHA-1 mismatch for {url}");
                }
                (data, true)
            }
        };
        let value = serde_json::from_slice(&data)
            .with_context(|| format!("unexpected response from {url}"))?;
        if needs_write {
            write_atomic_async(&path, data).await?;
        }
        Ok(value)
    }
}
