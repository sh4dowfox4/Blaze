//! Resolve locally installed Minecraft mods and shaderpacks to public project pages.
//!
//! Lookup order is intentionally strict: exact Modrinth file hash first,
//! then a normalized Modrinth project-name/slug match, then CurseForge's exact
//! file fingerprint endpoint, and finally an exact CurseForge project name.
//! Mod and shaderpack types use distinct provider filters and cache namespaces.
//! If no exact match can be established, the caller keeps its local file data.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::instance::InstanceFile;
use crate::layout::Layout;
use stl_fetch::{HttpClient, read_json_async, write_atomic, write_atomic_async, write_json_async};

const MODRINTH_API: &str = "https://api.modrinth.com/v2";
const CURSEFORGE_API: &str = "https://api.stserver.ru/v1";
const MINECRAFT_GAME_ID: u32 = 432;
const MAX_ICON_BYTES: u64 = 2 * 1024 * 1024;
const CACHE_TTL_SECONDS: u64 = 30 * 24 * 60 * 60;
const MISS_CACHE_TTL_SECONDS: u64 = 7 * 24 * 60 * 60;

#[derive(Clone, Debug)]
pub(crate) struct InstalledModMetadata {
    pub name: String,
    pub version: Option<String>,
    pub author: Option<String>,
    pub icon_path: Option<PathBuf>,
    pub project_url: Option<String>,
    pub provider: String,
    pub project_id: Option<String>,
    pub icon_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedModMatch {
    name: String,
    version: Option<String>,
    author: Option<String>,
    icon_url: Option<String>,
    project_url: String,
    provider: String,
    #[serde(default)]
    project_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CachedLookup {
    checked_at: u64,
    matched: Option<CachedModMatch>,
}

pub(crate) async fn resolve_installed_project(
    client: &HttpClient,
    layout: &Layout,
    file: &InstanceFile,
    jar_path: &Path,
) -> Result<Option<InstalledModMetadata>> {
    let Some(profile) = lookup_profile(&file.category) else {
        return Ok(None);
    };
    let Some(sha1) = file.mod_sha1.as_deref() else {
        return Ok(None);
    };
    if sha1.len() != 40 || !sha1.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(None);
    }

    // Keep mod and shaderpack matches in separate namespaces: the same file
    // hash must never accidentally reuse metadata from another catalog type.
    let cache_root = layout.meta().join(profile.cache_directory);
    let cache_file = cache_root.join(format!("{}.json", sha1.to_ascii_lowercase()));
    if let Ok(cached) = read_json_async::<CachedLookup>(&cache_file).await {
        let ttl = if cached.matched.is_some() {
            CACHE_TTL_SECONDS
        } else {
            MISS_CACHE_TTL_SECONDS
        };
        let has_project_id = cached
            .matched
            .as_ref()
            .is_none_or(|matched| matched.project_id.is_some());
        if has_project_id && now_unix().saturating_sub(cached.checked_at) < ttl {
            return materialize_cached_match(&cache_root, sha1, cached.matched);
        }
    }

    let local_names = local_search_names(file);
    let mut lookup_failed = false;

    let mut matched = match modrinth_by_hash(
        client.inner(),
        sha1,
        profile.modrinth_type,
        profile.modrinth_path,
    )
    .await
    {
        Ok(value) => value,
        Err(_) => {
            lookup_failed = true;
            None
        }
    };
    if matched.is_none() {
        match modrinth_by_name(
            client.inner(),
            &local_names,
            profile.modrinth_type,
            profile.modrinth_path,
        )
        .await
        {
            Ok(value) => matched = value,
            Err(_) => lookup_failed = true,
        }
    }
    if matched.is_none() {
        match curseforge_by_fingerprint(
            client.inner(),
            jar_path,
            profile.curseforge_class_id,
            profile.curseforge_path,
        )
        .await
        {
            Ok(value) => matched = value,
            Err(_) => lookup_failed = true,
        }
    }
    if matched.is_none() {
        match curseforge_by_name(
            client.inner(),
            &local_names,
            profile.curseforge_class_id,
            profile.curseforge_path,
        )
        .await
        {
            Ok(value) => matched = value,
            Err(_) => lookup_failed = true,
        }
    }

    // A temporary provider outage must not be cached as "not found"; retry on
    // the next refresh instead. Positive matches may still be cached.
    if matched.is_none() && lookup_failed {
        anyhow::bail!("mod metadata providers could not be reached");
    }
    let cached = CachedLookup {
        checked_at: now_unix(),
        matched: matched.clone(),
    };
    let _ = write_json_async(&cache_file, &cached).await;

    materialize_cached_match(&cache_root, sha1, matched)
}

#[derive(Clone, Copy)]
struct LookupProfile {
    modrinth_type: &'static str,
    modrinth_path: &'static str,
    curseforge_class_id: u32,
    curseforge_path: &'static str,
    cache_directory: &'static str,
}

fn lookup_profile(category: &str) -> Option<LookupProfile> {
    match category {
        "mods" => Some(LookupProfile {
            modrinth_type: "mod",
            modrinth_path: "mod",
            curseforge_class_id: 6,
            curseforge_path: "mc-mods",
            cache_directory: "installed-mods",
        }),
        "shaderpacks" => Some(LookupProfile {
            modrinth_type: "shader",
            modrinth_path: "shader",
            curseforge_class_id: 6552,
            curseforge_path: "shaders",
            cache_directory: "installed-shaders",
        }),
        _ => None,
    }
}

fn local_search_names(file: &InstanceFile) -> Vec<String> {
    let mut candidates = vec![file.name.clone()];
    if let Some(mod_id) = file.mod_id.as_deref() {
        candidates.push(mod_id.to_owned());
    }
    if let Some(stem) = Path::new(&file.filename)
        .file_stem()
        .and_then(|stem| stem.to_str())
    {
        candidates.push(stem.to_owned());
        if file.category == "shaderpacks" {
            let versionless = strip_shaderpack_version_suffix(stem);
            if versionless != stem {
                candidates.push(versionless);
            }
        }
    }

    let mut names = Vec::with_capacity(candidates.len());
    let mut seen = HashSet::with_capacity(candidates.len());
    for candidate in candidates {
        let candidate = candidate.trim();
        if candidate.is_empty() {
            continue;
        }
        let normalized = normalize_name(candidate);
        if normalized.len() < 3 || !seen.insert(normalized) {
            continue;
        }
        names.push(candidate.to_owned());
    }
    names
}

fn strip_shaderpack_version_suffix(value: &str) -> String {
    let mut candidate_cut = None;
    for (index, character) in value.char_indices() {
        if !matches!(character, '-' | '_' | ' ') {
            continue;
        }
        let raw_suffix = &value[index + character.len_utf8()..];
        let has_version_marker = raw_suffix
            .chars()
            .next()
            .is_some_and(|character| matches!(character, 'v' | 'V' | 'r' | 'R'));
        let suffix =
            raw_suffix.trim_start_matches(|character| matches!(character, 'v' | 'V' | 'r' | 'R'));
        let has_digit = suffix.chars().any(|character| character.is_ascii_digit());
        let version_like = !suffix.is_empty()
            && (suffix.contains('.') || has_version_marker)
            && suffix.chars().all(|character| {
                character.is_ascii_digit() || matches!(character, '.' | '-' | '+' | 'x' | 'X')
            });
        if has_digit && version_like {
            candidate_cut = Some(index);
        }
    }
    candidate_cut
        .map(|index| {
            value[..index]
                .trim_end_matches(|character| matches!(character, '-' | '_' | ' '))
                .to_owned()
        })
        .filter(|candidate| !candidate.is_empty())
        .unwrap_or_else(|| value.to_owned())
}

fn normalize_name(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        if character.is_ascii_alphanumeric() {
            out.push(character.to_ascii_lowercase());
        }
    }
    out
}

fn exact_name_match(
    candidate: &Value,
    names: &[String],
    title_keys: &[&str],
    slug_keys: &[&str],
) -> bool {
    let mut candidates = Vec::with_capacity(title_keys.len() + slug_keys.len());
    for key in title_keys.iter().chain(slug_keys.iter()) {
        if let Some(value) = candidate.get(*key).and_then(Value::as_str) {
            candidates.push(normalize_name(value));
        }
    }
    names.iter().any(|name| {
        let normalized = normalize_name(name);
        !normalized.is_empty() && candidates.iter().any(|candidate| candidate == &normalized)
    })
}

async fn modrinth_by_hash(
    client: &Client,
    sha1: &str,
    expected_project_type: &str,
    project_path: &str,
) -> Result<Option<CachedModMatch>> {
    let url = format!("{MODRINTH_API}/version_file/{sha1}?algorithm=sha1");
    let response = client.get(url).send().await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        anyhow::bail!("Modrinth hash lookup returned HTTP {}", response.status());
    }
    let version: Value = response.json().await?;
    let project_id = string(&version, &["project_id"]).unwrap_or_default();
    if project_id.is_empty() {
        return Ok(None);
    }
    let project = client
        .get(format!("{MODRINTH_API}/project/{project_id}"))
        .send()
        .await?;
    if project.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !project.status().is_success() {
        anyhow::bail!("Modrinth project lookup returned HTTP {}", project.status());
    }
    let project: Value = project.json().await?;
    if string(&project, &["project_type", "projectType"])
        .is_some_and(|kind| !kind.eq_ignore_ascii_case(expected_project_type))
    {
        return Ok(None);
    }
    let name = string(&project, &["title", "name"]).unwrap_or_default();
    let slug = string(&project, &["slug"]).unwrap_or_else(|| project_id.clone());
    if name.is_empty() {
        return Ok(None);
    }

    // Prefer the project's current lead author. A version's author_id can be
    // the person who uploaded that particular release rather than the
    // project's public lead; retain it as a fallback if the team endpoint is
    // unavailable.
    let project_author = modrinth_project_author(client, &project_id).await;
    let version_author = if project_author.is_none() {
        if let Some(author_id) = string(&version, &["author_id"]) {
            let response = client
                .get(format!("{MODRINTH_API}/user/{author_id}"))
                .send()
                .await;
            match response {
                Ok(response) if response.status().is_success() => response
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|user| string(&user, &["username", "name"])),
                _ => None,
            }
        } else {
            None
        }
    } else {
        None
    };
    let author = project_author.or(version_author);

    Ok(Some(CachedModMatch {
        name,
        version: string(&version, &["version_number", "name"]),
        author,
        icon_url: string(&project, &["icon_url"]),
        project_url: format!("https://modrinth.com/{project_path}/{slug}"),
        provider: "Modrinth".into(),
        project_id: Some(project_id),
    }))
}

async fn modrinth_project_author(client: &Client, project_id: &str) -> Option<String> {
    let response = client
        .get(format!("{MODRINTH_API}/project/{project_id}/members"))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let members = response.json::<Value>().await.ok()?;
    let members = members.as_array()?;
    let lead = members.iter().find(|member| {
        string(member, &["role"]).is_some_and(|role| {
            matches!(role.to_ascii_lowercase().as_str(), "project lead" | "owner")
        })
    });
    lead.or_else(|| members.first())
        .and_then(|member| member.get("user"))
        .and_then(|user| string(user, &["username", "name"]))
}

async fn modrinth_by_name(
    client: &Client,
    names: &[String],
    expected_project_type: &str,
    project_path: &str,
) -> Result<Option<CachedModMatch>> {
    for query in names.iter().take(3) {
        let response = client
            .get(format!("{MODRINTH_API}/search"))
            .query(&[
                ("query", query.as_str()),
                ("limit", "10"),
                (
                    "facets",
                    if expected_project_type == "shader" {
                        "[[\"project_type:shader\"]]"
                    } else {
                        "[[\"project_type:mod\"]]"
                    },
                ),
            ])
            .send()
            .await?;
        if !response.status().is_success() {
            anyhow::bail!("Modrinth search returned HTTP {}", response.status());
        }
        let payload: Value = response.json().await?;
        let Some(hits) = payload.get("hits").and_then(Value::as_array) else {
            continue;
        };
        for hit in hits {
            if string(hit, &["project_type", "projectType"])
                .is_some_and(|kind| !kind.eq_ignore_ascii_case(expected_project_type))
            {
                continue;
            }
            if !exact_name_match(hit, names, &["title"], &["slug"]) {
                continue;
            }
            let Some(project_id) = string(hit, &["project_id", "id"]) else {
                continue;
            };
            let title = string(hit, &["title", "name"]).unwrap_or_else(|| query.clone());
            let slug = string(hit, &["slug"]).unwrap_or_else(|| project_id.clone());
            return Ok(Some(CachedModMatch {
                name: title,
                version: None,
                author: string(hit, &["author"]),
                icon_url: string(hit, &["icon_url"]),
                project_url: format!("https://modrinth.com/{project_path}/{slug}"),
                provider: "Modrinth".into(),
                project_id: Some(project_id),
            }));
        }
    }
    Ok(None)
}

async fn curseforge_by_fingerprint(
    client: &Client,
    path: &Path,
    expected_class_id: u32,
    project_path: &str,
) -> Result<Option<CachedModMatch>> {
    let fingerprint = curseforge_fingerprint(path)?;
    let response = client
        .post(format!("{CURSEFORGE_API}/fingerprints/{MINECRAFT_GAME_ID}"))
        .json(&json!({ "fingerprints": [fingerprint] }))
        .send()
        .await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        anyhow::bail!(
            "CurseForge fingerprint lookup returned HTTP {}",
            response.status()
        );
    }
    let payload: Value = response.json().await?;
    let exact = payload
        .get("data")
        .and_then(|data| data.get("exactMatches"))
        .and_then(Value::as_array)
        .and_then(|matches| matches.first());
    let Some(file) = exact.and_then(|matched| matched.get("file")) else {
        return Ok(None);
    };
    let Some(mod_id) = string(file, &["modId"]) else {
        return Ok(None);
    };
    // A shaderpack's local archive filename contains its release label more
    // reliably than CurseForge's generic file display name. Leave the provider
    // version empty so the scanner's parsed local version remains visible.
    let version = if expected_class_id == 6552 {
        None
    } else {
        string(file, &["displayName", "fileName"])
    };
    curseforge_project(client, &mod_id, version, expected_class_id, project_path).await
}

async fn curseforge_by_name(
    client: &Client,
    names: &[String],
    expected_class_id: u32,
    project_path: &str,
) -> Result<Option<CachedModMatch>> {
    for query in names.iter().take(3) {
        let response = client
            .get(format!("{CURSEFORGE_API}/mods/search"))
            .query(&[
                ("gameId", MINECRAFT_GAME_ID.to_string()),
                ("classId", expected_class_id.to_string()),
                ("searchFilter", query.clone()),
                ("pageSize", "10".to_owned()),
                ("index", "0".to_owned()),
                ("sortField", "1".to_owned()),
                ("sortOrder", "desc".to_owned()),
            ])
            .send()
            .await?;
        if !response.status().is_success() {
            anyhow::bail!("CurseForge mod search returned HTTP {}", response.status());
        }
        let payload: Value = response.json().await?;
        let Some(results) = payload
            .get("data")
            .or_else(|| payload.get("results"))
            .and_then(Value::as_array)
            .or_else(|| payload.as_array())
        else {
            continue;
        };
        let Some(project) = results
            .iter()
            .find(|project| exact_name_match(project, names, &["name"], &["slug"]))
        else {
            continue;
        };
        let Some(mod_id) = string(project, &["id"]) else {
            continue;
        };
        // Fetch the full mod record for its canonical authors, logo and
        // official website. Search results remain a fallback for gateways
        // that do not expose the detail route for a particular project.
        match curseforge_project(client, &mod_id, None, expected_class_id, project_path).await {
            Ok(Some(details)) => return Ok(Some(details)),
            Ok(None) | Err(_) => {
                return curseforge_project_from_search(project, &mod_id, project_path);
            }
        }
    }
    Ok(None)
}

async fn curseforge_project(
    client: &Client,
    mod_id: &str,
    version: Option<String>,
    expected_class_id: u32,
    project_path: &str,
) -> Result<Option<CachedModMatch>> {
    let response = client
        .get(format!("{CURSEFORGE_API}/mods/{mod_id}"))
        .send()
        .await?;
    if !response.status().is_success() {
        return Ok(None);
    }
    let payload: Value = response.json().await?;
    let project = payload.get("data").unwrap_or(&payload);
    if project
        .get("classId")
        .and_then(Value::as_u64)
        .is_some_and(|class_id| class_id != expected_class_id as u64)
    {
        return Ok(None);
    }
    let name = string(project, &["name", "title"]).unwrap_or_default();
    if name.is_empty() {
        return Ok(None);
    }
    let author = project
        .get("authors")
        .and_then(Value::as_array)
        .and_then(|authors| authors.first())
        .and_then(|author| string(author, &["name", "username"]));
    let icon_url = project.get("logo").and_then(|logo| string(logo, &["url"]));
    let slug = string(project, &["slug"]);
    let project_url = string(project.get("links").unwrap_or(project), &["websiteUrl"])
        .filter(|url| is_curseforge_project_url(url))
        .or_else(|| {
            slug.map(|slug| format!("https://www.curseforge.com/minecraft/{project_path}/{slug}"))
        })
        .unwrap_or_else(|| format!("https://www.curseforge.com/minecraft/{project_path}/{mod_id}"));

    Ok(Some(CachedModMatch {
        name,
        version,
        author,
        icon_url,
        project_url,
        provider: "CurseForge".into(),
        project_id: Some(mod_id.to_owned()),
    }))
}

fn curseforge_project_from_search(
    project: &Value,
    mod_id: &str,
    project_path: &str,
) -> Result<Option<CachedModMatch>> {
    let name = string(project, &["name", "title"]).unwrap_or_default();
    if name.is_empty() {
        return Ok(None);
    }
    let author = project
        .get("authors")
        .and_then(Value::as_array)
        .and_then(|authors| authors.first())
        .and_then(|author| string(author, &["name", "username"]));
    let icon_url = project.get("logo").and_then(|logo| string(logo, &["url"]));
    let slug = string(project, &["slug"]);
    let project_url = string(project.get("links").unwrap_or(project), &["websiteUrl"])
        .filter(|url| is_curseforge_project_url(url))
        .or_else(|| {
            slug.map(|slug| format!("https://www.curseforge.com/minecraft/{project_path}/{slug}"))
        })
        .unwrap_or_else(|| format!("https://www.curseforge.com/minecraft/{project_path}/{mod_id}"));
    Ok(Some(CachedModMatch {
        name,
        version: None,
        author,
        icon_url,
        project_url,
        provider: "CurseForge".into(),
        project_id: Some(mod_id.to_owned()),
    }))
}

fn materialize_cached_match(
    cache_root: &Path,
    sha1: &str,
    matched: Option<CachedModMatch>,
) -> Result<Option<InstalledModMetadata>> {
    let Some(matched) = matched else {
        return Ok(None);
    };
    let icon_path = matched.icon_url.as_ref().and_then(|_| {
        let path = cache_root
            .join("icons")
            .join(format!("{}.png", sha1.to_ascii_lowercase()));
        path.is_file().then_some(path)
    });
    Ok(Some(InstalledModMetadata {
        name: matched.name,
        version: matched.version,
        author: matched.author,
        icon_path,
        project_url: Some(matched.project_url),
        provider: matched.provider,
        project_id: matched.project_id,
        icon_url: matched.icon_url,
    }))
}

pub(crate) async fn extract_horizon_mod_icon(
    layout: &Layout,
    category: &str,
    sha1: &str,
    hmod_path: &Path,
) -> Result<Option<PathBuf>> {
    if sha1.len() != 40 || !sha1.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        anyhow::bail!("invalid installed mod SHA-1");
    }
    let Some(profile) = lookup_profile(category) else {
        anyhow::bail!("unsupported installed project category");
    };
    let path = layout
        .meta()
        .join(profile.cache_directory)
        .join("icons")
        .join(format!("{}.png", sha1.to_ascii_lowercase()));
    if path.is_file() {
        return Ok(Some(path));
    }
    let source = hmod_path.to_path_buf();
    let target = path.clone();
    let extracted = tokio::task::spawn_blocking(move || -> Result<bool> {
        use std::io::Read as _;
        let file =
            File::open(&source).with_context(|| format!("cannot open {}", source.display()))?;
        let mut archive = zip::ZipArchive::new(file).context("not a ZIP .hmod archive")?;
        let mut icon_bytes = None;
        for candidate in ["icon.png", "pack.png", "icon.jpg", "icon.webp"] {
            let Ok(mut entry) = archive.by_name(candidate) else {
                continue;
            };
            if entry.size() > MAX_ICON_BYTES {
                continue;
            }
            let mut bytes = Vec::with_capacity(entry.size().min(MAX_ICON_BYTES) as usize);
            (&mut entry)
                .take(MAX_ICON_BYTES + 1)
                .read_to_end(&mut bytes)
                .ok();
            if bytes.is_empty() || bytes.len() as u64 > MAX_ICON_BYTES {
                continue;
            }
            icon_bytes = Some(bytes);
            break;
        }
        let Some(bytes) = icon_bytes else {
            return Ok(false);
        };
        let preview = process_icon_bytes(&bytes)?;
        write_atomic(&target, &preview)?;
        Ok(true)
    })
    .await
    .context("Horizon icon extraction worker failed")??;
    Ok(extracted.then_some(path))
}

fn process_icon_bytes(bytes: &[u8]) -> Result<Vec<u8>> {
    let decoded = image::load_from_memory(bytes)
        .context("could not decode project icon")?
        .to_rgba8();
    let side = decoded.width().min(decoded.height());
    if side == 0 {
        anyhow::bail!("project icon has zero dimensions");
    }
    let x = (decoded.width() - side) / 2;
    let y = (decoded.height() - side) / 2;
    let square = image::imageops::crop_imm(&decoded, x, y, side, side).to_image();
    let preview = image::imageops::resize(&square, 96, 96, image::imageops::FilterType::Triangle);
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(preview)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .context("could not encode project icon preview")?;
    Ok(encoded.into_inner())
}

pub(crate) async fn download_installed_project_icon(
    client: &HttpClient,
    layout: &Layout,
    category: &str,
    sha1: &str,
    icon_url: &str,
) -> Result<Option<PathBuf>> {
    if sha1.len() != 40 || !sha1.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        anyhow::bail!("invalid installed mod SHA-1");
    }
    let Some(profile) = lookup_profile(category) else {
        anyhow::bail!("unsupported installed project category");
    };
    let path = layout
        .meta()
        .join(profile.cache_directory)
        .join("icons")
        .join(format!("{}.png", sha1.to_ascii_lowercase()));
    if !path.is_file() {
        download_project_icon(client.inner(), icon_url, &path).await?;
    }
    Ok(path.is_file().then_some(path))
}

async fn download_project_icon(client: &Client, icon_url: &str, path: &Path) -> Result<()> {
    let parsed = Url::parse(icon_url).context("invalid project icon URL")?;
    if parsed.scheme() != "https" {
        anyhow::bail!("project icon must use HTTPS");
    }
    let host = parsed.host_str().unwrap_or_default();
    let allowed = matches!(
        host,
        "cdn.modrinth.com"
            | "cdn-raw.modrinth.com"
            | "media.forgecdn.net"
            | "mediafilez.forgecdn.net"
            | "mediafiles.forgecdn.net"
            | "horizon-rust.github.io"
    );
    if !allowed || has_svg_extension(parsed.path()) {
        anyhow::bail!("project icon host is not trusted");
    }
    let mut response = client.get(parsed).send().await?.error_for_status()?;
    if !is_allowed_icon_url(response.url()) {
        anyhow::bail!("project icon redirected to an untrusted host");
    }
    let content_length = response.content_length();
    if content_length.is_some_and(|length| length > MAX_ICON_BYTES) {
        anyhow::bail!("project icon is too large");
    }
    let mut bytes = Vec::with_capacity(content_length.unwrap_or(0).min(MAX_ICON_BYTES) as usize);
    while let Some(chunk) = response.chunk().await? {
        if bytes.len().saturating_add(chunk.len()) as u64 > MAX_ICON_BYTES {
            anyhow::bail!("project icon is too large");
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        anyhow::bail!("project icon has an invalid size");
    }
    let preview_bytes = tokio::task::spawn_blocking(move || process_icon_bytes(&bytes))
        .await
        .context("project icon preview worker failed")??;
    write_atomic_async(path, preview_bytes).await?;
    Ok(())
}

fn has_svg_extension(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("svg"))
}

fn is_allowed_icon_url(url: &Url) -> bool {
    url.scheme() == "https"
        && matches!(
            url.host_str(),
            Some(
                "cdn.modrinth.com"
                    | "cdn-raw.modrinth.com"
                    | "media.forgecdn.net"
                    | "mediafilez.forgecdn.net"
                    | "mediafiles.forgecdn.net"
                    | "horizon-rust.github.io"
            )
        )
        && !has_svg_extension(url.path())
}

fn is_curseforge_project_url(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && matches!(
                url.host_str(),
                Some("curseforge.com" | "www.curseforge.com")
            )
    })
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

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// CurseForge's file fingerprint is MurmurHash2 (seed 1) over file bytes with
/// ASCII tab/newline/carriage-return/space bytes removed. The first pass gets
/// the filtered length for the hash seed; the second pass streams the content.
fn curseforge_fingerprint(path: &Path) -> io::Result<u32> {
    const M: u32 = 0x5bd1_e995;
    let mut length = 0u32;
    let mut first = BufReader::new(File::open(path)?);
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = first.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        for byte in &buffer[..count] {
            if !is_curseforge_whitespace(*byte) {
                length = length.saturating_add(1);
            }
        }
    }

    let mut hash = 1u32 ^ length;
    let mut block = [0u8; 4];
    let mut used = 0usize;
    let mut second = BufReader::new(File::open(path)?);
    loop {
        let count = second.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        for byte in &buffer[..count] {
            if is_curseforge_whitespace(*byte) {
                continue;
            }
            block[used] = *byte;
            used += 1;
            if used == 4 {
                let mut value = u32::from_le_bytes(block);
                value = value.wrapping_mul(M);
                value ^= value >> 24;
                value = value.wrapping_mul(M);
                hash = hash.wrapping_mul(M) ^ value;
                used = 0;
            }
        }
    }

    match used {
        3 => {
            hash ^= (block[2] as u32) << 16;
            hash ^= (block[1] as u32) << 8;
            hash ^= block[0] as u32;
            hash = hash.wrapping_mul(M);
        }
        2 => {
            hash ^= (block[1] as u32) << 8;
            hash ^= block[0] as u32;
            hash = hash.wrapping_mul(M);
        }
        1 => {
            hash ^= block[0] as u32;
            hash = hash.wrapping_mul(M);
        }
        _ => {}
    }
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(M);
    hash ^= hash >> 15;
    Ok(hash)
}

fn is_curseforge_whitespace(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\r' | b' ')
}

#[cfg(test)]
mod tests {
    use super::{
        curseforge_fingerprint, exact_name_match, extract_horizon_mod_icon,
        is_curseforge_whitespace, lookup_profile, normalize_name, strip_shaderpack_version_suffix,
    };
    use crate::layout::Layout;
    use serde_json::json;
    use std::io::Write as _;

    #[tokio::test]
    async fn extracts_horizon_mod_icon_from_hmod_archive() {
        let tmp = tempfile::tempdir().expect("temporary directory");
        let hmod = tmp.path().join("zoom.hmod");
        let mut png = std::io::Cursor::new(Vec::new());
        let pixels = image::RgbaImage::from_pixel(8, 8, image::Rgba([30, 200, 120, 255]));
        image::DynamicImage::ImageRgba8(pixels)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let file = std::fs::File::create(&hmod).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("icon.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(png.get_ref()).unwrap();
        zip.finish().unwrap();

        let layout = Layout::new(tmp.path().join("data"));
        let sha1 = "a".repeat(40);
        let icon = extract_horizon_mod_icon(&layout, "mods", &sha1, &hmod)
            .await
            .expect("extract icon")
            .expect("icon present");
        assert!(icon.is_file());
        let decoded = image::open(&icon).expect("valid PNG icon");
        assert_eq!((decoded.width(), decoded.height()), (96, 96));
    }

    #[test]
    fn normalizes_project_names_without_spaces_or_punctuation() {
        assert_eq!(normalize_name("Simple Voice Chat"), "simplevoicechat");
        assert_eq!(normalize_name("simple-voice_chat"), "simplevoicechat");
    }

    #[test]
    fn exact_matching_does_not_accept_similar_but_different_projects() {
        let candidate = json!({ "title": "Sodium Extra", "slug": "sodium-extra" });
        assert!(!exact_name_match(
            &candidate,
            &["Sodium".into()],
            &["title"],
            &["slug"]
        ));
        assert!(exact_name_match(
            &candidate,
            &["Sodium Extra".into()],
            &["title"],
            &["slug"]
        ));
    }

    #[test]
    fn curseforge_whitespace_filter_matches_documented_bytes() {
        assert!(is_curseforge_whitespace(b' '));
        assert!(is_curseforge_whitespace(b'\n'));
        assert!(!is_curseforge_whitespace(b'0'));
    }

    #[test]
    fn curseforge_fingerprint_ignores_ascii_whitespace() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let plain = dir.path().join("plain.jar");
        let spaced = dir.path().join("spaced.jar");
        std::fs::write(&plain, b"mod-file-bytes").expect("write plain jar");
        std::fs::write(&spaced, b"mod- file-\nbytes").expect("write whitespace jar");
        assert_eq!(
            curseforge_fingerprint(&plain).expect("plain fingerprint"),
            curseforge_fingerprint(&spaced).expect("whitespace fingerprint"),
        );
    }
    #[test]
    fn lookup_profiles_separate_mods_and_shaderpacks() {
        let mods = lookup_profile("mods").expect("mods profile");
        let shaders = lookup_profile("shaderpacks").expect("shaderpacks profile");
        assert_eq!(mods.modrinth_type, "mod");
        assert_eq!(mods.curseforge_class_id, 6);
        assert_eq!(mods.curseforge_path, "mc-mods");
        assert_eq!(shaders.modrinth_type, "shader");
        assert_eq!(shaders.curseforge_class_id, 6552);
        assert_eq!(shaders.curseforge_path, "shaders");
        assert_ne!(mods.cache_directory, shaders.cache_directory);
        assert!(lookup_profile("resourcepacks").is_none());
    }

    #[test]
    fn shaderpack_filename_search_adds_versionless_project_name() {
        assert_eq!(
            strip_shaderpack_version_suffix("ComplementaryReimagined_r5.5.1"),
            "ComplementaryReimagined".to_owned(),
        );
        assert_eq!(
            strip_shaderpack_version_suffix("BSL_v8.2.02"),
            "BSL".to_owned(),
        );
        assert_eq!(
            strip_shaderpack_version_suffix("ShaderPack_v5"),
            "ShaderPack".to_owned(),
        );
        assert_eq!(
            strip_shaderpack_version_suffix("Sildurs Vibrant Shaders"),
            "Sildurs Vibrant Shaders".to_owned(),
        );
    }
}
