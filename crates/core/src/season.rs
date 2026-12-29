//! Server season manifests and their managed instance content.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stl_fetch::{Progress, read_json, safe_join, write_atomic_async, write_json};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

const MANIFEST_SCHEMA: u32 = 1;
const MAX_ARCHIVE_SIZE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_EXTRACTED_SIZE: u64 = 8 * 1024 * 1024 * 1024;
const MAX_ARCHIVE_ENTRIES: usize = 100_000;
const MAX_ICON_SIZE: usize = 5 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SeasonManifest {
    pub schema_version: u32,
    pub season: SeasonDefinition,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SeasonDefinition {
    pub id: String,
    pub revision: u64,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub icon_url: Option<String>,
    /// Server address joined automatically when this season instance launches.
    #[serde(default)]
    pub server_address: Option<String>,
    pub minecraft: SeasonMinecraft,
    pub loader: SeasonLoader,
    #[serde(default)]
    pub java: Option<SeasonJava>,
    pub memory: SeasonMemory,
    #[serde(default)]
    pub content: Vec<SeasonContent>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SeasonMinecraft {
    pub version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeasonLoaderKind {
    Vanilla,
    Fabric,
    Forge,
    #[serde(rename = "neoforge", alias = "neo_forge")]
    NeoForge,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SeasonLoader {
    #[serde(rename = "type")]
    pub kind: SeasonLoaderKind,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SeasonJava {
    pub major: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SeasonMemory {
    pub default_mb: u32,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeasonContentFormat {
    #[default]
    Zip,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SeasonContent {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub format: SeasonContentFormat,
    pub destination: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub strip_prefix: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeasonInstance {
    pub id: String,
    pub revision: u64,
    #[serde(default)]
    pub server_address: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct ManagedFiles {
    files: Vec<String>,
}

impl SeasonManifest {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != MANIFEST_SCHEMA {
            bail!("unsupported season manifest schema {}", self.schema_version);
        }

        let season = &self.season;
        if !valid_identifier(&season.id) {
            bail!("season id must contain only ASCII letters, digits, '-' or '_'");
        }
        if season.revision == 0 {
            bail!("season revision must be greater than zero");
        }
        if season.name.trim().is_empty() {
            bail!("season name cannot be empty");
        }
        if !stl_fetch::is_plain_name(&season.minecraft.version) {
            bail!("invalid Minecraft version in season manifest");
        }

        match season.loader.kind {
            SeasonLoaderKind::Vanilla => {
                if season.loader.version.is_some() {
                    bail!("Vanilla season must not specify a loader version");
                }
            }
            _ => {
                let version = season
                    .loader
                    .version
                    .as_deref()
                    .context("mod loader version is missing")?;
                if !stl_fetch::is_plain_name(version) {
                    bail!("invalid mod loader version in season manifest");
                }
            }
        }

        if season.memory.default_mb < 512 || season.memory.default_mb > 65_536 {
            bail!("season memory allocation must be between 512 and 65536 MB");
        }
        if let Some(java) = &season.java
            && !(8..=99).contains(&java.major)
        {
            bail!("invalid Java major version in season manifest");
        }
        if let Some(icon_url) = &season.icon_url {
            validate_https_url(icon_url, "season icon")?;
        }
        if let Some(address) = &season.server_address {
            validate_server_address(address)?;
        }
        if season.content.len() > 64 {
            bail!("season manifest contains too many content archives");
        }

        let mut ids = HashSet::new();
        let mut destinations: Vec<String> = Vec::new();
        for archive in &season.content {
            if !valid_identifier(&archive.id) {
                bail!("invalid content id: {}", archive.id);
            }
            if !ids.insert(archive.id.as_str()) {
                bail!("duplicate content id: {}", archive.id);
            }
            validate_https_url(&archive.url, &archive.id)?;
            validate_content_destination(&archive.destination)?;
            for existing in &destinations {
                if paths_overlap(existing, &archive.destination) {
                    bail!(
                        "season content destinations overlap: {existing} and {}",
                        archive.destination
                    );
                }
            }
            destinations.push(archive.destination.clone());
            if let Some(prefix) = &archive.strip_prefix {
                validate_relative_path(prefix)?;
            }
            if let Some(hash) = &archive.sha256
                && (hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
            {
                bail!("invalid SHA-256 for content archive {}", archive.id);
            }
        }

        Ok(())
    }
}

fn validate_server_address(value: &str) -> Result<()> {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 255
        || !value.is_ascii()
        || value
            .chars()
            .any(|character| character.is_ascii_whitespace() || character.is_ascii_control())
    {
        bail!("invalid server address in season manifest");
    }

    if value.parse::<std::net::IpAddr>().is_ok() {
        return Ok(());
    }

    let host = if let Some(rest) = value.strip_prefix('[') {
        let (ipv6, suffix) = rest
            .split_once(']')
            .context("invalid bracketed IPv6 server address")?;
        ipv6.parse::<std::net::Ipv6Addr>()
            .context("invalid IPv6 server address")?;

        if !suffix.is_empty() {
            let port = suffix
                .strip_prefix(':')
                .context("invalid text after IPv6 server address")?
                .parse::<u16>()
                .context("server address contains an invalid port")?;
            if port == 0 {
                bail!("server port must be between 1 and 65535");
            }
        }
        return Ok(());
    } else if let Some((host, port)) = value.rsplit_once(':') {
        if host.contains(':') {
            bail!("IPv6 server addresses must be enclosed in brackets");
        }
        let port = port
            .parse::<u16>()
            .context("server address contains an invalid port")?;
        if port == 0 {
            bail!("server port must be between 1 and 65535");
        }
        host
    } else {
        value
    };

    let valid_hostname = !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        });
    if !valid_hostname {
        bail!("invalid hostname in server address");
    }

    Ok(())
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 48
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn validate_https_url(value: &str, label: &str) -> Result<()> {
    let url = reqwest::Url::parse(value).with_context(|| format!("invalid {label} URL"))?;
    if url.scheme() != "https" || url.host_str().is_none() {
        bail!("{label} URL must use HTTPS and include a host");
    }
    Ok(())
}

fn validate_relative_path(value: &str) -> Result<()> {
    if value.is_empty() || value.contains(['\\', ':', '\0']) {
        bail!("invalid relative path: {value:?}");
    }

    let mut normalized = String::with_capacity(value.len());
    for component in Path::new(value).components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_str().context("relative path is not valid UTF-8")?;
                if !normalized.is_empty() {
                    normalized.push('/');
                }
                normalized.push_str(part);
            }
            _ => bail!("unsafe relative path: {value:?}"),
        }
    }

    if normalized.is_empty() || normalized != value {
        bail!("relative path must be normalized: {value:?}");
    }

    Ok(())
}

fn validate_content_destination(value: &str) -> Result<()> {
    validate_relative_path(value)?;

    let first = Path::new(value)
        .components()
        .find_map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .context("content destination is empty")?;

    let first = first.to_ascii_lowercase();
    if first.starts_with(".blaze-") || first == "instance.json" || first == "season-icon" {
        bail!("reserved season content destination: {value}");
    }

    Ok(())
}

fn paths_overlap(left: &str, right: &str) -> bool {
    let left = left.to_ascii_lowercase();
    let right = right.to_ascii_lowercase();

    left == right
        || left
            .strip_prefix(right.as_str())
            .is_some_and(|suffix| suffix.starts_with('/'))
        || right
            .strip_prefix(left.as_str())
            .is_some_and(|suffix| suffix.starts_with('/'))
}

pub(crate) fn instance_id(season_id: &str) -> String {
    format!("season-{season_id}")
}

pub(crate) async fn download_icon(
    client: &reqwest::Client,
    url: &str,
    destination: &Path,
    cancel: CancellationToken,
) -> Result<()> {
    let response = tokio::select! {
        _ = cancel.cancelled() => bail!("season installation cancelled"),
        result = client.get(url).send() => result?,
    }
    .error_for_status()?;

    if response
        .content_length()
        .is_some_and(|size| size > MAX_ICON_SIZE as u64)
    {
        bail!("season icon is larger than 5 MB");
    }
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => bail!("season installation cancelled"),
            next = stream.next() => next,
        };
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk?;
        if bytes.len().saturating_add(chunk.len()) > MAX_ICON_SIZE {
            bail!("season icon is larger than 5 MB");
        }
        bytes.extend_from_slice(&chunk);
    }
    write_atomic_async(destination, bytes).await?;
    Ok(())
}

pub(crate) async fn install_content(
    client: reqwest::Client,
    instance_dir: &Path,
    content: &[SeasonContent],
    progress: Arc<Progress>,
    cancel: CancellationToken,
    log: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<usize> {
    progress
        .files_total
        .store(content.len() as u64, Ordering::Relaxed);
    progress.files_done.store(0, Ordering::Relaxed);
    progress.bytes_total.store(0, Ordering::Relaxed);
    progress.bytes_done.store(0, Ordering::Relaxed);

    let staging_dir = instance_dir.join(".blaze-season-staging");
    if staging_dir.exists() {
        tokio::fs::remove_dir_all(&staging_dir).await?;
    }
    tokio::fs::create_dir_all(&staging_dir).await?;

    let result = stage_and_apply(
        client,
        instance_dir.to_path_buf(),
        staging_dir.clone(),
        content,
        progress,
        cancel,
        log,
    )
    .await;

    let _ = tokio::fs::remove_dir_all(&staging_dir).await;
    result
}

#[allow(clippy::too_many_arguments)]
async fn stage_and_apply(
    client: reqwest::Client,
    instance_dir: PathBuf,
    staging_dir: PathBuf,
    content: &[SeasonContent],
    progress: Arc<Progress>,
    cancel: CancellationToken,
    log: Arc<dyn Fn(String) + Send + Sync>,
) -> Result<usize> {
    let extracted_root = staging_dir.join("files");
    tokio::fs::create_dir_all(&extracted_root).await?;

    let mut staged_files = Vec::new();
    let mut target_paths = HashSet::with_capacity(content.len());

    for (index, archive) in content.iter().enumerate() {
        if cancel.is_cancelled() {
            bail!("season installation cancelled");
        }

        let archive_path = staging_dir.join(format!("archive-{index}.zip"));
        log(format!("Downloading {} archive", archive.id));
        download_archive(
            &client,
            archive,
            &archive_path,
            progress.clone(),
            cancel.clone(),
        )
        .await?;

        log(format!("Extracting {} archive", archive.id));
        let archive_id = archive.id.clone();
        let extracted_root = extracted_root.clone();
        let archive = archive.clone();
        let archive_path_for_extract = archive_path.clone();
        let extracted = tokio::task::spawn_blocking(move || {
            extract_archive(&archive_path_for_extract, &extracted_root, &archive)
        })
        .await??;

        let extracted_count = extracted.len();
        for file in extracted {
            let portable_path = file.relative_path.to_ascii_lowercase();
            if !target_paths.insert(portable_path) {
                bail!(
                    "two season archives contain the same file: {}",
                    file.relative_path
                );
            }
            staged_files.push(file);
        }
        progress.files_done.fetch_add(1, Ordering::Relaxed);
        log(format!(
            "{} archive is ready ({extracted_count} files)",
            archive_id
        ));
    }

    if cancel.is_cancelled() {
        bail!("season installation cancelled");
    }

    log("Applying downloaded season files".into());
    tokio::task::spawn_blocking(move || apply_staged_files(&instance_dir, &staged_files)).await??;

    Ok(content.len())
}

async fn download_archive(
    client: &reqwest::Client,
    archive: &SeasonContent,
    destination: &Path,
    progress: Arc<Progress>,
    cancel: CancellationToken,
) -> Result<()> {
    progress.bytes_total.store(0, Ordering::Relaxed);
    progress.bytes_done.store(0, Ordering::Relaxed);

    let response = tokio::select! {
        _ = cancel.cancelled() => bail!("season installation cancelled"),
        result = client.get(&archive.url).send() => result?,
    }
    .error_for_status()?;

    progress
        .bytes_total
        .store(response.content_length().unwrap_or(0), Ordering::Relaxed);
    progress.bytes_done.store(0, Ordering::Relaxed);

    let mut stream = response.bytes_stream();
    let mut file = tokio::fs::File::create(destination).await?;
    let mut hasher = Sha256::new();
    let mut downloaded = 0_u64;

    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => bail!("season installation cancelled"),
            next = stream.next() => next,
        };
        let Some(chunk) = next else {
            break;
        };
        let chunk = chunk?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > MAX_ARCHIVE_SIZE {
            bail!("season archive {} exceeds the 2 GB limit", archive.id);
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
        progress
            .bytes_done
            .fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }
    file.flush().await?;
    drop(file);

    if let Some(expected) = &archive.sha256 {
        let actual = format!("{:x}", hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            bail!("SHA-256 mismatch for season archive {}", archive.id);
        }
    }

    Ok(())
}

struct StagedFile {
    staged_path: PathBuf,
    relative_path: String,
}

fn extract_archive(
    archive_path: &Path,
    staging_root: &Path,
    content: &SeasonContent,
) -> Result<Vec<StagedFile>> {
    let file = File::open(archive_path)
        .with_context(|| format!("cannot open archive {}", archive_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .with_context(|| format!("{} is not a valid ZIP archive", content.id))?;
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        bail!("season archive {} contains too many entries", content.id);
    }

    let mut staged_files = Vec::with_capacity(archive.len().min(MAX_ARCHIVE_ENTRIES));
    let mut extracted_size = 0_u64;
    // Reuse a single stack buffer for every archive entry.
    let mut buffer = [0_u8; 64 * 1024];

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let entry_name = entry.name().to_owned();
        if entry_name.contains(['\\', ':', '\0']) {
            bail!("unsafe path in season archive {}: {entry_name}", content.id);
        }
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            bail!("symbolic links are not allowed in season archives");
        }

        let Some(mut relative) = entry.enclosed_name() else {
            bail!("unsafe path in season archive {}: {entry_name}", content.id);
        };
        if let Some(prefix) = &content.strip_prefix {
            relative = relative
                .strip_prefix(prefix)
                .with_context(|| format!("archive {} is missing prefix {prefix}", content.id))?
                .to_path_buf();
        }
        if entry.is_dir() || relative.as_os_str().is_empty() {
            continue;
        }

        let relative_text = normalized_relative_path(&relative)?;
        let target_relative = format!("{}/{relative_text}", content.destination);
        let staged_path = safe_join(staging_root, &target_relative)?;

        if let Some(parent) = staged_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut output = File::create(&staged_path)?;

        loop {
            let count = entry.read(&mut buffer)?;
            if count == 0 {
                break;
            }

            extracted_size = extracted_size.saturating_add(count as u64);
            if extracted_size > MAX_EXTRACTED_SIZE {
                bail!(
                    "season archive {} expands beyond the 8 GB limit",
                    content.id
                );
            }

            output.write_all(&buffer[..count])?;
        }
        output.flush()?;
        staged_files.push(StagedFile {
            staged_path,
            relative_path: target_relative,
        });
    }

    Ok(staged_files)
}

fn normalized_relative_path(path: &Path) -> Result<String> {
    let mut out = String::with_capacity(path.as_os_str().len());
    for component in path.components() {
        match component {
            Component::Normal(value) => {
                let value = value.to_str().context("archive path is not valid UTF-8")?;
                if value.contains(['\\', ':', '\0']) {
                    bail!("unsafe path in season archive");
                }
                if !out.is_empty() {
                    out.push('/');
                }
                out.push_str(value);
            }
            Component::CurDir => {}
            _ => bail!("unsafe path in season archive"),
        }
    }
    if out.is_empty() {
        bail!("empty path in season archive");
    }
    Ok(out)
}

fn apply_staged_files(instance_dir: &Path, staged_files: &[StagedFile]) -> Result<()> {
    let marker_path = instance_dir.join(".blaze-season-managed.json");
    let previous = if marker_path.exists() {
        read_json::<ManagedFiles>(&marker_path)?.files
    } else {
        Vec::new()
    };
    let next: Vec<String> = staged_files
        .iter()
        .map(|file| file.relative_path.clone())
        .collect();
    let next_set: HashSet<String> = next.iter().cloned().collect();

    // Remove only files that a previous season revision installed. User files
    // outside this list (worlds, screenshots and custom mods) remain untouched.
    for relative in previous {
        if next_set.contains(&relative) {
            continue;
        }
        let path = safe_join(instance_dir, &relative)?;
        remove_managed_file(instance_dir, &path)?;
    }

    for file in staged_files {
        let destination = safe_join(instance_dir, &file.relative_path)?;
        ensure_no_symlink_parent(instance_dir, &file.relative_path)?;
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&file.staged_path, &destination)
            .with_context(|| format!("cannot install season file {}", file.relative_path))?;
    }

    write_json(&marker_path, &ManagedFiles { files: next })?;
    Ok(())
}

fn remove_managed_file(instance_dir: &Path, path: &Path) -> Result<()> {
    let relative = path.strip_prefix(instance_dir)?.to_string_lossy();
    ensure_no_symlink_parent(instance_dir, relative.as_ref())?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn ensure_no_symlink_parent(instance_dir: &Path, relative: &str) -> Result<()> {
    let mut current = instance_dir.to_path_buf();
    let mut components = Path::new(relative).components().peekable();

    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            bail!("unsafe managed season path: {relative}");
        };
        current.push(name);

        let has_more_components = components.peek().is_some();
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                bail!("season content cannot write through a symbolic link");
            }
            Ok(metadata) if has_more_components && !metadata.is_dir() => {
                bail!("season content path is not a directory");
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_manifest_is_valid() {
        let manifest: SeasonManifest = serde_json::from_str(
            r#"{
                "schema_version": 1,
                "season": {
                    "id": "season-neoforge-1-21-1",
                    "revision": 1,
                    "name": "Example Season",
                    "description": "NeoForge 1.21.1 server season",
                    "server_address": "play.example.com:25565",
                    "minecraft": { "version": "1.21.1" },
                    "loader": { "type": "neoforge", "version": "21.1.268" },
                    "java": { "major": 21 },
                    "memory": { "default_mb": 4096 },
                    "content": [
                        {
                            "id": "mods",
                            "url": "https://example.com/mods.zip",
                            "format": "zip",
                            "destination": "mods",
                            "sha256": null,
                            "strip_prefix": null
                        }
                    ]
                }
            }"#,
        )
        .expect("example season JSON should parse");
        manifest
            .validate()
            .expect("example manifest should be valid");
    }

    #[test]
    fn validates_server_addresses() {
        for address in [
            "play.example.com",
            "play.example.com:25565",
            "127.0.0.1:25565",
            "[::1]:25565",
        ] {
            validate_server_address(address).expect("valid server address should pass");
        }

        for address in [
            "",
            "play.example.com:0",
            "play.example.com:70000",
            "--quickPlayMultiplayer",
            "host name:25565",
            "[not-ipv6]:25565",
        ] {
            assert!(validate_server_address(address).is_err(), "{address}");
        }
    }

    #[test]
    fn rejects_unsafe_content_destinations() {
        for path in ["../mods", "/mods", "mods\\..\\config", "C:/mods"] {
            assert!(validate_relative_path(path).is_err(), "{path}");
        }

        for path in [".blaze-season-staging", "instance.json", "season-icon"] {
            assert!(validate_content_destination(path).is_err(), "{path}");
        }
        assert!(paths_overlap("mods", "mods/extra"));
        assert!(paths_overlap("Mods", "mods/extra"));
        assert!(paths_overlap("mods", "MODS"));
        assert!(!paths_overlap("mods", "config"));
    }

    #[test]
    fn season_instance_metadata_round_trips() {
        let metadata = SeasonInstance {
            id: "survival-season-7".into(),
            revision: 3,
            server_address: Some("play.example.com:25565".into()),
        };
        let json = serde_json::to_string(&metadata).expect("season metadata should serialize");
        let parsed: SeasonInstance =
            serde_json::from_str(&json).expect("season metadata should deserialize");

        assert_eq!(parsed, metadata);
    }

    #[test]
    fn accepts_both_neoforge_spellings_in_manifest() {
        for kind in ["neoforge", "neo_forge"] {
            let json = format!(r#"{{"type":"{kind}","version":"21.1.268"}}"#);
            let loader: SeasonLoader =
                serde_json::from_str(&json).expect("NeoForge loader spelling should parse");
            assert_eq!(loader.kind, SeasonLoaderKind::NeoForge);
        }
    }
}
