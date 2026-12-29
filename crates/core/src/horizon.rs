//! Horizon mod registry (`horizon-rust/horizon-mods`) catalog integration.
//!
//! The registry publishes one reviewed `index.json` on GitHub Pages with every
//! project, its description, screenshots and SHA-256 pinned versions. The file
//! is cached in memory so repeated searches do not re-download it.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use reqwest::{Client, Url};
use serde_json::Value;

use crate::catalog::{
    CatalogDetailsRequest, CatalogGalleryImage, CatalogProject, CatalogProjectDetails,
    CatalogProvider, CatalogSearchRequest, CatalogSearchResult, CatalogVersion,
    CatalogVersionsRequest,
};

pub const HORIZON_INDEX_URL: &str = "https://horizon-rust.github.io/horizon-mods/index.json";
const HORIZON_INDEX_MAX_BYTES: u64 = 64 * 1024 * 1024;
const HORIZON_INDEX_TTL: Duration = Duration::from_secs(600);

/// Minecraft 26.3 is no longer offered for new Horizon instances or Content filters.
pub(crate) fn game_version_offered(version: &str) -> bool {
    version.trim() != "26.3"
}

struct HorizonIndex {
    fetched_at: Instant,
    projects: Vec<HorizonProject>,
}

#[derive(Clone, Debug)]
struct HorizonProject {
    id: String,
    kind: String,
    name: String,
    summary: String,
    description: String,
    authors: Vec<String>,
    source: Option<String>,
    icon: Option<String>,
    categories: Vec<String>,
    screenshots: Vec<String>,
    downloads: u64,
    versions: Vec<HorizonVersion>,
    /// Pre-lowercased searchable text (name, summary, description, authors,
    /// categories) so queries do not lowercase every field on each search.
    search_text: String,
}

#[derive(Clone, Debug)]
struct HorizonVersion {
    version: String,
    published: String,
    game: String,
    file_name: String,
    file_url: String,
    file_size: Option<u64>,
    sha256: Option<String>,
}

fn cache() -> &'static Mutex<Option<Arc<HorizonIndex>>> {
    static CACHE: OnceLock<Mutex<Option<Arc<HorizonIndex>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

async fn load_index(client: &Client) -> Result<Arc<HorizonIndex>> {
    {
        let guard = cache()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(index) = guard.as_ref()
            && index.fetched_at.elapsed() < HORIZON_INDEX_TTL
        {
            return Ok(index.clone());
        }
    }

    let response = client
        .get(HORIZON_INDEX_URL)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .context("could not connect to the Horizon registry")?;
    let response = response
        .error_for_status()
        .context("Horizon registry rejected the index request")?;
    if response
        .content_length()
        .is_some_and(|length| length > HORIZON_INDEX_MAX_BYTES)
    {
        anyhow::bail!("Horizon registry index is unexpectedly large");
    }
    let bytes = response
        .bytes()
        .await
        .context("Horizon registry index download was interrupted")?;
    if bytes.len() as u64 > HORIZON_INDEX_MAX_BYTES {
        anyhow::bail!("Horizon registry index is unexpectedly large");
    }
    let parsed = tokio::task::spawn_blocking(move || parse_index(&bytes))
        .await
        .context("Horizon registry index parser failed")??;
    let index = Arc::new(HorizonIndex {
        fetched_at: Instant::now(),
        projects: parsed,
    });
    *cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(index.clone());
    Ok(index)
}

fn parse_index(bytes: &[u8]) -> Result<Vec<HorizonProject>> {
    let root: Value =
        serde_json::from_slice(bytes).context("invalid JSON in the Horizon registry index")?;
    let schema = root.get("schema").and_then(Value::as_u64).unwrap_or(0);
    if schema != 1 {
        anyhow::bail!("unsupported Horizon registry index schema {schema}");
    }
    let entries = root
        .get("projects")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("Horizon registry index has no projects array"))?;
    let mut projects = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(id) = text(entry, "id") else {
            continue;
        };
        if !valid_project_id(&id) {
            continue;
        }
        let Some(kind) = text(entry, "kind") else {
            continue;
        };
        let name = text(entry, "name").unwrap_or_else(|| id.clone());
        let versions = entry
            .get("versions")
            .and_then(Value::as_array)
            .map(|versions| {
                versions
                    .iter()
                    .filter_map(|version| {
                        let version_id = text(version, "version")?;
                        let file = version.get("file")?;
                        let file_name = text(file, "name")?;
                        let file_url = text(file, "url")?;
                        let parsed = Url::parse(&file_url).ok()?;
                        if parsed.scheme() != "https" {
                            return None;
                        }
                        Some(HorizonVersion {
                            version: version_id,
                            published: text(version, "published").unwrap_or_default(),
                            game: text(version, "game").unwrap_or_default(),
                            file_name,
                            file_url,
                            file_size: file.get("size").and_then(Value::as_u64),
                            sha256: text(file, "sha256").filter(|hash| {
                                hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
                            }),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if versions.is_empty() {
            continue;
        }
        let authors = string_list(entry, "authors");
        let categories = string_list(entry, "categories");
        let summary = text(entry, "summary").unwrap_or_default();
        let description = text(entry, "description").unwrap_or_default();
        let mut search_text =
            String::with_capacity(name.len() + summary.len() + description.len() + 32);
        search_text.push_str(&name.to_lowercase());
        for author in &authors {
            search_text.push('\n');
            search_text.push_str(&author.to_lowercase());
        }
        search_text.push('\n');
        search_text.push_str(&summary.to_lowercase());
        search_text.push('\n');
        search_text.push_str(&description.to_lowercase());
        for category in &categories {
            search_text.push('\n');
            search_text.push_str(&category.to_lowercase());
        }
        let screenshots = string_list(entry, "screenshots")
            .into_iter()
            .filter(|url| {
                Url::parse(url).ok().is_some_and(|parsed| {
                    parsed.scheme() == "https"
                        && matches!(
                            parsed.host_str().unwrap_or_default(),
                            "horizon-rust.github.io" | "raw.githubusercontent.com"
                        )
                })
            })
            .take(12)
            .collect();
        projects.push(HorizonProject {
            id,
            kind,
            name,
            summary,
            description,
            authors,
            source: text(entry, "source").filter(|url| {
                Url::parse(url)
                    .ok()
                    .is_some_and(|parsed| parsed.scheme() == "https")
            }),
            icon: text(entry, "icon").filter(|url| {
                Url::parse(url).ok().is_some_and(|parsed| {
                    parsed.scheme() == "https"
                        && parsed.host_str() == Some("horizon-rust.github.io")
                })
            }),
            categories,
            screenshots,
            downloads: entry.get("downloads").and_then(Value::as_u64).unwrap_or(0),
            versions,
            search_text,
        });
    }
    Ok(projects)
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn string_list(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn valid_project_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

fn horizon_kinds_for(kind: &str) -> &'static [&'static str] {
    match kind {
        "modpacks" => &["modpack"],
        "resourcepacks" => &["resourcepack"],
        "datapacks" => &["datapack"],
        "shaders" => &["shader", "shaderpack"],
        // Only `mod` packages (content or sandboxed wasm) run in Blaze's
        // prebuilt Horizon client; `native-mod` packages require Horizon's
        // native build pipeline and are not offered here.
        _ => &["mod"],
    }
}

fn registry_game_versions(projects: &[HorizonProject], wanted_kinds: &[&str]) -> Vec<String> {
    let mut versions = Vec::new();
    for project in projects
        .iter()
        .filter(|project| wanted_kinds.contains(&project.kind.as_str()))
    {
        for version in &project.versions {
            if !version.game.is_empty()
                && game_version_offered(&version.game)
                && !versions.contains(&version.game)
            {
                versions.push(version.game.clone());
            }
        }
    }
    versions
}

fn canonical_kind(horizon_kind: &str, fallback: &str) -> String {
    match horizon_kind {
        "mod" | "native-mod" => "mods".into(),
        "modpack" => "modpacks".into(),
        "resourcepack" => "resourcepacks".into(),
        "datapack" => "datapacks".into(),
        "shader" | "shaderpack" => "shaders".into(),
        _ => fallback.to_owned(),
    }
}

fn latest_published(project: &HorizonProject) -> String {
    project
        .versions
        .iter()
        .map(|version| version.published.as_str())
        .max()
        .unwrap_or_default()
        .to_owned()
}

fn game_versions(project: &HorizonProject) -> Vec<String> {
    let mut out = Vec::new();
    for version in &project.versions {
        if !version.game.is_empty() && !out.contains(&version.game) {
            out.push(version.game.clone());
        }
    }
    out
}

fn project_matches_query(project: &HorizonProject, query: &str) -> bool {
    query.is_empty() || project.search_text.contains(query)
}

fn view_project(project: &HorizonProject, kind: &str) -> CatalogProject {
    let published = latest_published(project);
    CatalogProject {
        provider: CatalogProvider::Horizon,
        project_id: project.id.clone(),
        kind: canonical_kind(&project.kind, kind),
        title: project.name.clone(),
        author: if project.authors.is_empty() {
            "Horizon community".into()
        } else {
            project.authors.join(", ")
        },
        description: project.summary.clone(),
        icon_url: project.icon.clone(),
        downloads: project.downloads,
        follows: 0,
        published: published.clone(),
        updated: published,
        categories: project.categories.clone(),
        game_versions: game_versions(project),
        loaders: Vec::new(),
        environment: "unknown".into(),
        liked: false,
        version: None,
        version_type: None,
    }
}

/// Returns the registry icon URL for a project, when the index has one.
pub(crate) async fn project_icon_url(client: &Client, project_id: &str) -> Option<String> {
    let index = load_index(client).await.ok()?;
    index
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .and_then(|project| project.icon.clone())
}

pub(crate) async fn search(
    client: &Client,
    request: &CatalogSearchRequest,
) -> Result<CatalogSearchResult> {
    let index = load_index(client).await?;
    let wanted_kinds = horizon_kinds_for(&request.kind);
    let available_game_versions = registry_game_versions(&index.projects, wanted_kinds);
    let query = request.query.trim().to_lowercase();
    let game_filter = request.game_version.trim().to_owned();
    let loader_filter = request.loader.trim().to_lowercase();
    let mut projects: Vec<CatalogProject> = index
        .projects
        .iter()
        .filter(|project| wanted_kinds.contains(&project.kind.as_str()))
        .filter(|project| project_matches_query(project, &query))
        .filter(|project| {
            game_filter.is_empty()
                || project
                    .versions
                    .iter()
                    .any(|version| version.game == game_filter)
        })
        .filter(|_project| {
            loader_filter.is_empty() || matches!(loader_filter.as_str(), "horizon" | "any")
        })
        .map(|project| view_project(project, &request.kind))
        .collect();

    match request.sort.as_str() {
        "published" | "updated" => projects.sort_by(|left, right| right.updated.cmp(&left.updated)),
        // The registry is download-curated; "relevance" without a text query
        // reads best as most downloaded first.
        _ => projects.sort_by(|left, right| right.downloads.cmp(&left.downloads)),
    }
    let total_hits = projects.len();
    let limit = request.limit.clamp(1, 100);
    let offset = request.offset.min(total_hits);
    let page = projects.into_iter().skip(offset).take(limit).collect();
    Ok(CatalogSearchResult {
        projects: page,
        total_hits: Some(total_hits),
        available_game_versions,
    })
}

pub(crate) async fn details(
    client: &Client,
    request: &CatalogDetailsRequest,
) -> Result<CatalogProjectDetails> {
    let index = load_index(client).await?;
    let project = index
        .projects
        .iter()
        .find(|project| project.id == request.project_id)
        .ok_or_else(|| anyhow!("Horizon project not found in the registry index"))?;
    let gallery = project
        .screenshots
        .iter()
        .map(|url| CatalogGalleryImage {
            url: url.clone(),
            title: String::new(),
            description: String::new(),
        })
        .collect();
    Ok(CatalogProjectDetails {
        provider: CatalogProvider::Horizon,
        project_id: project.id.clone(),
        title: project.name.clone(),
        summary: project.summary.clone(),
        body: project.description.clone(),
        website_url: project.source.clone(),
        gallery,
    })
}

pub(crate) async fn versions(
    client: &Client,
    request: &CatalogVersionsRequest,
) -> Result<Vec<CatalogVersion>> {
    let index = load_index(client).await?;
    let project = index
        .projects
        .iter()
        .find(|project| project.id == request.project_id)
        .ok_or_else(|| anyhow!("Horizon project not found in the registry index"))?;
    if !horizon_kinds_for("mods").contains(&project.kind.as_str()) {
        anyhow::bail!(
            "Horizon native mods require a native Horizon build and cannot be installed by Blaze"
        );
    }
    let mut versions: Vec<CatalogVersion> = project
        .versions
        .iter()
        .map(|version| {
            let lower = version.version.to_ascii_lowercase();
            let version_type = if lower.contains("alpha") {
                "alpha"
            } else if lower.contains("beta") || lower.contains("preview") || lower.contains("-rc") {
                "beta"
            } else {
                "release"
            };
            CatalogVersion {
                id: format!("{}@{}", project.id, version.version),
                name: version.version.clone(),
                version_number: version.version.clone(),
                file_name: version.file_name.clone(),
                download_url: version.file_url.clone(),
                sha1: None,
                sha256: version.sha256.clone(),
                size: version.file_size,
                game_versions: if version.game.is_empty() {
                    Vec::new()
                } else {
                    vec![version.game.clone()]
                },
                loaders: Vec::new(),
                published: version.published.clone(),
                updated: version.published.clone(),
                version_type: version_type.into(),
                downloads: 0,
            }
        })
        .collect();
    versions.sort_by(|left, right| right.published.cmp(&left.published));
    Ok(versions)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"{
        "schema": 1,
        "projects": [
            {
                "id": "zoom",
                "kind": "mod",
                "name": "Zoom",
                "summary": "Hold a key to zoom in.",
                "description": "# Zoom\n\nDetails here.",
                "authors": ["Horizon"],
                "source": "https://github.com/horizon-rust/horizon",
                "icon": "https://horizon-rust.github.io/horizon-mods/icons/zoom.png",
                "categories": ["utility"],
                "screenshots": ["https://horizon-rust.github.io/horizon-mods/screenshots/zoom/1.png"],
                "downloads": 134500,
                "versions": [
                    {
                        "version": "3.1.0",
                        "published": "2026-12-20",
                        "game": "26.4.1",
                        "file": {
                            "name": "zoom-3.1.0.hmod",
                            "url": "https://github.com/horizon-rust/horizon-mods/releases/download/zoom-3.1.0/zoom-3.1.0.hmod",
                            "size": 1234,
                            "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                        }
                    },
                    {
                        "version": "3.0.4",
                        "published": "2026-11-01",
                        "game": "26.3",
                        "file": {
                            "name": "zoom-3.0.4.hmod",
                            "url": "https://github.com/horizon-rust/horizon-mods/releases/download/zoom-3.0.4/zoom-3.0.4.hmod",
                            "size": 1200,
                            "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                        }
                    }
                ]
            }
        ]
    }"##;

    #[test]
    fn parses_registry_index_and_maps_projects() {
        let projects = parse_index(SAMPLE.as_bytes()).expect("parse index");
        assert_eq!(projects.len(), 1);
        let project = &projects[0];
        assert_eq!(project.id, "zoom");
        assert_eq!(project.kind, "mod");
        assert_eq!(project.versions.len(), 2);
        assert_eq!(project.versions[0].game, "26.4.1");
        let view = view_project(project, "mods");
        assert_eq!(view.kind, "mods");
        assert_eq!(view.provider, CatalogProvider::Horizon);
        assert_eq!(view.author, "Horizon");
        assert_eq!(view.downloads, 134500);
        assert_eq!(view.game_versions, vec!["26.4.1", "26.3"]);
        assert_eq!(view.kind, canonical_kind(&project.kind, "mods"));
    }

    #[test]
    fn filters_versions_by_game_and_kind() {
        let projects = parse_index(SAMPLE.as_bytes()).expect("parse index");
        let project = &projects[0];
        assert_eq!(horizon_kinds_for("mods"), &["mod"]);
        assert!(horizon_kinds_for("mods").contains(&project.kind.as_str()));
        assert!(!horizon_kinds_for("shaders").contains(&project.kind.as_str()));
        assert!(project.versions.iter().any(|v| v.game == "26.3"));
        assert!(!project.versions.iter().any(|v| v.game == "26.4.0"));
        assert_eq!(
            registry_game_versions(&projects, horizon_kinds_for("mods")),
            vec!["26.4.1".to_owned()]
        );
    }

    #[test]
    fn validates_trusted_icon_and_manifest_urls() {
        assert!(valid_project_id("3dskinlayers"));
        assert!(!valid_project_id("../evil"));
        let projects = parse_index(SAMPLE.as_bytes()).expect("parse index");
        assert!(
            projects[0]
                .icon
                .as_deref()
                .is_some_and(|url| url.starts_with("https://horizon-rust.github.io/"))
        );
    }
}
