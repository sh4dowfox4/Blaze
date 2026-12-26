use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use crate::api::{self, MsTokens, SCOPE};
use crate::{AuthEndpoints, TokenStore};

/// Public client identifier used by the official Minecraft Java launcher.
/// This removes the need to register a separate Entra/Azure application.
const CLIENT_ID: &str = "00000000402b5328";

/// A signed-in account whose game ownership has been verified. Only this crate
/// can create one, so holding a `Session` is the proof needed to launch.
#[derive(Clone)]
pub struct Session {
    name: String,
    uuid: String,
    access_token: String,
    expires: Instant,
}

impl Session {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn uuid(&self) -> &str {
        &self.uuid
    }

    pub fn access_token(&self) -> &str {
        &self.access_token
    }

    fn fresh(&self) -> bool {
        self.expires > Instant::now() + Duration::from_secs(300)
    }
}

#[derive(Clone, Deserialize)]
pub struct DeviceCode {
    pub user_code: String,
    pub verification_uri: String,
    device_code: String,
    expires_in: u64,
    interval: u64,
}

pub struct Auth {
    client: Client,
    urls: AuthEndpoints,
    store: TokenStore,
    session: Option<Session>,
    /// Kept in memory too, for systems without a keyring.
    refresh_token: Option<String>,
}

impl Auth {
    pub fn new(client: Client, urls: AuthEndpoints, store: TokenStore) -> Self {
        Self {
            client,
            urls,
            store,
            session: None,
            refresh_token: None,
        }
    }


    /// The request that starts a device-code sign-in.
    pub async fn device_code(&self) -> Result<DeviceCode> {
        let form = [
            ("client_id", CLIENT_ID),
            ("scope", SCOPE),
            ("response_type", "device_code"),
        ];
        let response = self
            .client
            .post(&self.urls.device_code)
            .form(&form)
            .send()
            .await?;
        if !response.status().is_success() {
            bail!("Microsoft refused the sign-in request. Check the application ID.");
        }
        response
            .json()
            .await
            .context("unexpected device code response")
    }

    /// Waits until the user approves the code. Borrows nothing, so it can run
    /// without blocking other users of `Auth`; pass the result to `complete`.
    pub fn poll(&self, code: DeviceCode) -> impl Future<Output = Result<Tokens>> + Send + 'static {
        let (client, url) = (self.client.clone(), self.urls.token.clone());
        let id = CLIENT_ID.to_owned();
        async move {
            let deadline = Instant::now() + Duration::from_secs(code.expires_in);
            let mut interval = code.interval.max(1);
            while Instant::now() < deadline {
                tokio::time::sleep(Duration::from_secs(interval)).await;
                let form = [
                    ("client_id", id.as_str()),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("device_code", code.device_code.as_str()),
                ];
                let response = client.post(&url).form(&form).send().await?;
                if response.status().is_success() {
                    let tokens = response.json().await.context("unexpected token response")?;
                    return Ok(Tokens(tokens));
                }
                let error: Value = response.json().await.unwrap_or_default();
                match error["error"].as_str() {
                    Some("authorization_pending") => {}
                    Some("slow_down") => interval += 5,
                    Some("authorization_declined") => bail!("Sign-in was declined."),
                    _ => bail!("Sign-in failed or the code expired."),
                }
            }
            bail!("The sign-in code expired.")
        }
    }

    /// Finishes a sign-in. The returned warning is set if the token could not
    /// be saved to the keyring.
    pub async fn complete(&mut self, tokens: Tokens) -> Result<(Session, Option<String>)> {
        let ms = tokens.0;
        let (mc, profile) =
            api::minecraft_login(&self.client, &self.urls, &ms.access_token).await?;
        let session = Session {
            name: profile.name,
            uuid: profile.id,
            access_token: mc.access_token,
            expires: Instant::now() + Duration::from_secs(mc.expires_in),
        };
        self.refresh_token = Some(ms.refresh_token.clone());
        self.session = Some(session.clone());
        let warning = self.store.save(ms.refresh_token).await.err().map(|_| {
            "No system keyring is available: you will need to sign in again next time.".to_owned()
        });
        Ok((session, warning))
    }

    /// Returns a valid session, refreshing it if needed. `None` means the user
    /// has to sign in.
    pub async fn session(&mut self) -> Result<Option<Session>> {
        if let Some(session) = self.session.as_ref().filter(|s| s.fresh()) {
            return Ok(Some(session.clone()));
        }
        let token = match self.refresh_token.clone() {
            Some(token) => token,
            None => match self.store.load().await.unwrap_or(None) {
                Some(token) => token,
                None => return Ok(None),
            },
        };
        let form = [
            ("client_id", CLIENT_ID),
            ("grant_type", "refresh_token"),
            ("refresh_token", token.as_str()),
            ("scope", SCOPE),
        ];
        let response = self
            .client
            .post(&self.urls.token)
            .form(&form)
            .send()
            .await?;
        if matches!(
            response.status(),
            reqwest::StatusCode::BAD_REQUEST
                | reqwest::StatusCode::UNAUTHORIZED
                | reqwest::StatusCode::FORBIDDEN
        ) {
            let _ = self.sign_out().await;
            bail!("Your sign-in has expired. Please sign in again.");
        }
        let response = response
            .error_for_status()
            .context("token refresh failed")?;
        let tokens: MsTokens = response.json().await.context("unexpected token response")?;
        Ok(Some(self.complete(Tokens(tokens)).await?.0))
    }

    pub async fn sign_out(&mut self) -> Result<()> {
        self.session = None;
        self.refresh_token = None;
        self.store
            .clear()
            .await
            .context("could not remove stored credentials")
    }
}

/// Microsoft tokens; opaque outside this crate so they cannot be logged.
pub struct Tokens(MsTokens);
