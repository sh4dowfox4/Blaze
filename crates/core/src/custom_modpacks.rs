//! Community-shared custom modpacks: `.mrpack` export from an instance and
//! upload/list/download through the Blaze launcher API.

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha1::{Digest as _, Sha1};
use stl_fetch::{HttpClient, is_plain_name};

use crate::catalog::{
    CURSEFORGE_PROXY_API, CatalogDetailsRequest, CatalogProject, CatalogProjectDetails,
    CatalogProvider, CatalogSearchRequest, CatalogSearchResult, CatalogVersion,
    CatalogVersionsRequest,
};
use crate::instance::{Instance, Loader};
use crate::layout::Layout;

const MODRINTH_API: &str = "https://api.modrinth.com/v2";
const MAX_PACK_BYTES: u64 = 512 * 1024 * 1024;
const MAX_PACK_ICON_BYTES: u64 = 2 * 1024 * 1024;
const MAX_PACK_FILES: usize = 10_000;
const MAX_PACK_DEPTH: usize = 24;
const MAX_PACK_NAME_CHARS: usize = 80;
const MAX_PACK_DESCRIPTION_CHARS: usize = 2000;
const MODRINTH_LOOKUP_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct CustomModpackVersionDto {
    pub version: String,
    #[serde(default)]
    pub version_type: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub file_name: String,
    #[serde(default)]
    pub file_size: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub minecraft_version: String,
    #[serde(default)]
    pub loader: String,
    #[serde(default)]
    #[allow(dead_code)]
    pub loader_version: Option<String>,
    #[serde(default)]
    pub download_url: String,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct CustomModpackDto {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    pub minecraft_version: String,
    pub loader: String,
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    pub file_size: u64,
    pub sha256: String,
    #[serde(default)]
    pub downloads: u64,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub version_type: String,
    #[serde(default)]
    pub likes: u64,
    #[serde(default)]
    pub liked: bool,
    #[serde(default)]
    pub versions: Vec<CustomModpackVersionDto>,
    #[serde(default)]
    pub icon_url: Option<String>,
    pub download_url: String,
}

fn api_collection_url() -> String {
    format!(
        "{}/custom-modpacks",
        CURSEFORGE_PROXY_API.trim_end_matches('/')
    )
}

fn api_item_url(project_id: &str, suffix: &str) -> String {
    let base = api_collection_url();
    let mut out = String::with_capacity(
        base.len() + 1 + project_id.len() + usize::from(!suffix.is_empty()) * (1 + suffix.len()),
    );
    out.push_str(&base);
    out.push('/');
    out.push_str(project_id);
    if !suffix.is_empty() {
        out.push('/');
        out.push_str(suffix);
    }
    out
}

fn loader_label(loader: &str) -> String {
    match loader.trim().to_ascii_lowercase().as_str() {
        "fabric" => "Fabric".into(),
        "forge" => "Forge".into(),
        "neoforge" => "NeoForge".into(),
        "vanilla" | "minecraft" => "Minecraft".into(),
        other if other.is_empty() => String::new(),
        other => other.to_owned(),
    }
}

fn absolute_launcher_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let url = if raw.starts_with('/') {
        format!("{}{raw}", crate::catalog::LAUNCHER_API_ORIGIN)
    } else {
        raw.to_owned()
    };
    let parsed = Url::parse(&url).ok()?;
    (parsed.scheme() == "https" && parsed.host_str() == Some("api.stserver.ru")).then_some(url)
}

fn dto_to_project(dto: &CustomModpackDto) -> CatalogProject {
    let loader = loader_label(&dto.loader);
    CatalogProject {
        provider: CatalogProvider::Custom,
        project_id: dto.id.clone(),
        kind: "modpacks".into(),
        title: dto.name.clone(),
        author: if dto.author.trim().is_empty() {
            "Blaze user".into()
        } else {
            dto.author.clone()
        },
        description: dto.description.clone(),
        icon_url: dto.icon_url.as_deref().and_then(absolute_launcher_url),
        downloads: dto.downloads,
        follows: dto.likes,
        liked: dto.liked,
        version: (!dto.version.trim().is_empty()).then(|| dto.version.clone()),
        version_type: (!dto.version_type.trim().is_empty()).then(|| dto.version_type.clone()),
        published: dto.created_at.clone(),
        updated: if dto.updated_at.trim().is_empty() {
            dto.created_at.clone()
        } else {
            dto.updated_at.clone()
        },
        categories: Vec::new(),
        game_versions: if dto.minecraft_version.is_empty() {
            Vec::new()
        } else {
            vec![dto.minecraft_version.clone()]
        },
        loaders: if loader.is_empty() {
            Vec::new()
        } else {
            vec![loader]
        },
        environment: "unknown".into(),
    }
}

fn parse_search_response(value: &Value) -> Result<CatalogSearchResult> {
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("custom modpack API response does not contain a data array"))?;
    let total_hits = value
        .get("pagination")
        .and_then(|pagination| pagination.get("totalCount"))
        .and_then(Value::as_u64)
        .map(|value| value as usize);
    let projects = data
        .iter()
        .filter_map(|item| serde_json::from_value::<CustomModpackDto>(item.clone()).ok())
        .map(|dto| dto_to_project(&dto))
        .collect();
    Ok(CatalogSearchResult {
        projects,
        total_hits,
        available_game_versions: Vec::new(),
    })
}

fn parse_dto(value: &Value) -> Result<CustomModpackDto> {
    let data = value.get("data").unwrap_or(value);
    serde_json::from_value(data.clone()).context("invalid custom modpack metadata")
}

/// Stable per-installation client identifier used for custom modpack likes.
fn client_id(layout: &Layout) -> String {
    let path = layout.meta().join("client-id.txt");
    if let Ok(text) = fs::read_to_string(&path) {
        let id = text.trim().to_owned();
        if !id.is_empty() && id.len() <= 128 {
            return id;
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut hasher = Sha1::new();
    hasher.update(now.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    let marker = 0u8;
    hasher.update((&marker as *const u8 as usize).to_le_bytes());
    let id = format!("{:x}", hasher.finalize());
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&path, &id);
    id
}

pub(crate) async fn search_custom_modpacks(
    client: &Client,
    layout: &Layout,
    request: &CatalogSearchRequest,
) -> Result<CatalogSearchResult> {
    let mut url = Url::parse(&api_collection_url())?;
    {
        let mut query = url.query_pairs_mut();
        if !request.query.trim().is_empty() {
            query.append_pair("q", request.query.trim());
        }
        if !request.game_version.trim().is_empty() {
            query.append_pair("gameVersion", request.game_version.trim());
        }
        if !request.loader.trim().is_empty()
            && !matches!(
                request.loader.trim().to_ascii_lowercase().as_str(),
                "any" | "horizon"
            )
        {
            query.append_pair("loader", request.loader.trim());
        }
        let sort = match request.sort.as_str() {
            "downloads" => "downloads",
            "published" => "published",
            "updated" => "updated",
            _ => "relevance",
        };
        query.append_pair("sort", sort);
        query.append_pair("limit", &request.limit.clamp(1, 100).to_string());
        query.append_pair("offset", &request.offset.to_string());
    }
    let response = client
        .get(url)
        .timeout(Duration::from_secs(20))
        .header(reqwest::header::ACCEPT, "application/json")
        .header("x-client-id", client_id(layout))
        .send()
        .await
        .context("could not connect to the Blaze custom modpack API")?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .context("custom modpack API response was interrupted")?;
    if !status.is_success() {
        let detail = String::from_utf8_lossy(&body);
        bail!(
            "custom modpack API rejected the search request (HTTP {status}): {}",
            detail.chars().take(400).collect::<String>()
        );
    }
    let value: Value =
        serde_json::from_slice(&body).context("custom modpack API returned invalid JSON")?;
    parse_search_response(&value)
}

pub(crate) async fn custom_modpack_details(
    client: &Client,
    layout: &Layout,
    request: &CatalogDetailsRequest,
) -> Result<CatalogProjectDetails> {
    let dto = fetch_custom_modpack(client, layout, &request.project_id)
        .await?
        .ok_or_else(|| anyhow!("custom modpack not found"))?;
    Ok(CatalogProjectDetails {
        provider: CatalogProvider::Custom,
        project_id: dto.id.clone(),
        title: dto.name.clone(),
        summary: dto.description.clone(),
        body: dto.description.clone(),
        website_url: None,
        gallery: Vec::new(),
    })
}

fn slugify_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len().min(64));
    let mut prev_dash = true;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            out.push(character.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    // Trim leading/trailing dashes in place instead of allocating another String.
    let start = out.len() - out.trim_start_matches('-').len();
    out.drain(..start);
    out.truncate(out.trim_end_matches('-').len());
    if out.is_empty() {
        "custom-modpack".into()
    } else {
        out
    }
}

fn encode_query_component(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

pub(crate) async fn custom_modpack_versions(
    client: &Client,
    layout: &Layout,
    request: &CatalogVersionsRequest,
) -> Result<Vec<CatalogVersion>> {
    let dto = fetch_custom_modpack(client, layout, &request.project_id)
        .await?
        .ok_or_else(|| anyhow!("custom modpack not found"))?;
    let mut out = Vec::with_capacity(dto.versions.len().max(1));
    if !dto.versions.is_empty() {
        for item in &dto.versions {
            let download_url = absolute_launcher_url(&item.download_url)
                .or_else(|| {
                    absolute_launcher_url(&format!(
                        "/v1/custom-modpacks/{}/download?version={}",
                        dto.id,
                        encode_query_component(&item.version)
                    ))
                })
                .ok_or_else(|| anyhow!("custom modpack API returned an untrusted download URL"))?;
            let minecraft_version = if item.minecraft_version.trim().is_empty() {
                dto.minecraft_version.clone()
            } else {
                item.minecraft_version.clone()
            };
            let loader = loader_label(if item.loader.trim().is_empty() {
                &dto.loader
            } else {
                &item.loader
            });
            let version_type = match item.version_type.trim().to_ascii_lowercase().as_str() {
                "alpha" => "alpha",
                "beta" => "beta",
                _ => "release",
            };
            out.push(CatalogVersion {
                id: format!("{}:{}:{}", dto.id, item.version, item.sha256),
                name: format!("{} v{}", dto.name, item.version),
                version_number: item.version.clone(),
                file_name: if item.file_name.trim().is_empty() {
                    format!("{}-{}.mrpack", slugify_name(&dto.name), item.version)
                } else {
                    item.file_name.clone()
                },
                download_url,
                sha1: None,
                sha256: Some(item.sha256.clone()),
                size: Some(item.file_size),
                game_versions: if minecraft_version.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![minecraft_version]
                },
                loaders: if loader.is_empty() {
                    Vec::new()
                } else {
                    vec![loader]
                },
                published: item.created_at.clone(),
                updated: item.created_at.clone(),
                version_type: version_type.into(),
                downloads: item.downloads,
            });
        }
    } else {
        let download_url = absolute_launcher_url(&dto.download_url)
            .ok_or_else(|| anyhow!("custom modpack API returned an untrusted download URL"))?;
        let version = if dto.version.trim().is_empty() {
            "1.0.0".to_owned()
        } else {
            dto.version.clone()
        };
        let version_type = match dto.version_type.trim().to_ascii_lowercase().as_str() {
            "alpha" => "alpha",
            "beta" => "beta",
            _ => "release",
        };
        let loader = loader_label(&dto.loader);
        out.push(CatalogVersion {
            id: format!("{}:{}:{}", dto.id, version, dto.sha256),
            name: format!("{} v{}", dto.name, version),
            version_number: version,
            file_name: format!("{}.mrpack", slugify_name(&dto.name)),
            download_url,
            sha1: None,
            sha256: Some(dto.sha256.clone()),
            size: Some(dto.file_size),
            game_versions: if dto.minecraft_version.is_empty() {
                Vec::new()
            } else {
                vec![dto.minecraft_version.clone()]
            },
            loaders: if loader.is_empty() {
                Vec::new()
            } else {
                vec![loader]
            },
            published: dto.created_at.clone(),
            updated: dto.updated_at.clone(),
            version_type: version_type.into(),
            downloads: dto.downloads,
        });
    }
    out.sort_by(|left, right| right.published.cmp(&left.published));
    Ok(out)
}

fn validate_custom_id(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
    {
        bail!("invalid custom modpack id");
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OwnedCustomModpack {
    pub id: String,
    pub owner_token: String,
}

fn owned_store_path(layout: &Layout) -> PathBuf {
    layout.meta().join("owned-custom-modpacks.json")
}

pub fn owned_custom_modpacks(layout: &Layout) -> Vec<OwnedCustomModpack> {
    let path = owned_store_path(layout);
    let Ok(bytes) = fs::read(&path) else {
        return Vec::new();
    };
    serde_json::from_slice::<Vec<OwnedCustomModpack>>(&bytes).unwrap_or_default()
}

fn save_owned_custom_modpacks(layout: &Layout, owned: &[OwnedCustomModpack]) {
    let path = owned_store_path(layout);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(owned) {
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, bytes).is_ok() {
            let _ = fs::rename(tmp, path);
        }
    }
}

pub fn remember_owned_custom_modpack(layout: &Layout, id: &str, owner_token: &str) {
    if validate_custom_id(id).is_err() || owner_token.trim().is_empty() {
        return;
    }
    let mut owned = owned_custom_modpacks(layout);
    owned.retain(|item| item.id != id);
    owned.push(OwnedCustomModpack {
        id: id.to_owned(),
        owner_token: owner_token.trim().to_owned(),
    });
    save_owned_custom_modpacks(layout, &owned);
}

pub fn forget_owned_custom_modpack(layout: &Layout, id: &str) {
    let mut owned = owned_custom_modpacks(layout);
    let before = owned.len();
    owned.retain(|item| item.id != id);
    if owned.len() != before {
        save_owned_custom_modpacks(layout, &owned);
    }
}

pub fn owned_custom_modpack_token(layout: &Layout, id: &str) -> Option<String> {
    owned_custom_modpacks(layout)
        .into_iter()
        .find(|item| item.id == id)
        .map(|item| item.owner_token)
}

async fn fetch_custom_modpack(
    client: &Client,
    layout: &Layout,
    id: &str,
) -> Result<Option<CustomModpackDto>> {
    validate_custom_id(id)?;
    let response = client
        .get(api_item_url(id, ""))
        .timeout(Duration::from_secs(20))
        .header(reqwest::header::ACCEPT, "application/json")
        .header("x-client-id", client_id(layout))
        .send()
        .await
        .context("could not load the custom modpack")?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .context("custom modpack response was interrupted")?;
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !status.is_success() {
        bail!("custom modpack API rejected the request (HTTP {status})");
    }
    let value: Value =
        serde_json::from_slice(&body).context("custom modpack API returned invalid metadata")?;
    Ok(Some(parse_dto(&value)?))
}

async fn list_custom_modpacks_by_author(
    client: &Client,
    layout: &Layout,
    author: &str,
) -> Result<Vec<CustomModpackDto>> {
    let mut url = Url::parse(&api_collection_url())?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair("author", author.trim());
        query.append_pair("limit", "100");
        query.append_pair("offset", "0");
    }
    let response = client
        .get(url)
        .timeout(Duration::from_secs(20))
        .header(reqwest::header::ACCEPT, "application/json")
        .header("x-client-id", client_id(layout))
        .send()
        .await
        .context("could not connect to the Blaze custom modpack API")?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .context("custom modpack API response was interrupted")?;
    if !status.is_success() {
        bail!("custom modpack API rejected the author list request (HTTP {status})");
    }
    let value: Value =
        serde_json::from_slice(&body).context("custom modpack API returned invalid JSON")?;
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("custom modpack API response does not contain a data array"))?;
    Ok(data
        .iter()
        .filter_map(|item| serde_json::from_value::<CustomModpackDto>(item.clone()).ok())
        .collect())
}

pub(crate) async fn search_my_custom_modpacks(
    client: &Client,
    layout: &Layout,
    request: &CatalogSearchRequest,
) -> Result<CatalogSearchResult> {
    let mut dtos: Vec<CustomModpackDto> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    // Packs uploaded from this launcher have an owner token; packs uploaded
    // before owner tokens existed (or from another device signed into the same
    // author name) are found through the public list filtered by author.
    if !request.account.trim().is_empty()
        && let Ok(list) =
            list_custom_modpacks_by_author(client, layout, request.account.trim()).await
    {
        for dto in list {
            if seen.insert(dto.id.clone()) {
                dtos.push(dto);
            }
        }
    }
    let owned = owned_custom_modpacks(layout);
    let missing: Vec<OwnedCustomModpack> = owned
        .into_iter()
        .filter(|item| !seen.contains(&item.id))
        .collect();
    if !missing.is_empty() {
        let client_for_fetch = client.clone();
        let layout_for_fetch = layout.clone();
        let fetched: Vec<Option<CustomModpackDto>> =
            futures_util::stream::iter(missing.into_iter().map(|item| {
                let client = client_for_fetch.clone();
                let layout = layout_for_fetch.clone();
                async move {
                    fetch_custom_modpack(&client, &layout, &item.id)
                        .await
                        .ok()
                        .flatten()
                }
            }))
            .buffer_unordered(6)
            .collect()
            .await;
        for dto in fetched.into_iter().flatten() {
            if seen.insert(dto.id.clone()) {
                dtos.push(dto);
            }
        }
    }
    if dtos.is_empty() {
        return Ok(CatalogSearchResult {
            projects: Vec::new(),
            total_hits: Some(0),
            available_game_versions: Vec::new(),
        });
    }
    let query = request.query.trim().to_lowercase();
    let wanted_version = request.game_version.trim();
    let wanted_loader = request.loader.trim().to_ascii_lowercase();
    let mut projects: Vec<CatalogProject> = dtos
        .into_iter()
        .map(|dto| dto_to_project(&dto))
        .filter(|project| {
            let matches_query = query.is_empty()
                || project.title.to_lowercase().contains(&query)
                || project.description.to_lowercase().contains(&query)
                || project.author.to_lowercase().contains(&query);
            let matches_version = wanted_version.is_empty()
                || project
                    .game_versions
                    .iter()
                    .any(|version| version.eq_ignore_ascii_case(wanted_version));
            let matches_loader = wanted_loader.is_empty()
                || wanted_loader == "any"
                || project
                    .loaders
                    .iter()
                    .any(|loader| loader.eq_ignore_ascii_case(&wanted_loader));
            matches_query && matches_version && matches_loader
        })
        .collect();
    projects.sort_by(|left, right| {
        right
            .updated
            .cmp(&left.updated)
            .then_with(|| left.title.cmp(&right.title))
    });
    let total_hits = projects.len();
    let limit = request.limit.clamp(1, 100);
    let offset = request.offset.min(total_hits);
    let page = projects.into_iter().skip(offset).take(limit).collect();
    Ok(CatalogSearchResult {
        projects: page,
        total_hits: Some(total_hits),
        available_game_versions: Vec::new(),
    })
}

#[derive(Serialize)]
struct MrpackIndexOut {
    #[serde(rename = "formatVersion")]
    format_version: u32,
    game: &'static str,
    #[serde(rename = "versionId")]
    version_id: String,
    name: String,
    summary: String,
    files: Vec<MrpackOutFile>,
    dependencies: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct MrpackOutFile {
    path: String,
    hashes: BTreeMap<String, String>,
    #[serde(rename = "fileSize")]
    file_size: Option<u64>,
    downloads: Vec<String>,
    env: Option<MrpackOutEnv>,
}

#[derive(Serialize)]
struct MrpackOutEnv {
    client: &'static str,
    server: &'static str,
}

struct ExportFile {
    relative: String,
    absolute: PathBuf,
    sha1: String,
    size: u64,
    resolved_url: Option<String>,
}

fn normalize_selection(selection: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(selection.len());
    let mut seen = HashSet::with_capacity(selection.len());
    for raw in selection {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        if raw.contains(['\\', ':', '\0']) {
            bail!("modpack selection contains an unsafe path");
        }
        let path = Path::new(raw);
        if path.is_absolute() {
            bail!("modpack selection contains an absolute path");
        }
        let mut normalized = String::with_capacity(raw.len());
        for component in path.components() {
            match component {
                Component::Normal(name) => {
                    let Some(name) = name.to_str() else {
                        bail!("modpack selection contains a non-UTF-8 path");
                    };
                    if name.is_empty() {
                        bail!("modpack selection contains an empty path segment");
                    }
                    if !normalized.is_empty() {
                        normalized.push('/');
                    }
                    normalized.push_str(name);
                }
                Component::CurDir => {}
                _ => bail!("modpack selection contains a path traversal entry"),
            }
        }
        if normalized.is_empty() {
            continue;
        }
        if seen.insert(normalized.clone()) {
            out.push(normalized);
        }
    }
    Ok(out)
}

fn is_selected(relative: &str, selection: &[String]) -> bool {
    selection.iter().any(|selected| {
        relative == selected
            || relative
                .strip_prefix(selected.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn excluded_from_export(relative: &str) -> bool {
    let first = relative.split('/').next().unwrap_or(relative);
    let lower = first.to_ascii_lowercase();
    relative == "instance.json"
        || first == "instance.json"
        || lower.starts_with(".blaze-")
        || lower == "season-icon"
        || lower.starts_with("season-icon.")
        || lower == "logs"
        || lower == "crash-reports"
        || lower == "screenshots"
        || lower == "missing-mods.txt"
        || matches!(
            lower.as_str(),
            "icon.png" | "icon.jpg" | "icon.jpeg" | "icon.webp" | "icon.gif"
        )
}

fn collect_export_files(root: &Path, selection: &[String]) -> Result<Vec<(String, PathBuf, u64)>> {
    fn walk(
        root: &Path,
        dir: &Path,
        relative_prefix: &str,
        depth: usize,
        selection: &[String],
        out: &mut Vec<(String, PathBuf, u64)>,
    ) -> Result<()> {
        if depth > MAX_PACK_DEPTH {
            bail!("Instance folder nesting is too deep to export.");
        }
        let entries =
            fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))?;
        for entry in entries {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let relative = if relative_prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{relative_prefix}/{name}")
            };
            if excluded_from_export(&relative) {
                continue;
            }
            if file_type.is_dir() {
                walk(root, &entry.path(), &relative, depth + 1, selection, out)?;
            } else if file_type.is_file() {
                if !is_selected(&relative, selection) {
                    continue;
                }
                if out.len() >= MAX_PACK_FILES {
                    bail!("The selected files exceed the {MAX_PACK_FILES} file modpack limit.");
                }
                let size = entry.metadata()?.len();
                out.push((relative, entry.path(), size));
            }
        }
        let _ = root;
        Ok(())
    }

    let mut out = Vec::new();
    walk(root, root, "", 0, selection, &mut out)?;
    out.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(out)
}

fn overrides_size(files: &[ExportFile]) -> u64 {
    files
        .iter()
        .filter(|file| file.resolved_url.is_none())
        .fold(0_u64, |total, file| total.saturating_add(file.size))
}

fn sha1_of_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn is_modrinth_eligible(relative: &str) -> bool {
    let lower = relative.to_ascii_lowercase();
    (lower.starts_with("mods/") && lower.ends_with(".jar"))
        || ((lower.starts_with("shaderpacks/") || lower.starts_with("resourcepacks/"))
            && lower.ends_with(".zip"))
}

async fn lookup_modrinth_file(client: &Client, sha1: &str) -> Option<(String, Option<u64>)> {
    let url = format!("{MODRINTH_API}/version_file/{sha1}?algorithm=sha1");
    let response = client
        .get(url)
        .timeout(MODRINTH_LOOKUP_TIMEOUT)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let value: Value = response.json().await.ok()?;
    let files = value.get("files")?.as_array()?;
    for file in files {
        let matching_hash = file
            .get("hashes")
            .and_then(|hashes| hashes.get("sha1"))
            .and_then(Value::as_str)?;
        if !matching_hash.eq_ignore_ascii_case(sha1) {
            continue;
        }
        let raw_url = file.get("url").and_then(Value::as_str)?;
        let parsed = Url::parse(raw_url).ok()?;
        if parsed.scheme() != "https" || parsed.host_str() != Some("cdn.modrinth.com") {
            continue;
        }
        let size = file.get("size").and_then(Value::as_u64);
        return Some((raw_url.to_owned(), size));
    }
    None
}

fn validate_export_metadata(name: &str, description: &str) -> Result<(String, String)> {
    let name = name.trim().to_owned();
    let description = description.trim().to_owned();
    if name.is_empty()
        || name.chars().count() > MAX_PACK_NAME_CHARS
        || name.chars().any(|character| character.is_control())
    {
        bail!("Enter a modpack name (1–{MAX_PACK_NAME_CHARS} characters).");
    }
    if description.chars().count() > MAX_PACK_DESCRIPTION_CHARS
        || description
            .chars()
            .any(|character| character.is_control() && !matches!(character, '\n' | '\r' | '\t'))
    {
        bail!("The modpack description must be at most {MAX_PACK_DESCRIPTION_CHARS} characters.");
    }
    Ok((name, description))
}

fn read_pack_icon(instance: &Instance) -> Option<(Vec<u8>, String)> {
    let path = instance.icon_path.as_deref()?;
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_PACK_ICON_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes.is_empty() {
        return None;
    }
    let extension = crate::detect_image_extension(&bytes)?;
    Some((bytes, format!("icon.{extension}")))
}

fn write_mrpack(
    destination: &Path,
    manifest: &MrpackIndexOut,
    icon_bytes: Option<&[u8]>,
    files: &[ExportFile],
) -> Result<PathBuf> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    let mut temp_os = destination.as_os_str().to_owned();
    temp_os.push(".part");
    let temp_path = PathBuf::from(temp_os);
    let result = (|| -> Result<()> {
        let file = File::create(&temp_path)
            .with_context(|| format!("cannot create {}", temp_path.display()))?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let manifest_bytes = serde_json::to_vec_pretty(manifest)?;
        zip.start_file("modrinth.index.json", options)?;
        zip.write_all(&manifest_bytes)?;
        if let Some(bytes) = icon_bytes {
            zip.start_file("pack.png", options)?;
            zip.write_all(bytes)?;
        }
        // Reuse one read buffer for every stored override file.
        let mut buffer = [0_u8; 64 * 1024];
        for export in files {
            if export.resolved_url.is_some() {
                continue;
            }
            zip.start_file(format!("overrides/{}", export.relative), options)?;
            let mut input = File::open(&export.absolute)
                .with_context(|| format!("cannot read {}", export.absolute.display()))?;
            loop {
                let read = input.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                zip.write_all(&buffer[..read])?;
            }
        }
        zip.finish()?;
        fs::rename(&temp_path, destination)
            .with_context(|| format!("cannot save {}", destination.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result?;
    Ok(destination.to_path_buf())
}

/// Exports the selected files of an instance into a `.mrpack` archive.
///
/// Mods/resource packs/shader packs that Modrinth matches by SHA-1 are listed
/// in `files` with their download URLs; everything else is stored as overrides.
pub async fn export_instance_mrpack(
    layout: &Layout,
    client: &HttpClient,
    instance_id: &str,
    selection: &[String],
    name: &str,
    description: &str,
    destination: &Path,
) -> Result<PathBuf> {
    if !is_plain_name(instance_id) {
        bail!("invalid instance id");
    }
    let instance = crate::instance::load(layout, instance_id)?;
    let (name, description) = validate_export_metadata(name, description)?;
    if matches!(instance.loader, Loader::Horizon) {
        bail!(
            "Horizon instances cannot be exported as .mrpack; share them as a Horizon instance instead."
        );
    }
    let selection = normalize_selection(selection)?;
    if selection.is_empty() {
        bail!("Select at least one file or folder to include in the modpack.");
    }
    if !is_plain_name(&instance.version) {
        bail!("The instance has no valid Minecraft version.");
    }
    let dependencies = {
        let mut dependencies = BTreeMap::new();
        dependencies.insert("minecraft".to_owned(), instance.version.clone());
        match &instance.loader {
            Loader::Fabric { version } => {
                dependencies.insert("fabric-loader".into(), version.clone());
            }
            Loader::Forge { version } => {
                dependencies.insert("forge".into(), version.clone());
            }
            Loader::NeoForge { version } => {
                dependencies.insert("neoforge".into(), version.clone());
            }
            Loader::Vanilla | Loader::Horizon => {}
        }
        dependencies
    };

    let root = layout.instance(instance_id);
    let candidate_paths = {
        let root_for_walk = root.clone();
        let selection_for_walk = selection.clone();
        tokio::task::spawn_blocking(move || {
            collect_export_files(&root_for_walk, &selection_for_walk)
        })
        .await
        .context("modpack file scan failed")??
    };

    let mut files = {
        let candidates = candidate_paths.clone();
        tokio::task::spawn_blocking(move || -> Result<Vec<ExportFile>> {
            let mut out = Vec::with_capacity(candidates.len());
            for (relative, absolute, size) in candidates {
                let sha1 = sha1_of_file(&absolute)?;
                out.push(ExportFile {
                    relative,
                    absolute,
                    sha1,
                    size,
                    resolved_url: None,
                });
            }
            Ok(out)
        })
        .await
        .context("modpack hashing failed")??
    };

    let mut lookups: Vec<(usize, String)> = Vec::with_capacity(files.len());
    lookups.extend(
        files
            .iter()
            .enumerate()
            .filter(|(_, file)| is_modrinth_eligible(&file.relative))
            .map(|(index, file)| (index, file.sha1.clone())),
    );
    let resolved: Vec<(usize, Option<(String, Option<u64>)>)> = futures_util::stream::iter(lookups)
        .map(|(index, sha1)| {
            let client = client.inner().clone();
            async move { (index, lookup_modrinth_file(&client, &sha1).await) }
        })
        .buffer_unordered(6)
        .collect()
        .await;
    for (index, result) in resolved {
        if let Some((url, size)) = result
            && let Some(file) = files.get_mut(index)
        {
            if let Some(size) = size {
                file.size = size;
            }
            file.resolved_url = Some(url);
        }
    }

    // Files resolved to Modrinth CDN entries are not stored in the archive, so
    // only the remaining override payload counts against the 512 MiB archive
    // limit.
    let override_bytes = overrides_size(&files);
    if override_bytes > MAX_PACK_BYTES {
        let mib = override_bytes / (1024 * 1024);
        bail!(
            "The files that must be stored inside the modpack exceed the 512 MiB limit ({mib} MiB). Exclude large files or use Modrinth-linked mods."
        );
    }

    let mut manifest_files: Vec<MrpackOutFile> = Vec::with_capacity(files.len());
    manifest_files.extend(files.iter().filter_map(|file| {
        let url = file.resolved_url.clone()?;
        let mut hashes = BTreeMap::new();
        hashes.insert("sha1".to_owned(), file.sha1.clone());
        Some(MrpackOutFile {
            path: file.relative.clone(),
            hashes,
            file_size: Some(file.size),
            downloads: vec![url],
            env: Some(MrpackOutEnv {
                client: "required",
                server: "required",
            }),
        })
    }));
    let manifest = MrpackIndexOut {
        format_version: 1,
        game: "minecraft",
        version_id: "1.0.0".into(),
        name: name.clone(),
        summary: description.clone(),
        files: manifest_files,
        dependencies,
    };
    let icon = read_pack_icon(&instance);
    let icon_bytes = icon.map(|(bytes, _)| bytes);
    let destination = destination.to_path_buf();
    tokio::task::spawn_blocking(move || {
        write_mrpack(&destination, &manifest, icon_bytes.as_deref(), &files)
    })
    .await
    .context("modpack archive writer failed")?
}

/// Result of uploading or updating a shared custom modpack.
pub struct SharedCustomModpack {
    pub dto: CustomModpackDto,
    pub owner_token: String,
}

/// Uploads an exported `.mrpack` archive to the Blaze API.
pub async fn upload_custom_modpack(
    client: &HttpClient,
    archive: &Path,
    icon_path: Option<&Path>,
    name: &str,
    description: &str,
    author: &str,
    version: &str,
    version_type: &str,
) -> Result<SharedCustomModpack> {
    let (dto, owner_token) = send_custom_modpack_to(
        client,
        reqwest::Method::POST,
        &api_collection_url(),
        None,
        "",
        archive,
        icon_path,
        name,
        description,
        author,
        version,
        version_type,
    )
    .await?;
    Ok(SharedCustomModpack {
        dto,
        owner_token: owner_token.unwrap_or_default(),
    })
}

/// Replaces an existing shared custom modpack owned by this user.
#[allow(clippy::too_many_arguments)]
pub async fn update_custom_modpack(
    client: &HttpClient,
    pack_id: &str,
    owner_token: &str,
    owner_author: &str,
    archive: &Path,
    icon_path: Option<&Path>,
    name: &str,
    description: &str,
    author: &str,
    version: &str,
    version_type: &str,
) -> Result<SharedCustomModpack> {
    validate_custom_id(pack_id)?;
    let (dto, new_token) = send_custom_modpack_to(
        client,
        reqwest::Method::PUT,
        &api_item_url(pack_id, ""),
        (!owner_token.trim().is_empty()).then_some(owner_token),
        owner_author,
        archive,
        icon_path,
        name,
        description,
        author,
        version,
        version_type,
    )
    .await?;
    Ok(SharedCustomModpack {
        dto,
        owner_token: new_token.unwrap_or_else(|| owner_token.trim().to_owned()),
    })
}

/// Removes a shared custom modpack owned by this user.
pub async fn delete_custom_modpack(
    client: &HttpClient,
    pack_id: &str,
    owner_token: &str,
    owner_author: &str,
) -> Result<()> {
    validate_custom_id(pack_id)?;
    let mut request = client
        .inner()
        .delete(api_item_url(pack_id, ""))
        .timeout(Duration::from_secs(30));
    if !owner_token.trim().is_empty() {
        request = request.header("x-modpack-token", owner_token.trim());
    }
    if !owner_author.trim().is_empty() {
        request = request.header("x-modpack-author", owner_author.trim());
    }
    let response = request
        .send()
        .await
        .context("could not connect to the Blaze custom modpack API")?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .context("custom modpack delete response was interrupted")?;
    if !status.is_success() {
        let detail = String::from_utf8_lossy(&body);
        bail!(
            "custom modpack delete was rejected (HTTP {status}): {}",
            detail.chars().take(400).collect::<String>()
        );
    }
    Ok(())
}

/// Toggles the current client's like on a shared custom modpack.
pub async fn toggle_like(
    client: &HttpClient,
    layout: &Layout,
    pack_id: &str,
) -> Result<(u64, bool)> {
    validate_custom_id(pack_id)?;
    let response = client
        .inner()
        .post(api_item_url(pack_id, "like"))
        .header("x-client-id", client_id(layout))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .context("could not connect to the Blaze custom modpack API")?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .context("custom modpack like response was interrupted")?;
    if !status.is_success() {
        let detail = String::from_utf8_lossy(&body);
        bail!(
            "custom modpack like was rejected (HTTP {status}): {}",
            detail.chars().take(400).collect::<String>()
        );
    }
    let value: Value = serde_json::from_slice(&body)
        .context("custom modpack API returned invalid like response")?;
    let data = value.get("data").unwrap_or(&value);
    let likes = data.get("likes").and_then(Value::as_u64).unwrap_or(0);
    let liked = data.get("liked").and_then(Value::as_bool).unwrap_or(false);
    Ok((likes, liked))
}

#[allow(clippy::too_many_arguments)]
async fn send_custom_modpack_to(
    client: &HttpClient,
    method: reqwest::Method,
    endpoint: &str,
    owner_token: Option<&str>,
    owner_author: &str,
    archive: &Path,
    icon_path: Option<&Path>,
    name: &str,
    description: &str,
    author: &str,
    version: &str,
    version_type: &str,
) -> Result<(CustomModpackDto, Option<String>)> {
    let (name, description) = validate_export_metadata(name, description)?;
    let author = author.trim();
    let author = if author.is_empty() {
        "Blaze user".to_owned()
    } else {
        author.chars().take(48).collect()
    };
    let version_type = match version_type.trim().to_ascii_lowercase().as_str() {
        "alpha" => "alpha",
        "beta" => "beta",
        _ => "release",
    };
    let metadata = tokio::fs::metadata(archive)
        .await
        .with_context(|| format!("cannot read {}", archive.display()))?;
    if !metadata.is_file() || metadata.len() == 0 {
        bail!("The modpack archive is empty or missing.");
    }
    let file = tokio::fs::File::open(archive)
        .await
        .with_context(|| format!("cannot open {}", archive.display()))?;
    let mut form = reqwest::multipart::Form::new()
        .text("name", name)
        .text("description", description)
        .text("author", author)
        .text("version", version.trim().to_owned())
        .text("version_type", version_type.to_owned());
    let file_name = archive
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or("custom-modpack.mrpack")
        .to_owned();
    let part =
        reqwest::multipart::Part::stream_with_length(reqwest::Body::from(file), metadata.len())
            .file_name(file_name);
    form = form.part("file", part);
    if let Some(icon_path) = icon_path
        && let Ok(bytes) = tokio::fs::read(icon_path).await
        && !bytes.is_empty()
        && bytes.len() as u64 <= MAX_PACK_ICON_BYTES
    {
        let extension = crate::detect_image_extension(&bytes).unwrap_or("png");
        let part = reqwest::multipart::Part::bytes(bytes).file_name(format!("icon.{extension}"));
        form = form.part("icon", part);
    }

    let mut request = client
        .inner()
        .request(method, endpoint)
        .timeout(Duration::from_secs(15 * 60))
        .multipart(form);
    if let Some(token) = owner_token.filter(|token| !token.trim().is_empty()) {
        request = request.header("x-modpack-token", token.trim());
    }
    if !owner_author.trim().is_empty() {
        request = request.header("x-modpack-author", owner_author.trim());
    }
    let response = request
        .send()
        .await
        .context("could not connect to the Blaze custom modpack API")?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .context("custom modpack upload response was interrupted")?;
    if !status.is_success() {
        let detail = String::from_utf8_lossy(&body);
        bail!(
            "custom modpack upload was rejected (HTTP {status}): {}",
            detail.chars().take(400).collect::<String>()
        );
    }
    let value: Value = serde_json::from_slice(&body)
        .context("custom modpack API returned invalid upload response")?;
    let owner_token = value
        .get("owner_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Ok((parse_dto(&value)?, owner_token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_selection_and_rejects_traversal() {
        assert_eq!(
            normalize_selection(&[" mods ".into(), "./config".into(), "mods".into()]).unwrap(),
            vec!["mods".to_owned(), "config".to_owned()]
        );
        for bad in ["../secret", "/etc/passwd", "a\\b", "C:/x"] {
            assert!(normalize_selection(&[bad.to_owned()]).is_err(), "{bad}");
        }
    }

    #[test]
    fn selection_accepts_directories_and_files() {
        let selection = vec!["mods".to_owned(), "options.txt".to_owned()];
        assert!(is_selected("mods/sodium.jar", &selection));
        assert!(is_selected("options.txt", &selection));
        assert!(!is_selected("mods-extra/sodium.jar", &selection));
        assert!(!is_selected("config/a.txt", &selection));
    }

    #[test]
    fn export_excludes_launcher_metadata() {
        assert!(excluded_from_export("instance.json"));
        assert!(excluded_from_export(".blaze-plan"));
        assert!(excluded_from_export("icon.png"));
        assert!(excluded_from_export("logs/latest.log"));
        assert!(!excluded_from_export("mods/sodium.jar"));
        assert!(!excluded_from_export("config/settings.toml"));
    }

    #[test]
    fn collect_export_files_respects_selection() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        fs::create_dir_all(root.join("mods")).unwrap();
        fs::create_dir_all(root.join("config")).unwrap();
        fs::create_dir_all(root.join("logs")).unwrap();
        fs::write(root.join("instance.json"), b"{}").unwrap();
        fs::write(root.join("mods/a.jar"), b"jar").unwrap();
        fs::write(root.join("config/c.toml"), b"cfg").unwrap();
        fs::write(root.join("logs/latest.log"), b"log").unwrap();
        let files = collect_export_files(root, &["mods".into(), "config/c.toml".into()]).unwrap();
        let names: Vec<&str> = files.iter().map(|(rel, _, _)| rel.as_str()).collect();
        assert_eq!(names, vec!["config/c.toml", "mods/a.jar"]);
    }

    #[test]
    fn archive_limit_ignores_modrinth_linked_files() {
        let file = |relative: &str, size: u64, resolved_url: Option<&str>| ExportFile {
            relative: relative.to_owned(),
            absolute: PathBuf::from(relative),
            sha1: String::new(),
            size,
            resolved_url: resolved_url.map(str::to_owned),
        };
        let files = vec![
            file(
                "mods/big-mod.jar",
                MAX_PACK_BYTES + 1,
                Some("https://cdn.modrinth.com/x"),
            ),
            file("config/small.toml", 128, None),
            file("saves/unlinked.dat", 64, None),
        ];
        assert_eq!(overrides_size(&files), 192);
    }

    #[test]
    fn parses_custom_api_responses() {
        let payload = serde_json::json!({
            "data": [{
                "id": "abc-1",
                "name": "Shared Pack",
                "description": "A shared modpack",
                "author": "Tester",
                "minecraft_version": "1.21.1",
                "loader": "fabric",
                "loader_version": "0.16.9",
                "created_at": "2026-12-29T12:00:00Z",
                "updated_at": "2026-12-30T12:00:00Z",
                "file_name": "Shared Pack.mrpack",
                "file_size": 100,
                "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "downloads": 3,
                "icon_url": "/v1/custom-modpacks/abc-1/icon",
                "download_url": "/v1/custom-modpacks/abc-1/download"
            }],
            "pagination": { "totalCount": 1 }
        });
        let result = parse_search_response(&payload).expect("parse");
        assert_eq!(result.total_hits, Some(1));
        assert_eq!(result.projects.len(), 1);
        let project = &result.projects[0];
        assert_eq!(project.provider, CatalogProvider::Custom);
        assert_eq!(project.kind, "modpacks");
        assert_eq!(project.title, "Shared Pack");
        assert_eq!(project.updated, "2026-12-30T12:00:00Z");
        assert_eq!(project.game_versions, vec!["1.21.1"]);
        assert_eq!(project.loaders, vec!["Fabric"]);
        assert_eq!(
            project.icon_url.as_deref(),
            Some("https://api.stserver.ru/v1/custom-modpacks/abc-1/icon")
        );
    }

    fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack
            .windows(needle.len())
            .position(|window| window == needle)
    }

    #[tokio::test]
    async fn upload_builds_multipart_request_with_file_and_icon() {
        use std::io::{Read as _, Write as _};
        use std::sync::{Arc, Mutex};

        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("My Pack.mrpack");
        let archive_bytes = b"PK\x03\x04fake-mrpack-payload".to_vec();
        std::fs::write(&archive, &archive_bytes).unwrap();
        let icon = tmp.path().join("icon.png");
        let icon_bytes = b"\x89PNG\r\n\x1a\nicon-bytes".to_vec();
        std::fs::write(&icon, &icon_bytes).unwrap();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let captured_server = captured.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 8192];
            let header_end;
            loop {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0, "client closed before headers");
                request.extend_from_slice(&buf[..n]);
                if let Some(index) = find_bytes(&request, b"\r\n\r\n") {
                    header_end = index + 4;
                    break;
                }
            }
            let headers = String::from_utf8_lossy(&request[..header_end]).to_ascii_lowercase();
            assert!(headers.starts_with("post /upload http/1.1"));
            assert!(headers.contains("content-type: multipart/form-data; boundary="));
            let content_length: usize = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse().ok())
                .expect("multipart upload must have a Content-Length");
            while request.len() < header_end + content_length {
                let n = stream.read(&mut buf).unwrap();
                assert!(n > 0, "client closed before body finished");
                request.extend_from_slice(&buf[..n]);
            }
            *captured_server.lock().unwrap() =
                request[header_end..header_end + content_length].to_vec();
            let body = r#"{"data":{"id":"pack-1","name":"Test Pack","description":"A description","author":"Author","minecraft_version":"1.21.1","loader":"fabric","created_at":"2026-12-29T12:00:00Z","file_name":"My Pack.mrpack","file_size":24,"sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","downloads":0,"icon_url":"/v1/custom-modpacks/pack-1/icon","download_url":"/v1/custom-modpacks/pack-1/download"}}"#;
            let response = format!(
                "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let client = HttpClient::new(true).unwrap();
        let (dto, owner_token) = send_custom_modpack_to(
            &client,
            reqwest::Method::POST,
            &format!("http://{addr}/upload"),
            None,
            "",
            &archive,
            Some(&icon),
            "Test Pack",
            "A description",
            "Author",
            "1.2.3",
            "beta",
        )
        .await
        .expect("upload should succeed");
        server.join().unwrap();
        assert_eq!(dto.id, "pack-1");
        assert_eq!(dto.name, "Test Pack");
        assert_eq!(dto.file_size, 24);
        assert!(owner_token.is_none());
        let body = captured.lock().unwrap().clone();
        assert!(find_bytes(&body, b"name=\"name\"").is_some());
        assert!(find_bytes(&body, b"Test Pack").is_some());
        assert!(find_bytes(&body, b"name=\"description\"").is_some());
        assert!(find_bytes(&body, b"A description").is_some());
        assert!(find_bytes(&body, b"name=\"author\"").is_some());
        assert!(find_bytes(&body, b"filename=\"My Pack.mrpack\"").is_some());
        assert!(find_bytes(&body, &archive_bytes).is_some());
        assert!(find_bytes(&body, b"name=\"version\"").is_some());
        assert!(find_bytes(&body, b"1.2.3").is_some());
        assert!(find_bytes(&body, b"name=\"version_type\"").is_some());
        assert!(find_bytes(&body, b"beta").is_some());
        assert!(find_bytes(&body, b"name=\"icon\"").is_some());
        assert!(find_bytes(&body, &icon_bytes).is_some());
    }

    #[test]
    fn tracks_owned_custom_modpacks_in_layout_metadata() {
        let tmp = tempfile::tempdir().unwrap();
        let layout = Layout::new(tmp.path().to_path_buf());
        assert!(owned_custom_modpacks(&layout).is_empty());
        remember_owned_custom_modpack(&layout, "abc-1", "token-1");
        remember_owned_custom_modpack(&layout, "abc-2", "token-2");
        remember_owned_custom_modpack(&layout, "abc-1", "token-3");
        let owned = owned_custom_modpacks(&layout);
        assert_eq!(owned.len(), 2);
        assert_eq!(
            owned_custom_modpack_token(&layout, "abc-1").as_deref(),
            Some("token-3")
        );
        remember_owned_custom_modpack(&layout, "../bad", "token");
        assert_eq!(owned_custom_modpacks(&layout).len(), 2);
        forget_owned_custom_modpack(&layout, "abc-1");
        let owned = owned_custom_modpacks(&layout);
        assert_eq!(owned.len(), 1);
        assert_eq!(owned[0].id, "abc-2");
    }

    #[test]
    fn validates_pack_api_ids() {
        assert!(validate_custom_id("abc-1").is_ok());
        assert!(validate_custom_id("../x").is_err());
        assert!(validate_custom_id("ABC").is_err());
    }
}
