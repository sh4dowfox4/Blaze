//! One function per request of the sign-in chain. Error messages carry status
//! codes and documented error names only, never response bodies with tokens.

use anyhow::{Context, Result, anyhow, bail};
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::AuthEndpoints;

pub(crate) const SCOPE: &str = "XboxLive.signin offline_access";

#[derive(Deserialize)]
pub(crate) struct MsTokens {
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct XboxToken {
    token: String,
    display_claims: Value,
}

#[derive(Deserialize)]
pub(crate) struct McToken {
    pub access_token: String,
    pub expires_in: u64,
}

#[derive(Deserialize)]
pub(crate) struct Profile {
    pub id: String,
    pub name: String,
}

async fn send<T: DeserializeOwned>(step: &str, request: RequestBuilder) -> Result<T> {
    let response = request
        .send()
        .await
        .with_context(|| format!("{step}: network error"))?;
    let status = response.status();
    if !status.is_success() {
        bail!("{step} failed (HTTP {})", status.as_u16());
    }
    response
        .json()
        .await
        .map_err(|_| anyhow!("{step}: unexpected response"))
}

async fn xsts(client: &Client, url: &str, xbox_token: &str) -> Result<XboxToken> {
    let body = json!({
        "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbox_token] },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT"
    });
    let response = client.post(url).json(&body).send().await?;
    if response.status() == StatusCode::UNAUTHORIZED {
        let value: Value = response.json().await.unwrap_or_default();
        bail!(match value["XErr"].as_u64() {
            Some(2148916233) =>
                "This Microsoft account has no Xbox profile. Create one at xbox.com.",
            Some(2148916235) => "Xbox Live is not available in this account's region.",
            Some(2148916238) =>
                "This is a child account. An adult must add it to a Microsoft family.",
            _ => "Xbox refused the sign-in.",
        });
    }
    let response = response
        .error_for_status()
        .context("Xbox authorization failed")?;
    response
        .json()
        .await
        .map_err(|_| anyhow!("Xbox authorization: unexpected response"))
}

/// Exchanges a Microsoft access token for a Minecraft one and checks that the
/// account owns the game.
pub(crate) async fn minecraft_login(
    client: &Client,
    urls: &AuthEndpoints,
    ms_token: &str,
) -> Result<(McToken, Profile)> {
    let body = json!({
        "Properties": {
            "AuthMethod": "RPS",
            "SiteName": "user.auth.xboxlive.com",
            "RpsTicket": format!("d={ms_token}")
        },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT"
    });
    let xbox: XboxToken = send("Xbox Live sign-in", client.post(&urls.xbox).json(&body)).await?;
    let secure = xsts(client, &urls.xsts, &xbox.token).await?;
    let hash = secure.display_claims["xui"][0]["uhs"]
        .as_str()
        .context("Xbox response has no user hash")?;

    let body = json!({ "identityToken": format!("XBL3.0 x={hash};{}", secure.token) });
    let url = format!("{}/authentication/login_with_xbox", urls.minecraft);
    let token: McToken = send("Minecraft sign-in", client.post(url).json(&body))
        .await
        .context(
            "Minecraft services refused the sign-in (is the application ID approved by Mojang?)",
        )?;

    // A Java Edition profile exists only for accounts that own the game,
    // including ownership through Game Pass.
    let url = format!("{}/minecraft/profile", urls.minecraft);
    let response = client
        .get(url)
        .bearer_auth(&token.access_token)
        .send()
        .await?;
    if response.status() == StatusCode::NOT_FOUND {
        bail!("This account does not own Minecraft: Java Edition, or has no profile name yet.");
    }
    let response = response
        .error_for_status()
        .context("ownership check failed")?;
    let profile = response
        .json()
        .await
        .map_err(|_| anyhow!("profile: unexpected response"))?;
    Ok((token, profile))
}
