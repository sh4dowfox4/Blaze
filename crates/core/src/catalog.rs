//! Public mod catalog integrations (Modrinth and the server-side CurseForge proxy).

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use reqwest::{Client, Url};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::layout::Layout;
use stl_fetch::{FileIndex, HttpClient, Item, Progress, is_plain_name};

const MODRINTH_API: &str = "https://api.modrinth.com/v2";
/// This endpoint is a reverse proxy: the CurseForge API key must only live on
/// api.stserver.ru, never in the launcher.
pub const CURSEFORGE_PROXY_API: &str = "https://api.stserver.ru/v1";
/// Origin of the Blaze launcher API (`api.stserver.ru`).
pub const LAUNCHER_API_ORIGIN: &str = "https://api.stserver.ru";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogProvider {
    Modrinth,
    CurseForge,
    /// Community modpacks shared through the Blaze API.
    Custom,
    /// Community modpacks uploaded from this launcher.
    CustomMine,
    /// Reviewed mods from the Horizon registry (horizon-rust.github.io).
    Horizon,
}

impl CatalogProvider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Modrinth => "modrinth",
            Self::CurseForge => "curseforge",
            Self::Custom => "custom",
            Self::CustomMine => "custom-mine",
            Self::Horizon => "horizon",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogSearchRequest {
    pub provider: CatalogProvider,
    pub kind: String,
    pub query: String,
    pub game_version: String,
    pub loader: String,
    pub environment: String,
    /// Signed-in account name, used to locate the user's own custom modpacks.
    pub account: String,
    /// Number of projects requested for the current catalog page.
    pub limit: usize,
    /// Zero-based offset across all provider results.
    pub offset: usize,
    /// relevance, downloads, published, or updated.
    pub sort: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogSearchResult {
    pub projects: Vec<CatalogProject>,
    pub total_hits: Option<usize>,
    /// Game versions supported by the provider, used to populate filter menus.
    pub available_game_versions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogVersionsRequest {
    pub request_key: String,
    pub provider: CatalogProvider,
    pub project_id: String,
    pub kind: String,
    pub game_version: String,
    pub loader: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogDetailsRequest {
    pub request_key: String,
    pub provider: CatalogProvider,
    pub project_id: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogGalleryImage {
    pub url: String,
    pub title: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogProjectDetails {
    pub provider: CatalogProvider,
    pub project_id: String,
    pub title: String,
    pub summary: String,
    /// Markdown for Modrinth and HTML for CurseForge. The UI parses this into
    /// safe text blocks and displays allow-listed images separately.
    pub body: String,
    pub website_url: Option<String>,
    pub gallery: Vec<CatalogGalleryImage>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogAutoInstallRequest {
    pub provider: CatalogProvider,
    pub project_id: String,
    pub project_title: String,
    pub kind: String,
    pub icon_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogProject {
    pub provider: CatalogProvider,
    pub project_id: String,
    pub kind: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub follows: u64,
    pub published: String,
    pub updated: String,
    pub categories: Vec<String>,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub environment: String,
    /// Whether the current client liked this project (Custom Modpacks).
    pub liked: bool,
    /// Latest version label for custom modpacks.
    pub version: Option<String>,
    /// Release channel of the latest custom modpack version.
    pub version_type: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogVersion {
    pub id: String,
    pub name: String,
    pub version_number: String,
    pub file_name: String,
    pub download_url: String,
    pub sha1: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub published: String,
    /// Last update timestamp when the provider exposes it; falls back to published.
    pub updated: String,
    /// Provider release channel: release, beta, or alpha.
    pub version_type: String,
    pub downloads: u64,
}

#[derive(Clone, Debug)]
pub struct CatalogInstallRequest {
    pub provider: CatalogProvider,
    pub project_id: String,
    pub project_title: String,
    pub kind: String,
    pub version: CatalogVersion,
}

pub async fn search(
    client: &HttpClient,
    layout: &Layout,
    request: &CatalogSearchRequest,
) -> Result<CatalogSearchResult> {
    match request.provider {
        CatalogProvider::Modrinth => search_modrinth(client.inner(), request).await,
        CatalogProvider::CurseForge => search_curseforge(client.inner(), request).await,
        CatalogProvider::Custom => {
            crate::custom_modpacks::search_custom_modpacks(client.inner(), layout, request).await
        }
        CatalogProvider::CustomMine => {
            crate::custom_modpacks::search_my_custom_modpacks(client.inner(), layout, request).await
        }
        CatalogProvider::Horizon => crate::horizon::search(client.inner(), request).await,
    }
}

pub async fn versions(
    client: &HttpClient,
    layout: &Layout,
    request: &CatalogVersionsRequest,
) -> Result<Vec<CatalogVersion>> {
    validate_project_id(&request.project_id)?;

    match request.provider {
        CatalogProvider::Modrinth => get_modrinth_versions(client.inner(), request).await,
        CatalogProvider::CurseForge => get_curseforge_versions(client.inner(), request).await,
        CatalogProvider::Custom | CatalogProvider::CustomMine => {
            crate::custom_modpacks::custom_modpack_versions(client.inner(), layout, request).await
        }
        CatalogProvider::Horizon => crate::horizon::versions(client.inner(), request).await,
    }
}

pub async fn details(
    client: &HttpClient,
    layout: &Layout,
    request: &CatalogDetailsRequest,
) -> Result<CatalogProjectDetails> {
    validate_project_id(&request.project_id)?;

    match request.provider {
        CatalogProvider::Modrinth => get_modrinth_details(client.inner(), request).await,
        CatalogProvider::CurseForge => get_curseforge_details(client.inner(), request).await,
        CatalogProvider::Custom | CatalogProvider::CustomMine => {
            crate::custom_modpacks::custom_modpack_details(client.inner(), layout, request).await
        }
        CatalogProvider::Horizon => crate::horizon::details(client.inner(), request).await,
    }
}

async fn search_modrinth(
    client: &Client,
    request: &CatalogSearchRequest,
) -> Result<CatalogSearchResult> {
    let mut facets: Vec<Vec<String>> = Vec::new();
    let project_type = match request.kind.as_str() {
        "mods" => Some("project_type:mod"),
        "modpacks" => Some("project_type:modpack"),
        "resourcepacks" => Some("project_type:resourcepack"),
        "datapacks" => Some("all_project_types:datapack"),
        "shaders" => Some("project_type:shader"),
        _ => Some("project_type:mod"),
    };
    if let Some(value) = project_type {
        facets.push(vec![value.to_owned()]);
    }
    if !request.game_version.trim().is_empty() {
        facets.push(vec![format!("versions:{}", request.game_version.trim())]);
    }
    if matches!(request.kind.as_str(), "mods" | "modpacks") {
        let loader = normalized_loader(&request.loader);
        if !loader.is_empty() {
            facets.push(vec![format!("categories:{loader}")]);
        }
    } else if request.kind == "shaders" {
        let loader = normalized_shader_loader(&request.loader);
        if !loader.is_empty() {
            facets.push(vec![format!("categories:{loader}")]);
        }
    }
    let environment = normalized_environment(&request.environment);
    if !environment.is_empty() {
        facets.push(vec![format!("environment:{environment}")]);
    }

    let limit = request.limit.clamp(1, 100);
    let offset = request.offset.min(usize::MAX / 2);
    let index = match request.sort.as_str() {
        "downloads" => "downloads",
        "published" => "newest",
        "updated" => "updated",
        _ => "relevance",
    };
    let mut query = client.get(format!("{MODRINTH_API}/search")).query(&[
        ("limit", limit.to_string()),
        ("offset", offset.to_string()),
        ("index", index.to_owned()),
    ]);
    if !request.query.trim().is_empty() {
        query = query.query(&[("query", request.query.trim())]);
    }
    if !facets.is_empty() {
        query = query.query(&[("facets", serde_json::to_string(&facets)?)]);
    }

    let response: Value = query
        .send()
        .await
        .context("could not connect to Modrinth")?
        .error_for_status()
        .context("Modrinth rejected the search request")?
        .json()
        .await
        .context("Modrinth returned invalid search data")?;

    let hits = response
        .get("hits")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("Modrinth response does not contain a hits array"))?;
    let total_hits = response
        .get("total_hits")
        .and_then(Value::as_u64)
        .map(|value| value as usize);

    let mut projects: Vec<CatalogProject> = Vec::with_capacity(hits.len());
    projects.extend(hits.iter().filter_map(|hit| {
        let project_id = string(hit, &["project_id", "id"])?;
        let title = string(hit, &["title", "name"])?;
        let published = string(hit, &["date_created", "dateCreated"]).unwrap_or_default();
        let updated =
            string(hit, &["date_modified", "dateModified"]).unwrap_or_else(|| published.clone());
        let mut project_loaders = strings(hit, &["loaders"]);
        if request.kind == "shaders" {
            let mut candidates = strings(hit, &["categories"]);
            candidates.extend(strings(hit, &["display_categories"]));
            candidates.extend(project_loaders);
            project_loaders = candidates
                .into_iter()
                .filter_map(|value| {
                    let normalized = normalized_shader_loader(&value);
                    (!normalized.is_empty()).then_some(normalized)
                })
                .collect();
            project_loaders.sort();
            project_loaders.dedup();
        }
        Some(CatalogProject {
            provider: CatalogProvider::Modrinth,
            project_id,
            kind: normalize_catalog_kind(
                string(hit, &["project_type", "projectType"]).as_deref(),
                &request.kind,
            ),
            title,
            author: string(hit, &["author", "username"]).unwrap_or_else(|| "Unknown".into()),
            description: string(hit, &["description", "summary"]).unwrap_or_default(),
            icon_url: string(hit, &["icon_url", "iconUrl"]).filter(|value| !value.is_empty()),
            downloads: number(hit, &["downloads"]),
            follows: number(hit, &["follows"]),
            published,
            updated,
            categories: strings(hit, &["display_categories", "categories"]),
            game_versions: strings(hit, &["versions", "game_versions"]),
            loaders: project_loaders,
            environment: environment_label(
                hit.get("environment")
                    .and_then(Value::as_array)
                    .and_then(|values| values.first())
                    .and_then(Value::as_str)
                    .unwrap_or(""),
            ),
            liked: false,
            version: None,
            version_type: None,
        })
    }));
    sort_catalog_projects(&mut projects, &request.sort);
    Ok(CatalogSearchResult {
        projects,
        total_hits,
        available_game_versions: Vec::new(),
    })
}

async fn search_curseforge(
    client: &Client,
    request: &CatalogSearchRequest,
) -> Result<CatalogSearchResult> {
    let class_id = curseforge_class_id(&request.kind);
    let url = format!("{}/mods/search", CURSEFORGE_PROXY_API.trim_end_matches('/'));
    let mut params = vec![
        ("gameId", "432".to_owned()),
        ("classId", class_id.to_owned()),
        ("pageSize", "50".to_owned()),
        ("index", request.offset.to_string()),
        (
            "sortField",
            match request.sort.as_str() {
                "downloads" => "6".to_owned(),
                "updated" => "3".to_owned(),
                "published" => "11".to_owned(),
                _ => "1".to_owned(),
            },
        ),
        ("sortOrder", "desc".to_owned()),
    ];
    if !request.query.trim().is_empty() {
        params.push(("searchFilter", request.query.trim().to_owned()));
    }
    if !request.game_version.trim().is_empty() {
        params.push(("gameVersion", request.game_version.trim().to_owned()));
    }
    // CurseForge only accepts modLoaderType when gameVersion is also supplied.
    if matches!(request.kind.as_str(), "mods" | "modpacks")
        && !request.game_version.trim().is_empty()
        && let Some(loader_id) = curseforge_loader_id(&request.loader)
    {
        params.push(("modLoaderType", loader_id.to_owned()));
    }

    // CurseForge caps pageSize at 50. Fetch up to 100 projects for one UI
    // page in two requests, retaining the provider's totalCount for paging.
    let requested = request.limit.clamp(1, 100);
    let mut raw_items: Vec<Value> = Vec::with_capacity(requested);
    let mut total_hits = None;
    let mut next_offset = request.offset;
    while raw_items.len() < requested {
        let chunk_size = (requested - raw_items.len()).min(50);
        let mut page_params = params.clone();
        if let Some((_, page_size)) = page_params.iter_mut().find(|(key, _)| *key == "pageSize") {
            *page_size = chunk_size.to_string();
        }
        if let Some((_, index)) = page_params.iter_mut().find(|(key, _)| *key == "index") {
            *index = next_offset.to_string();
        }
        let response = curseforge_get_json_with_retry(
            client,
            &url,
            &page_params,
            "could not connect to the CurseForge proxy",
            "CurseForge proxy rejected the search request",
            "CurseForge proxy returned invalid search data",
        )
        .await?;
        if total_hits.is_none() {
            total_hits = response
                .get("pagination")
                .and_then(|pagination| pagination.get("totalCount"))
                .and_then(Value::as_u64)
                .map(|value| value as usize);
        }
        let data = response
            .get("data")
            .or_else(|| response.get("results"))
            .and_then(Value::as_array)
            .or_else(|| response.as_array())
            .ok_or_else(|| anyhow!("CurseForge response does not contain a data array"))?;
        let received = data.len();
        raw_items.extend(data.iter().cloned());
        next_offset += received;
        if received < chunk_size {
            break;
        }
    }

    let mut projects: Vec<CatalogProject> = Vec::with_capacity(raw_items.len());
    projects.extend(raw_items.iter().filter_map(|item| {
        let project_id = string(item, &["id", "projectId"])?;
        let title = string(item, &["name", "title"])?;
        let published = string(
            item,
            &[
                "dateReleased",
                "date_released",
                "dateCreated",
                "date_created",
                "datePublished",
            ],
        )
        .unwrap_or_default();
        let updated = string(item, &["dateModified", "date_modified", "lastUpdated"])
            .unwrap_or_else(|| published.clone());
        let author = item
            .get("authors")
            .and_then(Value::as_array)
            .and_then(|authors| authors.first())
            .and_then(|author| string(author, &["name", "username"]));
        let icon_url = item
            .get("logo")
            .and_then(|logo| string(logo, &["url"]))
            .or_else(|| string(item, &["iconUrl", "logoUrl"]));
        let summary = item
            .get("links")
            .and_then(|links| string(links, &["summary"]))
            .or_else(|| string(item, &["summary", "description"]))
            .unwrap_or_default();
        let mut game_versions = Vec::new();
        let mut loaders = Vec::new();
        let mut tags = strings(item, &["gameVersions"]);
        if request.kind == "shaders" {
            tags.extend(strings(item, &["loaders"]));
            tags.extend(strings(item, &["modLoaders"]));
            if let Some(categories) = item.get("categories").and_then(Value::as_array) {
                tags.extend(
                    categories
                        .iter()
                        .filter_map(|category| string(category, &["name", "slug"])),
                );
            }
        }
        for tag in tags {
            if request.kind == "shaders" {
                let loader = normalized_shader_loader(&tag);
                if !loader.is_empty() && !loaders.contains(&loader) {
                    loaders.push(loader);
                } else if looks_like_minecraft_version(&tag) && !game_versions.contains(&tag) {
                    game_versions.push(tag);
                }
            } else {
                let loader = normalized_loader(&tag);
                if !loader.is_empty() && loader != "minecraft" {
                    if !loaders.contains(&loader) {
                        loaders.push(loader);
                    }
                } else if looks_like_minecraft_version(&tag) && !game_versions.contains(&tag) {
                    game_versions.push(tag);
                }
            }
        }
        Some(CatalogProject {
            provider: CatalogProvider::CurseForge,
            project_id,
            kind: request.kind.clone(),
            title,
            author: author.unwrap_or_else(|| "Unknown".into()),
            description: summary,
            icon_url,
            downloads: number(item, &["downloadCount", "downloads"]),
            follows: number(item, &["thumbsUpCount", "likes", "follows"]),
            published,
            updated,
            categories: item
                .get("categories")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|category| string(category, &["name", "slug"]))
                        .take(4)
                        .collect()
                })
                .unwrap_or_default(),
            game_versions,
            loaders,
            // CurseForge search does not publish a reliable client/server flag.
            environment: "Unknown".into(),
            liked: false,
            version: None,
            version_type: None,
        })
    }));

    if request.kind == "shaders" && !request.loader.trim().is_empty() {
        let wanted = normalized_shader_loader(&request.loader);
        // Some CurseForge search payloads omit shader-loader tags entirely.
        // Apply the client-side filter only when the current response actually
        // contains this metadata; otherwise keep results instead of returning
        // a misleading empty catalog.
        if projects.iter().any(|project| !project.loaders.is_empty()) {
            projects.retain(|project| project.loaders.iter().any(|loader| loader == &wanted));
        }
    }
    sort_catalog_projects(&mut projects, &request.sort);
    Ok(CatalogSearchResult {
        projects,
        total_hits,
        available_game_versions: Vec::new(),
    })
}

fn sort_catalog_projects(projects: &mut [CatalogProject], sort: &str) {
    match sort {
        "downloads" => projects.sort_by(|left, right| right.downloads.cmp(&left.downloads)),
        "published" => projects.sort_by(|left, right| right.published.cmp(&left.published)),
        "updated" => projects.sort_by(|left, right| right.updated.cmp(&left.updated)),
        _ => {}
    }
}

async fn get_modrinth_details(
    client: &Client,
    request: &CatalogDetailsRequest,
) -> Result<CatalogProjectDetails> {
    let response: Value = client
        .get(format!("{MODRINTH_API}/project/{}", request.project_id))
        .send()
        .await
        .context("could not load the Modrinth project page")?
        .error_for_status()
        .context("Modrinth rejected the project details request")?
        .json()
        .await
        .context("Modrinth returned invalid project details")?;

    let slug = string(&response, &["slug"]).unwrap_or_else(|| request.project_id.clone());
    let section = match request.kind.as_str() {
        "resourcepacks" => "resourcepack",
        "datapacks" => "datapack",
        "shaders" => "shader",
        "modpacks" => "modpack",
        _ => "mod",
    };
    let mut gallery = response
        .get("gallery")
        .and_then(Value::as_array)
        .map(|images| {
            images
                .iter()
                .filter_map(|image| {
                    let url = string(image, &["url"])?;
                    let parsed = Url::parse(&url).ok()?;
                    if parsed.scheme() != "https" || parsed.host_str() != Some("cdn.modrinth.com") {
                        return None;
                    }
                    Some(CatalogGalleryImage {
                        url,
                        title: string(image, &["title"]).unwrap_or_default(),
                        description: string(image, &["description"]).unwrap_or_default(),
                    })
                })
                .take(12)
                .collect()
        })
        .unwrap_or_default();
    let body = string(&response, &["body"]).unwrap_or_default();
    append_description_images(&mut gallery, &body, CatalogProvider::Modrinth);

    Ok(CatalogProjectDetails {
        provider: CatalogProvider::Modrinth,
        project_id: request.project_id.clone(),
        title: string(&response, &["title", "name"]).unwrap_or_else(|| request.project_id.clone()),
        summary: string(&response, &["description", "summary"]).unwrap_or_default(),
        body,
        website_url: Some(format!("https://modrinth.com/{section}/{slug}")),
        gallery,
    })
}

async fn get_curseforge_details(
    client: &Client,
    request: &CatalogDetailsRequest,
) -> Result<CatalogProjectDetails> {
    let base = CURSEFORGE_PROXY_API.trim_end_matches('/');

    // Project metadata and the full HTML description are separate proxy calls.
    // Fetch them concurrently so the page does not wait for one request before
    // starting the other (the description endpoint is often the slower one).
    let metadata_url = format!("{base}/mods/{}", request.project_id);
    let description_url = format!("{base}/mods/{}/description", request.project_id);
    let empty_params: [(&str, &str); 0] = [];
    let description_params = [("raw", "true")];
    let metadata_request = curseforge_get_json_with_retry(
        client,
        &metadata_url,
        &empty_params,
        "could not load the CurseForge project page through the proxy",
        "CurseForge proxy rejected the project details request",
        "CurseForge proxy returned invalid project details",
    );
    let description_request = curseforge_get_json_with_retry(
        client,
        &description_url,
        &description_params,
        "could not load the CurseForge description through the proxy",
        "CurseForge proxy rejected the mod description request",
        "CurseForge proxy returned invalid mod description data",
    );
    let (metadata_response, description_response) =
        tokio::join!(metadata_request, description_request);

    let response = metadata_response?;
    let data = response.get("data").unwrap_or(&response);

    let mut gallery = data
        .get("screenshots")
        .and_then(Value::as_array)
        .map(|images| {
            images
                .iter()
                .filter_map(|image| {
                    let url = string(image, &["url"])?;
                    let parsed = Url::parse(&url).ok()?;
                    let host = parsed.host_str().unwrap_or_default();
                    if parsed.scheme() != "https"
                        || !matches!(
                            host,
                            "media.forgecdn.net"
                                | "mediafilez.forgecdn.net"
                                | "mediafiles.forgecdn.net"
                        )
                    {
                        return None;
                    }
                    Some(CatalogGalleryImage {
                        url,
                        title: string(image, &["title"]).unwrap_or_default(),
                        description: string(image, &["description"]).unwrap_or_default(),
                    })
                })
                .take(12)
                .collect()
        })
        .unwrap_or_default();

    let website_url = data
        .get("links")
        .and_then(|links| string(links, &["websiteUrl"]))
        .and_then(|value| {
            let parsed = Url::parse(&value).ok()?;
            matches!(
                parsed.host_str(),
                Some("curseforge.com" | "www.curseforge.com")
            )
            .then_some(value)
        });

    // The description endpoint is optional: a temporary proxy failure must not
    // make the metadata page or Versions tab unusable.
    let body = match description_response {
        Ok(payload) => payload
            .get("data")
            .and_then(Value::as_str)
            .or_else(|| payload.as_str())
            .unwrap_or_default()
            .to_owned(),
        Err(_) => String::new(),
    };
    append_description_images(&mut gallery, &body, CatalogProvider::CurseForge);

    Ok(CatalogProjectDetails {
        provider: CatalogProvider::CurseForge,
        project_id: request.project_id.clone(),
        title: string(data, &["name", "title"]).unwrap_or_else(|| request.project_id.clone()),
        summary: string(data, &["summary"]).unwrap_or_default(),
        body,
        website_url,
        gallery,
    })
}

async fn get_modrinth_versions(
    client: &Client,
    request: &CatalogVersionsRequest,
) -> Result<Vec<CatalogVersion>> {
    let mut url = Url::parse(&format!(
        "{MODRINTH_API}/project/{}/version",
        request.project_id
    ))?;
    if !request.game_version.trim().is_empty() {
        url.query_pairs_mut().append_pair(
            "game_versions",
            &serde_json::to_string(&vec![request.game_version.trim()])?,
        );
    }
    let loader = if request.kind == "shaders" {
        normalized_shader_loader(&request.loader)
    } else {
        normalized_loader(&request.loader)
    };
    if !loader.is_empty() {
        url.query_pairs_mut()
            .append_pair("loaders", &serde_json::to_string(&vec![loader])?);
    }
    let response: Value = client
        .get(url)
        .send()
        .await
        .context("could not load Modrinth versions")?
        .error_for_status()
        .context("Modrinth rejected the versions request")?
        .json()
        .await
        .context("Modrinth returned invalid version data")?;
    let versions = response
        .as_array()
        .ok_or_else(|| anyhow!("Modrinth versions response is not an array"))?;

    let mut result = Vec::with_capacity(versions.len());
    for version in versions {
        let Some(id) = string(version, &["id"]) else {
            continue;
        };
        let Some(files) = version.get("files").and_then(Value::as_array) else {
            continue;
        };
        let file = files
            .iter()
            .find(|file| file.get("primary").and_then(Value::as_bool) == Some(true))
            .or_else(|| files.first());
        let Some(file) = file else { continue };
        let Some(file_name) = string(file, &["filename", "fileName"]) else {
            continue;
        };
        let Some(download_url) = string(file, &["url", "downloadUrl"]) else {
            continue;
        };
        let published = string(version, &["date_published"]).unwrap_or_default();
        let updated = string(version, &["date_updated"]).unwrap_or_else(|| published.clone());
        result.push(CatalogVersion {
            id,
            name: string(version, &["name"]).unwrap_or_else(|| {
                string(version, &["version_number"]).unwrap_or_else(|| "Version".into())
            }),
            version_number: string(version, &["version_number"]).unwrap_or_default(),
            file_name,
            download_url,
            sha1: file
                .get("hashes")
                .and_then(|hashes| string(hashes, &["sha1"])),
            sha256: file
                .get("hashes")
                .and_then(|hashes| string(hashes, &["sha256"])),
            size: file.get("size").and_then(Value::as_u64),
            game_versions: strings(version, &["game_versions"]),
            loaders: strings(version, &["loaders"]),
            published,
            updated,
            version_type: normalize_release_type(string(version, &["version_type"]).as_deref()),
            downloads: number(version, &["downloads"]),
        });
    }
    Ok(result)
}

/// Parse a server-proxied CurseForge response while preserving the upstream
/// error body. A status-only error hides validation messages returned by the
/// gateway, making configuration problems impossible to diagnose from the UI.
async fn curseforge_json(
    response: reqwest::Response,
    rejected_context: &str,
    invalid_json_context: &str,
) -> Result<Value> {
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let body = body.trim();
        let mut chars = body.chars();
        let excerpt: String = chars.by_ref().take(1_200).collect();
        if excerpt.is_empty() {
            bail!("{rejected_context}: HTTP {status} (empty response body)");
        }
        let suffix = if chars.next().is_some() { "…" } else { "" };
        bail!("{rejected_context}: HTTP {status}: {excerpt}{suffix}");
    }

    response
        .json()
        .await
        .context(invalid_json_context.to_owned())
}

/// Sends a GET request to the CurseForge proxy and retries HTTP 429 (honoring
/// `Retry-After`) and transient 502/503/504 responses up to 3 times.
async fn curseforge_get_json_with_retry(
    client: &Client,
    url: &str,
    params: &[(impl AsRef<str>, impl AsRef<str>)],
    connect_context: &str,
    rejected_context: &str,
    invalid_json_context: &str,
) -> Result<Value> {
    let mut next_delay: Option<std::time::Duration> = None;
    for attempt in 0..=3 {
        if attempt > 0 {
            let sleep_for = next_delay
                .take()
                .unwrap_or_else(|| std::time::Duration::from_millis(500 << attempt));
            tokio::time::sleep(sleep_for).await;
        }
        let mut req = client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json");
        if !params.is_empty() {
            let pairs: Vec<(&str, &str)> = params
                .iter()
                .map(|(k, v)| (k.as_ref(), v.as_ref()))
                .collect();
            req = req.query(&pairs);
        }
        let response = match req.send().await {
            Ok(resp) => resp,
            Err(err) => {
                if attempt == 3 {
                    return Err(err).context(connect_context.to_owned());
                }
                continue;
            }
        };
        let status = response.status();
        if attempt < 3
            && (status == reqwest::StatusCode::TOO_MANY_REQUESTS
                || matches!(
                    status,
                    reqwest::StatusCode::BAD_GATEWAY
                        | reqwest::StatusCode::SERVICE_UNAVAILABLE
                        | reqwest::StatusCode::GATEWAY_TIMEOUT
                ))
        {
            next_delay = if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                stl_fetch::parse_retry_after(response.headers())
            } else {
                None
            };
            continue;
        }
        return curseforge_json(response, rejected_context, invalid_json_context).await;
    }
    bail!("{rejected_context}: exhausted retries")
}

async fn get_curseforge_versions(
    client: &Client,
    request: &CatalogVersionsRequest,
) -> Result<Vec<CatalogVersion>> {
    let base = CURSEFORGE_PROXY_API.trim_end_matches('/');
    let url = format!("{base}/mods/{}/files", request.project_id);
    const MAX_FILES: usize = 10_000;

    let requested_loader = if request.kind == "shaders" {
        normalized_shader_loader(&request.loader)
    } else {
        normalized_loader(&request.loader)
    };
    // Get Mod Files does not include a loader field in its File response. Query
    // the official mod-loader filter and merge by file id for mods. Shaderpack
    // files use a separate loader taxonomy (Iris/OptiFine/Canvas), not the
    // ModLoaderType enum, so fetch them once with Any and infer only from the
    // shader-loader tags actually present in the response.
    let loader_queries: Vec<(&str, &str)> = if matches!(
        request.kind.as_str(),
        "shaders" | "modpacks" | "resourcepacks" | "datapacks"
    ) {
        // Do NOT pass modLoaderType=0 for non-mod projects; CurseForge treats
        // modLoaderType=0 as a strict "Any" filter that excludes Fabric/Forge
        // modpacks and returns an empty array.
        vec![("", "")]
    } else if !requested_loader.is_empty() {
        vec![(
            requested_loader.as_str(),
            curseforge_loader_id(&requested_loader).unwrap_or("0"),
        )]
    } else {
        vec![
            ("forge", "1"),
            ("cauldron", "2"),
            ("liteloader", "3"),
            ("fabric", "4"),
            ("quilt", "5"),
            ("neoforge", "6"),
            ("any", "0"),
        ]
    };

    let mut files: Vec<(Value, Vec<String>)> = Vec::with_capacity(64);
    let mut positions: HashMap<String, usize> = HashMap::with_capacity(64);

    for (query_loader, loader_id) in loader_queries {
        let mut index = 0usize;
        let mut total_count: Option<usize> = None;
        let mut query_file_count = 0usize;

        loop {
            let mut params = vec![("pageSize", "50".to_owned()), ("index", index.to_string())];
            if !loader_id.is_empty() {
                params.push(("modLoaderType", loader_id.to_owned()));
            }
            if !request.game_version.trim().is_empty() {
                params.push(("gameVersion", request.game_version.trim().to_owned()));
            }

            let response = curseforge_get_json_with_retry(
                client,
                &url,
                &params,
                "could not load CurseForge versions",
                "CurseForge proxy rejected the versions request",
                "CurseForge proxy returned invalid version data",
            )
            .await?;
            let page = response
                .get("data")
                .and_then(Value::as_array)
                .or_else(|| response.as_array())
                .ok_or_else(|| {
                    anyhow!("CurseForge versions response does not contain a data array")
                })?;
            let page_len = page.len();
            if let Some(total) = response
                .get("pagination")
                .and_then(|pagination| pagination.get("totalCount"))
                .and_then(Value::as_u64)
            {
                total_count = Some(total as usize);
            }

            for file in page {
                let Some(id) = string(file, &["id", "fileId"]) else {
                    continue;
                };
                if !id.chars().all(|character| character.is_ascii_digit()) {
                    continue;
                }
                query_file_count += 1;
                if let Some(position) = positions.get(&id).copied() {
                    let (_, loaders) = &mut files[position];
                    if !loaders.iter().any(|loader| loader == query_loader) {
                        loaders.push(query_loader.to_owned());
                    }
                } else {
                    positions.insert(id, files.len());
                    files.push((file.clone(), vec![query_loader.to_owned()]));
                }
            }

            if page_len == 0
                || request.request_key.starts_with("modpack:")
                || query_file_count >= MAX_FILES
                || total_count.is_some_and(|total| query_file_count >= total)
                || (total_count.is_none() && page_len < 50)
            {
                break;
            }
            index += 50;
            if index + 50 > MAX_FILES {
                break;
            }
        }
    }

    let mut result = Vec::with_capacity(files.len());
    for (file, queried_loaders) in files {
        if file.get("isAvailable").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        let Some(id) = string(&file, &["id", "fileId"]) else {
            continue;
        };
        let Some(file_name) = string(&file, &["fileName", "filename"]) else {
            continue;
        };
        let name = string(&file, &["displayName", "name"]).unwrap_or_else(|| file_name.clone());
        let sha1 = file
            .get("hashes")
            .and_then(Value::as_array)
            .and_then(|hashes| {
                hashes
                    .iter()
                    .find(|hash| hash.get("algo").and_then(Value::as_u64) == Some(1))
                    .and_then(|hash| string(hash, &["value"]))
            });
        let mut raw_game_versions = strings(&file, &["gameVersions"]);
        if raw_game_versions.is_empty() {
            raw_game_versions = file
                .get("sortableGameVersions")
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| string(value, &["gameVersionName", "gameVersion"]))
                        .collect()
                })
                .unwrap_or_default();
        }
        let mut game_versions = Vec::new();
        let mut detected_loaders = Vec::new();
        for tag in raw_game_versions {
            let normalized = if request.kind == "shaders" {
                normalized_shader_loader(&tag)
            } else {
                normalized_loader(&tag)
            };
            if !normalized.is_empty()
                && normalized != "minecraft"
                && !detected_loaders.contains(&normalized)
            {
                detected_loaders.push(normalized);
            } else if looks_like_minecraft_version(&tag) && !game_versions.contains(&tag) {
                game_versions.push(tag);
            }
        }
        if request.kind == "shaders" {
            for loader in strings(&file, &["shaderLoaders", "shader_loaders", "loaders"]) {
                let normalized = normalized_shader_loader(&loader);
                if !normalized.is_empty() && !detected_loaders.contains(&normalized) {
                    detected_loaders.push(normalized);
                }
            }
        } else {
            // Some proxy versions or future API variants may add an explicit
            // per-file loader value. It takes precedence over inferred query tags.
            let loader_value = file.get("modLoader").or_else(|| file.get("modLoaderType"));
            let file_loader = loader_value
                .and_then(Value::as_u64)
                .and_then(curseforge_mod_loader_name)
                .map(str::to_owned)
                .or_else(|| loader_value.and_then(Value::as_str).map(normalized_loader))
                .filter(|loader| !loader.is_empty());
            if let Some(loader) = file_loader {
                detected_loaders.clear();
                detected_loaders.push(loader);
            } else {
                for loader in queried_loaders {
                    if !loader.is_empty() && !detected_loaders.contains(&loader) {
                        detected_loaders.push(loader);
                    }
                }
            }
            strip_any_when_specific_loader_present(&mut detected_loaders);
        }

        let published = string(&file, &["fileDate", "datePublished"]).unwrap_or_default();
        let updated =
            string(&file, &["dateUpdated", "date_updated"]).unwrap_or_else(|| published.clone());
        result.push(CatalogVersion {
            id: id.clone(),
            name: name.clone(),
            version_number: name,
            file_name,
            // The proxy streams the file so the API key remains server-side.
            download_url: format!("{base}/mods/{}/files/{id}/download", request.project_id),
            sha1,
            sha256: None,
            size: file.get("fileLength").and_then(Value::as_u64),
            game_versions,
            loaders: detected_loaders,
            published,
            updated,
            version_type: match number(&file, &["releaseType"]) {
                2 => "beta".into(),
                3 => "alpha".into(),
                _ => "release".into(),
            },
            downloads: number(&file, &["downloadCount", "downloads"]),
        });
    }
    Ok(result)
}

fn curseforge_mod_loader_name(value: u64) -> Option<&'static str> {
    match value {
        0 => Some("any"),
        1 => Some("forge"),
        2 => Some("cauldron"),
        3 => Some("liteloader"),
        4 => Some("fabric"),
        5 => Some("quilt"),
        6 => Some("neoforge"),
        _ => None,
    }
}

fn strip_any_when_specific_loader_present(loaders: &mut Vec<String>) {
    if loaders.iter().any(|l| l != "any") {
        loaders.retain(|l| l != "any");
    }
}

pub(crate) fn release_channel_priority(value: &str) -> u8 {
    match value {
        "release" => 2,
        "beta" => 1,
        "alpha" => 0,
        _ => 2,
    }
}

fn normalize_release_type(value: Option<&str>) -> String {
    match value
        .unwrap_or("release")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "alpha" => "alpha".into(),
        "beta" => "beta".into(),
        _ => "release".into(),
    }
}

fn append_description_images(
    gallery: &mut Vec<CatalogGalleryImage>,
    body: &str,
    provider: CatalogProvider,
) {
    for url in extract_description_image_urls(body) {
        let Ok(parsed) = Url::parse(&url) else {
            continue;
        };
        let host = parsed.host_str().unwrap_or_default();
        let allowed = parsed.scheme() == "https"
            && match provider {
                CatalogProvider::Modrinth => host == "cdn.modrinth.com",
                CatalogProvider::Custom | CatalogProvider::CustomMine => host == "api.stserver.ru",
                CatalogProvider::Horizon => {
                    matches!(
                        host,
                        "horizon-rust.github.io"
                            | "raw.githubusercontent.com"
                            | "user-images.githubusercontent.com"
                            | "github.com"
                    ) || host.ends_with(".githubusercontent.com")
                        || host.ends_with(".github.io")
                }
                CatalogProvider::CurseForge => {
                    matches!(
                        host,
                        "media.forgecdn.net"
                            | "mediafilez.forgecdn.net"
                            | "mediafiles.forgecdn.net"
                            | "cdn.modrinth.com"
                            | "static-beta.curseforge.com"
                            | "dcvke.github.io"
                            | "raw.githubusercontent.com"
                            | "user-images.githubusercontent.com"
                            | "github.com"
                    ) || host.ends_with(".modrinth.com")
                        || host.ends_with(".githubusercontent.com")
                        || host.ends_with(".github.com")
                        || host.ends_with(".github.io")
                }
            };
        let is_svg = parsed
            .path()
            .rsplit_once('.')
            .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("svg"));
        if !allowed
            || is_svg
            || gallery.iter().any(|image| image.url == url)
            || gallery.len() >= 100
        {
            continue;
        }
        gallery.push(CatalogGalleryImage {
            url,
            title: "Description image".into(),
            description: String::new(),
        });
    }
}

fn extract_description_image_urls(body: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut rest = body;

    // Markdown images: ![alt text](https://...)
    while let Some(start) = rest.find("![") {
        let candidate = &rest[start + 2..];
        let Some(close_alt) = candidate.find("](") else {
            break;
        };
        let after = &candidate[close_alt + 2..];
        let Some(close_url) = after.find(')') else {
            break;
        };
        let url = after[..close_url]
            .trim()
            .trim_matches('<')
            .trim_matches('>')
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .trim_matches(|character| character == '"' || character == '\'');
        if !url.is_empty() && !urls.iter().any(|existing| existing == url) {
            urls.push(url.to_owned());
        }
        let advance = start + 2 + close_alt + 2 + close_url + 1;
        rest = &rest[advance..];
    }

    // HTML images: locate <img ... src="..."> tags without accepting arbitrary markup.
    // Lowercase the body once and reuse matching offsets instead of re-allocating
    // a lowercased copy for every `<img` tag.
    let lower_body = body.to_ascii_lowercase();
    let mut html = body;
    let mut lower_html = lower_body.as_str();
    while let Some(start) = lower_html.find("<img") {
        let candidate = &html[start..];
        let Some(end) = candidate.find('>') else {
            break;
        };
        let tag = &candidate[..=end];
        let lower_tag = &lower_html[start..=start + end];
        for attribute in ["src", "data-src", "data-original"] {
            if let Some(url) = html_attribute(tag, lower_tag, attribute)
                && !urls.iter().any(|existing| existing == &url)
            {
                urls.push(url);
            }
        }
        let advance = end + 1;
        html = &candidate[advance..];
        lower_html = &lower_html[start + advance..];
    }
    urls
}

fn html_attribute(tag: &str, lower_tag: &str, attribute: &str) -> Option<String> {
    let mut search_from = 0;
    let value_start = loop {
        let offset = lower_tag[search_from..].find(attribute)?;
        let start = search_from + offset;
        let end = start + attribute.len();
        let boundary = start == 0 || lower_tag.as_bytes()[start - 1].is_ascii_whitespace();
        if boundary && lower_tag[end..].starts_with('=') {
            break end + 1;
        }
        search_from = end;
    };
    let raw = &tag[value_start..];
    let trimmed = raw.trim_start();
    let value_offset = value_start + (raw.len() - trimmed.len());
    let quote = trimmed.chars().next()?;
    if quote == '"' || quote == '\'' {
        let rest = &tag[value_offset + quote.len_utf8()..];
        let end = rest.find(quote)?;
        Some(rest[..end].replace("&amp;", "&"))
    } else {
        let end = trimmed
            .find(|character: char| character.is_whitespace() || character == '>')
            .unwrap_or(trimmed.len());
        Some(trimmed[..end].replace("&amp;", "&"))
    }
}

// The instance id is carried in the command, not in the repository metadata.
// Keep it out of CatalogInstallRequest so that API response data cannot select a path.
pub async fn install_for_instance(
    layout: &Layout,
    index: Arc<FileIndex>,
    client: HttpClient,
    instance_id: String,
    request: CatalogInstallRequest,
    progress: Arc<Progress>,
    cancel: CancellationToken,
) -> Result<()> {
    if cancel.is_cancelled() {
        bail!("cancelled");
    }
    validate_project_id(&request.project_id)?;
    if !is_plain_name(&instance_id) {
        bail!("invalid instance id");
    }
    let horizon_catalog = request.provider == CatalogProvider::Horizon;
    let (content_directory, extensions, requires_mod_loader) = match request.kind.as_str() {
        "mods" if horizon_catalog => ("horizon-mods", &["hmod"][..], false),
        "mods" => ("mods", &["jar"][..], true),
        "shaders" if horizon_catalog => ("shaderpacks", &["hshader", "zip"][..], false),
        "shaders" => ("shaderpacks", &["zip"][..], false),
        "resourcepacks" => ("resourcepacks", &["zip"][..], false),
        _ => bail!(
            "only mods, shaderpacks, and resource packs can currently be installed from this catalog"
        ),
    };
    let instance = crate::instance::load(layout, &instance_id)?;
    if instance.version.is_empty() {
        bail!("the selected instance has no Minecraft version");
    }
    if !request
        .version
        .game_versions
        .iter()
        .any(|version| version == &instance.version)
    {
        bail!(
            "could not verify that this catalog file supports Minecraft {}",
            instance.version
        );
    }
    if horizon_catalog && instance.loader.kind() != crate::instance::LoaderKind::Horizon {
        bail!("Horizon catalog files require a Horizon instance");
    }
    if requires_mod_loader {
        let selected_loader = loader_for_instance(&instance.loader);
        if matches!(selected_loader.as_str(), "minecraft" | "horizon") {
            bail!("mod installation requires a Fabric, Forge, or NeoForge instance");
        }
        if !request.version.loaders.iter().any(|loader| {
            let loader = normalized_loader(loader);
            loader == selected_loader || loader == "any"
        }) {
            bail!("could not verify that this mod version supports the instance's mod loader");
        }
    }

    let filename = if horizon_catalog && request.kind == "mods" {
        // Horizon's own launcher stores mods as horizon-mods/<id>.hmod and
        // enables them through horizon-mods.txt.
        format!("{}.hmod", request.project_id)
    } else {
        extensions
            .iter()
            .find_map(|extension| safe_catalog_filename(&request.version.file_name, extension).ok())
            .ok_or_else(|| anyhow!("the selected catalog file has an invalid filename"))?
    };
    let destination_directory = layout.instance(&instance.id).join(content_directory);
    tokio::fs::create_dir_all(&destination_directory)
        .await
        .with_context(|| format!("cannot create the {content_directory} folder"))?;
    let destination = destination_directory.join(&filename);
    let destination_disabled = destination_directory.join(format!("{filename}.disabled"));
    if destination.exists() || destination_disabled.exists() {
        bail!("{filename} is already installed in this instance");
    }
    validate_download_url(request.provider, &request.version.download_url)?;

    let expected_sha256 = request.version.sha256.clone();
    let item = Item::new(
        request.version.download_url,
        destination.clone(),
        request.version.sha1.filter(|hash| is_sha1(hash)),
        request.version.size,
        false,
    );
    let downloader = stl_fetch::Downloader {
        client,
        concurrency: 1,
    };
    downloader
        .ensure(vec![item], index.clone(), false, progress, cancel)
        .await?;
    if let Some(expected) = expected_sha256.as_deref() {
        let check_path = destination.clone();
        let expected = expected.to_owned();
        let check = tokio::task::spawn_blocking(move || verify_sha256_file(&check_path, &expected))
            .await
            .unwrap_or_else(|error| Err(anyhow!("SHA-256 verification task failed: {error}")));
        if let Err(error) = check {
            let _ = tokio::fs::remove_file(&destination).await;
            return Err(error);
        }
    }
    if horizon_catalog && request.kind == "mods" {
        let destination_for_id = destination.clone();
        let fallback_id = request.project_id.clone();
        let mod_id = tokio::task::spawn_blocking(move || {
            crate::instance::horizon_mod_id_from_package(&destination_for_id, &fallback_id)
        })
        .await
        .unwrap_or_else(|_| request.project_id.clone());
        crate::instance::set_horizon_mod_enabled(&layout.instance(&instance.id), &mod_id, true)?;
    }
    let _ = tokio::task::spawn_blocking(move || index.save()).await;
    Ok(())
}

pub async fn install_latest_for_instance(
    layout: &Layout,
    index: Arc<FileIndex>,
    client: HttpClient,
    instance_id: String,
    request: CatalogAutoInstallRequest,
    progress: Arc<Progress>,
    cancel: CancellationToken,
) -> Result<()> {
    if cancel.is_cancelled() {
        bail!("cancelled");
    }
    validate_project_id(&request.project_id)?;
    let horizon_catalog = request.provider == CatalogProvider::Horizon;
    let requires_mod_loader = match request.kind.as_str() {
        "mods" => !horizon_catalog,
        "shaders" | "resourcepacks" => false,
        _ => bail!(
            "only mods, shaderpacks, and resource packs can currently be installed from this catalog"
        ),
    };
    if !is_plain_name(&instance_id) {
        bail!("invalid instance id");
    }
    let instance = crate::instance::load(layout, &instance_id)?;
    if instance.version.is_empty() {
        bail!("the selected instance has no Minecraft version");
    }
    let loader = loader_for_instance(&instance.loader);
    if horizon_catalog && instance.loader.kind() != crate::instance::LoaderKind::Horizon {
        bail!("Horizon catalog files require a Horizon instance");
    }
    if requires_mod_loader && matches!(loader.as_str(), "minecraft" | "horizon") {
        bail!("automatic mod installation requires a Fabric, Forge, or NeoForge instance");
    }

    let query_loader = if requires_mod_loader {
        loader.clone()
    } else {
        String::new()
    };
    let versions_req = CatalogVersionsRequest {
        request_key: format!("auto:{}:{}", request.provider.as_str(), request.project_id),
        provider: request.provider,
        project_id: request.project_id.clone(),
        kind: request.kind.clone(),
        game_version: instance.version.clone(),
        loader: query_loader,
    };
    let available = tokio::select! {
        _ = cancel.cancelled() => bail!("cancelled"),
        res = versions(&client, layout, &versions_req) => res?,
    };

    let selected = available
        .into_iter()
        .filter(|version| {
            let game_ok = version
                .game_versions
                .iter()
                .any(|value| value == &instance.version);
            let loader_ok = !requires_mod_loader
                || version.loaders.iter().any(|value| {
                    let value = normalized_loader(value);
                    value == loader || value == "any"
                });
            game_ok && loader_ok
        })
        // Prefer a stable release when one exists, then choose the most
        // recently updated file within that release channel.
        .max_by(|left, right| {
            release_channel_priority(&left.version_type)
                .cmp(&release_channel_priority(&right.version_type))
                .then_with(|| left.updated.cmp(&right.updated))
        })
        .ok_or_else(|| {
            if requires_mod_loader {
                anyhow!(
                    "no compatible version found for Minecraft {} with {}",
                    instance.version,
                    loader
                )
            } else {
                anyhow!(
                    "no compatible version found for Minecraft {}",
                    instance.version
                )
            }
        })?;

    install_for_instance(
        layout,
        index,
        client,
        instance_id,
        CatalogInstallRequest {
            provider: request.provider,
            project_id: request.project_id,
            project_title: request.project_title,
            kind: request.kind,
            version: selected,
        },
        progress,
        cancel,
    )
    .await
}

fn verify_sha256_file(path: &std::path::Path, expected: &str) -> Result<()> {
    use std::io::Read as _;
    let expected = expected.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("the selected catalog file has an invalid SHA-256 hash");
    }
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("cannot open downloaded file {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let actual = format!("{:x}", hasher.finalize());
    if actual != expected {
        bail!("the downloaded catalog file failed SHA-256 verification");
    }
    Ok(())
}

fn validate_project_id(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 128
        || !value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
    {
        bail!("invalid catalog project id");
    }
    Ok(())
}

pub(crate) fn validate_download_url(provider: CatalogProvider, value: &str) -> Result<()> {
    let url = Url::parse(value).context("invalid catalog download URL")?;
    if url.scheme() != "https" {
        bail!("catalog download URL must use HTTPS");
    }
    let host = url.host_str().unwrap_or_default();
    let allowed = match provider {
        CatalogProvider::Modrinth => host == "cdn.modrinth.com",
        CatalogProvider::CurseForge | CatalogProvider::Custom | CatalogProvider::CustomMine => {
            host == "api.stserver.ru"
        }
        CatalogProvider::Horizon => {
            host == "github.com"
                && url
                    .path()
                    .starts_with("/horizon-rust/horizon-mods/releases/download/")
        }
    };
    if !allowed {
        bail!(
            "download URL is not from the trusted {} host",
            provider.as_str()
        );
    }
    Ok(())
}

pub(crate) fn validate_image_url(value: &str) -> Result<()> {
    let url = Url::parse(value).context("invalid image URL")?;
    if url.scheme() != "https" {
        bail!("image URL must use HTTPS");
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let allowed = matches!(
        host.as_str(),
        "cdn.modrinth.com"
            | "media.forgecdn.net"
            | "mediafilez.forgecdn.net"
            | "mediafiles.forgecdn.net"
            | "raw.githubusercontent.com"
            | "avatars.githubusercontent.com"
            | "static-beta.curseforge.com"
            | "horizon-rust.github.io"
            | "api.stserver.ru"
    );
    if !allowed {
        bail!("image URL host is not allowed: {host}");
    }
    Ok(())
}

fn safe_catalog_filename(value: &str, extension: &str) -> Result<String> {
    let name = value.trim();
    let expected_suffix = format!(".{extension}");
    let lowercase_name = name.to_ascii_lowercase();
    if name.is_empty()
        || name.len() > 180
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name == "."
        || name == ".."
        || !lowercase_name.ends_with(expected_suffix.as_str())
        || name.chars().any(char::is_control)
    {
        bail!("the selected catalog file has an invalid {extension} filename");
    }
    Ok(name.to_owned())
}

fn is_sha1(value: &str) -> bool {
    value.len() == 40 && value.chars().all(|character| character.is_ascii_hexdigit())
}

fn loader_for_instance(loader: &crate::instance::Loader) -> String {
    match loader {
        crate::instance::Loader::Vanilla => "minecraft".into(),
        crate::instance::Loader::Fabric { .. } => "fabric".into(),
        crate::instance::Loader::Forge { .. } => "forge".into(),
        crate::instance::Loader::NeoForge { .. } => "neoforge".into(),
        crate::instance::Loader::Horizon => "horizon".into(),
    }
}

fn normalized_loader(loader: &str) -> String {
    match loader.trim().to_ascii_lowercase().as_str() {
        "vanilla" | "minecraft" => "minecraft".into(),
        "neoforge" => "neoforge".into(),
        "forge" => "forge".into(),
        "cauldron" => "cauldron".into(),
        "liteloader" => "liteloader".into(),
        "fabric" => "fabric".into(),
        "quilt" => "quilt".into(),
        "any" => "any".into(),
        _ => String::new(),
    }
}

fn normalized_shader_loader(loader: &str) -> String {
    match loader.trim().to_ascii_lowercase().replace(' ', "").as_str() {
        "iris" => "iris".into(),
        "optifine" | "optifinehd" => "optifine".into(),
        "vanilla" | "minecraft" => "vanilla".into(),
        "canvas" => "canvas".into(),
        _ => String::new(),
    }
}

fn looks_like_minecraft_version(value: &str) -> bool {
    let value = value.trim();
    value.len() >= 3
        && value
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_digit())
        && value.contains('.')
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_')
        })
}

fn normalize_catalog_kind(value: Option<&str>, fallback: &str) -> String {
    match value
        .unwrap_or(fallback)
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "mod" | "mods" => "mods".into(),
        "modpack" | "modpacks" => "modpacks".into(),
        "resourcepack" | "resourcepacks" => "resourcepacks".into(),
        "datapack" | "datapacks" => "datapacks".into(),
        "shader" | "shaders" => "shaders".into(),
        _ => fallback.to_owned(),
    }
}

fn normalized_environment(value: &str) -> String {
    match value.trim() {
        "Client" | "Client only" => "client_only".into(),
        "Server" | "Server only" => "server_only".into(),
        "Client and Server" => "client_and_server".into(),
        other => other.to_ascii_lowercase(),
    }
}

fn environment_label(value: &str) -> String {
    match value {
        "client_only" | "client_only_server_optional" => "Client".into(),
        "server_only" | "server_only_client_optional" | "dedicated_server_only" => "Server".into(),
        "client_and_server" | "client_or_server" | "client_or_server_prefers_both" => {
            "Client and Server".into()
        }
        _ => "Unknown".into(),
    }
}

fn curseforge_class_id(kind: &str) -> &'static str {
    match kind {
        "modpacks" => "4471",
        "resourcepacks" => "12",
        "datapacks" => "6945",
        "shaders" => "6552",
        _ => "6",
    }
}

fn curseforge_loader_id(loader: &str) -> Option<&'static str> {
    match normalized_loader(loader).as_str() {
        "forge" => Some("1"),
        "cauldron" => Some("2"),
        "liteloader" => Some("3"),
        "fabric" => Some("4"),
        "quilt" => Some("5"),
        "neoforge" => Some("6"),
        "any" => Some("0"),
        _ => None,
    }
}

fn string(value: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        let value = value.get(*key)?;
        value
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| value.as_u64().map(|number| number.to_string()))
            .or_else(|| value.as_i64().map(|number| number.to_string()))
    })
}

fn number(value: &Value, keys: &[&str]) -> u64 {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_u64))
        .unwrap_or(0)
}

fn strings(value: &Value, keys: &[&str]) -> Vec<String> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(Value::as_array))
        .map(|values| {
            values
                .iter()
                .filter_map(|value| {
                    value
                        .as_str()
                        .map(str::to_owned)
                        .or_else(|| string(value, &["name", "slug"]))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{
        CatalogProvider, curseforge_class_id, curseforge_loader_id, curseforge_mod_loader_name,
        looks_like_minecraft_version, normalize_catalog_kind, normalized_loader,
        normalized_shader_loader, release_channel_priority, safe_catalog_filename,
        validate_download_url,
    };

    #[test]
    fn maps_curseforge_minecraft_categories_and_loaders() {
        assert_eq!(curseforge_class_id("mods"), "6");
        assert_eq!(curseforge_class_id("modpacks"), "4471");
        assert_eq!(curseforge_class_id("resourcepacks"), "12");
        assert_eq!(curseforge_loader_id("Forge"), Some("1"));
        assert_eq!(curseforge_loader_id("NeoForge"), Some("6"));
        assert_eq!(curseforge_mod_loader_name(1), Some("forge"));
        assert_eq!(curseforge_mod_loader_name(2), Some("cauldron"));
        assert_eq!(curseforge_mod_loader_name(3), Some("liteloader"));
        assert_eq!(curseforge_mod_loader_name(4), Some("fabric"));
        assert_eq!(curseforge_mod_loader_name(6), Some("neoforge"));
        assert_eq!(curseforge_mod_loader_name(0), Some("any"));
        assert_eq!(curseforge_loader_id("Any"), Some("0"));
        assert_eq!(normalized_loader("Any"), "any");
        assert_eq!(release_channel_priority("release"), 2);
        assert_eq!(release_channel_priority("beta"), 1);
        assert_eq!(release_channel_priority("alpha"), 0);
        assert_eq!(normalized_loader("Fabric"), "fabric");
        assert_eq!(normalized_shader_loader("Iris"), "iris");
        assert_eq!(normalized_shader_loader("OptiFine"), "optifine");
        assert_eq!(normalized_shader_loader("Vanilla"), "vanilla");
        assert_eq!(normalized_shader_loader("Canvas"), "canvas");
    }

    #[test]
    fn shaderpacks_use_their_own_curseforge_class_and_loader_taxonomy() {
        assert_eq!(curseforge_class_id("shaders"), "6552");
        assert_eq!(normalized_shader_loader("Iris"), "iris");
        assert_eq!(normalized_shader_loader("OptiFine"), "optifine");
        assert_eq!(normalized_shader_loader("Canvas"), "canvas");
        assert_eq!(normalized_shader_loader("Forge"), "");
    }

    #[test]
    fn normalizes_provider_project_types_for_installation() {
        assert_eq!(normalize_catalog_kind(Some("mod"), "mods"), "mods");
        assert_eq!(normalize_catalog_kind(Some("modpack"), "mods"), "modpacks");
        assert_eq!(
            normalize_catalog_kind(Some("resourcepack"), "mods"),
            "resourcepacks"
        );
        assert_eq!(
            normalize_catalog_kind(Some("datapack"), "mods"),
            "datapacks"
        );
        assert_eq!(normalize_catalog_kind(Some("shader"), "mods"), "shaders");
    }

    #[test]
    fn separates_curseforge_game_versions_from_loader_tags() {
        assert!(looks_like_minecraft_version("1.20.1"));
        assert!(!looks_like_minecraft_version("Forge"));
        assert!(!looks_like_minecraft_version("Java 17"));
    }

    #[test]
    fn validates_mod_and_shaderpack_filenames_without_path_traversal() {
        assert!(safe_catalog_filename("sodium.jar", "jar").is_ok());
        assert!(safe_catalog_filename("../sodium.jar", "jar").is_err());
        assert!(safe_catalog_filename("sodium.zip", "jar").is_err());
        assert!(safe_catalog_filename("complementary.zip", "zip").is_ok());
        assert!(safe_catalog_filename("../complementary.zip", "zip").is_err());
        assert!(safe_catalog_filename("complementary.jar", "zip").is_err());
    }

    #[test]
    fn curseforge_download_must_stay_on_the_server_proxy() {
        assert!(
            validate_download_url(
                CatalogProvider::CurseForge,
                "https://api.stserver.ru/v1/mods/1/files/2/download"
            )
            .is_ok()
        );
        assert!(
            validate_download_url(
                CatalogProvider::CurseForge,
                "https://edge.forgecdn.net/file.jar"
            )
            .is_err()
        );
    }

    #[test]
    fn strips_any_when_specific_loader_is_present() {
        let mut mixed = vec!["any".to_owned(), "forge".to_owned()];
        super::strip_any_when_specific_loader_present(&mut mixed);
        assert_eq!(mixed, vec!["forge".to_owned()]);

        let mut only_any = vec!["any".to_owned()];
        super::strip_any_when_specific_loader_present(&mut only_any);
        assert_eq!(only_any, vec!["any".to_owned()]);
    }

    #[test]
    fn validates_image_urls_and_resourcepack_filenames() {
        assert!(super::validate_image_url("https://cdn.modrinth.com/data/abc/icon.png").is_ok());
        assert!(super::validate_image_url("https://media.forgecdn.net/avatars/1.png").is_ok());
        assert!(super::validate_image_url("http://cdn.modrinth.com/data/abc/icon.png").is_err());
        assert!(super::validate_image_url("https://evil.example/icon.png").is_err());
        assert!(safe_catalog_filename("faithful.zip", "zip").is_ok());
        assert!(safe_catalog_filename("../faithful.zip", "zip").is_err());
    }
}
