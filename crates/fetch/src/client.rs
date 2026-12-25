use std::time::Duration;

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;

/// The one HTTP client shared by the whole launcher. Cloning is cheap.
#[derive(Clone)]
pub struct HttpClient(reqwest::Client);

impl HttpClient {
    /// `allow_http` exists only for tests against a local mock server.
    pub fn new(allow_http: bool) -> Result<Self> {
        let client = reqwest::Client::builder()
            .user_agent(concat!("stlauncher/", env!("CARGO_PKG_VERSION")))
            .https_only(!allow_http)
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(16)
            .tcp_nodelay(true)
            .build()?;
        Ok(Self(client))
    }

    pub fn inner(&self) -> &reqwest::Client {
        &self.0
    }

    pub async fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let response = self
            .0
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status());
        let body = async { response?.bytes().await }.await;
        Ok(body
            .with_context(|| format!("request failed: {url}"))?
            .to_vec())
    }

    pub async fn get_json<T: DeserializeOwned>(&self, url: &str) -> Result<T> {
        serde_json::from_slice(&self.get_bytes(url).await?)
            .with_context(|| format!("unexpected response from {url}"))
    }
}
