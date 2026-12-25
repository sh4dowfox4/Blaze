use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::de::DeserializeOwned;
use stl_fetch::{HttpClient, sha1_bytes, write_atomic};
use sha2::{Digest, Sha256};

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
            write_atomic(&path, &data)?;
            anyhow::Ok(value)
        };
        match fresh.await {
            Ok(value) => Ok((value, false)),
            Err(error) => {
                let cached = std::fs::read(&path).map_err(|_| error)?;
                Ok((serde_json::from_slice(&cached)?, true))
            }
        }
    }

    /// Uses the cached copy if there is one, so no network is needed.
    pub async fn cached<T: DeserializeOwned>(&self, url: &str, name: &str) -> Result<T> {
        let path = self.path(name)?;
        if let Ok(data) = std::fs::read(&path)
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
            let digest = Sha256::digest(data);
            let actual: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            actual.eq_ignore_ascii_case(sha256)
        };
        let cached = std::fs::read(&path).ok().filter(|data| valid(data));
        let data = match cached {
            Some(data) => data,
            None => {
                let data = self.client.get_bytes(url).await?;
                if !valid(&data) {
                    bail!("SHA-256 mismatch for {url}");
                }
                write_atomic(&path, &data)?;
                data
            }
        };
        serde_json::from_slice(&data).with_context(|| format!("unexpected response from {url}"))
    }

    /// For documents with a known hash: the cache is valid while it matches.
    pub async fn pinned<T: DeserializeOwned>(
        &self,
        url: &str,
        name: &str,
        sha1: &str,
    ) -> Result<T> {
        let path = self.path(name)?;
        let cached = std::fs::read(&path).ok().filter(|d| sha1_bytes(d) == sha1);
        let data = match cached {
            Some(data) => data,
            None => {
                let data = self.client.get_bytes(url).await?;
                if sha1_bytes(&data) != sha1 {
                    bail!("SHA-1 mismatch for {url}");
                }
                write_atomic(&path, &data)?;
                data
            }
        };
        serde_json::from_slice(&data).with_context(|| format!("unexpected response from {url}"))
    }
}
