//! Long-running work: version lists, install, repair and the game itself.

use std::sync::{Arc, Mutex};
use std::sync::atomic::Ordering;
use std::time::Instant;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::collections::HashMap;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use stl_fetch::{Downloader, Item, Progress, is_sha1};
use tokio_util::sync::CancellationToken;

use super::{Event, JobKind, Shared};
use crate::instance::{ExternalInstanceImport, Instance, Loader, LoaderKind};
use crate::player::Player;
use crate::season::{self, SeasonInstance, SeasonLoaderKind, SeasonManifest};

pub(super) fn load_season_manifest(shared: Arc<Shared>, url: String) {
    if url.trim().is_empty() {
        return;
    }

    tokio::spawn(async move {
        let fetched = async {
            let manifest = shared.client.get_json::<SeasonManifest>(&url).await?;
            manifest.validate()?;
            stl_fetch::write_json(&shared.layout.season_manifest(), &manifest)?;
            Ok::<_, anyhow::Error>(manifest)
        }
        .await;

        let (manifest, error) = match fetched {
            Ok(manifest) => (Some(manifest), None),
            Err(network_error) => {
                let cached = stl_fetch::read_json::<SeasonManifest>(
                    &shared.layout.season_manifest(),
                );
                match cached {
                    Ok(manifest) if manifest.validate().is_ok() => (
                        Some(manifest),
                        Some(format!("Using the saved server season: {network_error:#}")),
                    ),
                    _ => (None, Some(format!("Cannot load server season: {network_error:#}"))),
                }
            }
        };

        shared.emit(Event::SeasonManifestLoaded { manifest, error });
    });
}

pub(super) fn install_season(shared: Arc<Shared>, manifest: SeasonManifest) {
    if let Err(error) = manifest.validate() {
        shared.emit(Event::Error(format!("Invalid season manifest: {error:#}")));
        return;
    }

    let id = season::instance_id(&manifest.season.id);
    let cancel = CancellationToken::new();
    {
        let mut job = shared.job.lock().unwrap();
        let game = shared.game.lock().unwrap();
        if job.is_some() || game.is_some() {
            drop((job, game));
            shared.emit(Event::Error(
                "Stop the current task or game before installing a season.".into(),
            ));
            return;
        }
        *job = Some((id.clone(), cancel.clone()));
    }

    *shared.progress.lock().unwrap() = Arc::new(Progress::default());
    *shared.season_content_progress.lock().unwrap() = Arc::new(Progress::default());
    shared.emit(Event::JobStarted {
        instance: id.clone(),
        kind: JobKind::SeasonInstall,
    });

    tokio::spawn(async move {
        let result = install_season_files(&shared, &id, &manifest, cancel.clone()).await;
        *shared.job.lock().unwrap() = None;
        let result = result.map_err(|error| {
            let message = if cancel.is_cancelled() {
                "Cancelled.".to_owned()
            } else {
                format!("{error:#}")
            };
            shared.logger.log(&format!("season install {id}: {message}"));
            message
        });

        if result.is_ok() {
            shared.send_instances();
        }
        shared.emit(Event::JobFinished(result));
    });
}

async fn install_season_files(
    shared: &Arc<Shared>,
    instance_id: &str,
    manifest: &SeasonManifest,
    cancel: CancellationToken,
) -> Result<usize> {
    let season = &manifest.season;
    let instance_dir = shared.layout.instance(instance_id);
    tokio::fs::create_dir_all(&instance_dir).await?;

    let mut instance = if instance_dir.join("instance.json").is_file() {
        let existing = crate::instance::load(&shared.layout, instance_id)?;
        let belongs_to_season = existing
            .season
            .as_ref()
            .is_some_and(|metadata| metadata.id == season.id);
        if !belongs_to_season {
            bail!("season instance id is already used by another instance");
        }
        existing
    } else {
        Instance::default()
    };
    instance.id = instance_id.to_owned();
    instance.name = season.name.clone();
    instance.version = season.minecraft.version.clone();
    instance.loader = match season.loader.kind {
        SeasonLoaderKind::Vanilla => Loader::Vanilla,
        SeasonLoaderKind::Fabric => Loader::Fabric {
            version: season.loader.version.clone().unwrap_or_default(),
        },
        SeasonLoaderKind::Forge => Loader::Forge {
            version: season.loader.version.clone().unwrap_or_default(),
        },
        SeasonLoaderKind::NeoForge => Loader::NeoForge {
            version: season.loader.version.clone().unwrap_or_default(),
        },
    };
    instance.memory_mb = season.memory.default_mb;
    instance.java_path = None;
    instance.icon_path = None;
    instance.season = Some(SeasonInstance {
        id: season.id.clone(),
        revision: season.revision,
        server_address: season.server_address.clone(),
    });

    shared.emit(Event::JobLog("Preparing the season instance".into()));
    shared.emit(Event::JobStage("Installing Minecraft and mod loader"));
    let plan = tokio::select! {
        _ = cancel.cancelled() => bail!("season installation cancelled"),
        plan = shared.planner.plan(&instance, None, false) => plan?,
    };
    if let Some(required_java) = &season.java
        && plan.java_major != required_java.major
    {
        bail!(
            "season manifest requires Java {}, but Minecraft metadata requires Java {}",
            required_java.major,
            plan.java_major
        );
    }

    shared.emit(Event::JobLog(format!(
        "Prepared the Minecraft {} / {} install plan ({} managed files)",
        season.minecraft.version,
        season.loader.version.as_deref().unwrap_or("Vanilla"),
        plan.files.len(),
    )));

    let downloader = Downloader {
        client: shared.client.clone(),
        concurrency: shared.settings.lock().unwrap().concurrency,
    };
    let progress = shared.progress.lock().unwrap().clone();
    let installed_files = crate::engine::install(
        &plan,
        &downloader,
        shared.index.clone(),
        false,
        progress,
        cancel.clone(),
    )
    .await?;

    shared.emit(Event::JobLog(format!(
        "Minecraft and mod loader are ready ({} files downloaded)",
        installed_files
    )));
    shared.emit(Event::JobStage("Downloading season mods and configuration"));
    let content_progress = shared.season_content_progress.lock().unwrap().clone();
    let log_shared = shared.clone();
    let log: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |message| {
        log_shared.emit(Event::JobLog(message));
    });
    season::install_content(
        shared.client.inner().clone(),
        &instance_dir,
        &season.content,
        content_progress,
        cancel.clone(),
        log,
    )
    .await?;

    if let Some(icon_url) = &season.icon_url {
        shared.emit(Event::JobStage("Downloading season icon"));
        shared.emit(Event::JobLog("Downloading season icon".into()));
        let icon_path = instance_dir.join("season-icon");
        match season::download_icon(
            shared.client.inner(),
            icon_url,
            &icon_path,
            cancel.clone(),
        )
        .await
        {
            Ok(()) => instance.icon_path = Some(icon_path),
            Err(error) => {
                shared.emit(Event::JobLog(format!(
                    "Could not download the season icon: {error:#}"
                )));
                shared.emit(Event::Warning(format!(
                    "Season installed, but its icon could not be downloaded: {error:#}"
                )));
            }
        }
    }

    if cancel.is_cancelled() {
        bail!("season installation cancelled");
    }

    shared.emit(Event::JobStage("Finishing season setup"));
    shared.emit(Event::JobLog("Saving season instance metadata".into()));
    crate::instance::save(&shared.layout, instance)?;
    shared.emit(Event::JobLog("Season installation completed".into()));
    Ok(installed_files + season.content.len())
}

pub(super) fn load_versions(shared: Arc<Shared>) {
    tokio::spawn(async move {
        match shared.planner.versions().await {
            Ok((versions, offline)) => shared.emit(Event::Versions { versions, offline }),
            Err(e) => shared.emit(Event::VersionsFailed(format!("{e:#}"))),
        }
    });
}

pub(super) fn load_loaders(shared: Arc<Shared>, game_version: String, loader: LoaderKind) {
    tokio::spawn(async move {
        let loaders = shared.planner.loader_versions(loader, &game_version).await
            .map_err(|e| format!("{e:#}"));
        shared.emit(Event::Loaders { game_version, loader, loaders });
    });
}

pub(super) fn install_default_java(shared: Arc<Shared>) {
    const COMPONENT: &str = "java-runtime-delta";
    let progress = Arc::new(Progress::default());
    let task_id = shared.begin_download_task("Installing Java 21".into(), progress.clone());
    tokio::spawn(async move {
        let result: Result<PathBuf> = async {
            let java_dir = shared.layout.java();
            let runtime = stl_java::runtime_files(
                &shared.planner.cache,
                &shared.planner.endpoints,
                shared.planner.platform,
                COMPONENT,
                &java_dir,
                false,
            )
            .await
            .context("Failed to fetch Java 21 runtime metadata")?;

            let downloader = Downloader {
                client: shared.client.clone(),
                concurrency: shared.settings.lock().unwrap().concurrency,
            };
            let cancel = CancellationToken::new();
            downloader
                .ensure(runtime.items, shared.index.clone(), false, progress, cancel)
                .await?;
            let _ = shared.index.save();
            for dir in &runtime.dirs {
                std::fs::create_dir_all(dir)?;
            }
            for link in &runtime.links {
                crate::engine::make_link(link)?;
            }
            Ok(stl_java::java_executable(
                &java_dir,
                COMPONENT,
                shared.planner.platform,
            ))
        }
        .await;

        shared.finish_download_task(task_id);
        match result {
            Ok(exe) => {
                shared.emit(Event::Warning(format!(
                    "Java 21 installed: {}",
                    exe.display()
                )));
            }
            Err(error) => shared.fail(error),
        }
    });
}

pub(super) fn delete(shared: &Shared, id: &str) {
    let busy = [&shared.job, &shared.game]
        .iter()
        .any(|slot| slot.lock().unwrap().as_ref().is_some_and(|(i, _)| i == id));
    if busy {
        shared.emit(Event::Error("This instance is in use.".into()));
        return;
    }
    if let Err(e) = crate::instance::delete(&shared.layout, id) {
        shared.fail(e.context("cannot delete the instance"));
    }
    shared.send_instances();
}

pub(super) fn start(shared: Arc<Shared>, id: String, kind: JobKind, nickname: Option<String>) {
    let cancel = CancellationToken::new();
    {
        let mut job = shared.job.lock().unwrap();
        let game = shared.game.lock().unwrap();
        let refusal = if job.is_some() {
            Some("Another download is already running.")
        } else if game.is_some() {
            Some("Stop the running game first.")
        } else {
            None
        };
        if let Some(message) = refusal {
            drop((job, game));
            shared.emit(Event::Error(message.into()));
            return;
        }
        *job = Some((id.clone(), cancel.clone()));
    }
    let progress = Arc::new(Progress::default());
    *shared.progress.lock().unwrap() = progress.clone();
    let task_id = shared.begin_download_task(
        format!("{} · {}", if kind == JobKind::Repair { "Repairing Minecraft" } else { "Preparing Minecraft" }, id),
        progress,
    );
    shared.emit(Event::JobStarted {
        instance: id.clone(),
        kind,
    });

    tokio::spawn(async move {
        let result = run(&shared, &id, kind, nickname, cancel.clone()).await;
        *shared.job.lock().unwrap() = None;
        shared.finish_download_task(task_id);
        let result = result.map_err(|e| {
            let message = if cancel.is_cancelled() {
                "Cancelled.".into()
            } else {
                format!("{e:#}")
            };
            shared.logger.log(&format!("{kind:?} {id}: {message}"));
            message
        });
        shared.emit(Event::JobFinished(result));
    });
}

async fn run(
    shared: &Arc<Shared>,
    id: &str,
    kind: JobKind,
    nickname: Option<String>,
    cancel: CancellationToken,
) -> Result<usize> {
    let started = Instant::now();
    let instance = crate::instance::load(&shared.layout, id)?;
    // Game ownership is checked before anything is prepared for a full launch.
    let player = match kind {
        JobKind::Repair => None,
        JobKind::SeasonInstall => bail!("season installation cannot launch the game"),
        // Modpacks use the dedicated `install_mrpack` pipeline. They must not
        // enter the normal instance repair/launch path.
        JobKind::ModpackInstall => bail!("modpack installation must use the modpack installer"),
        JobKind::Play => {
            shared.emit(Event::JobStage("Checking account"));
            let session = shared.auth.lock().await.session().await?;
            let session =
                session.context("Sign in with a Microsoft account that owns Minecraft.")?;
            Some(Player::owner(&session))
        }
        #[cfg(feature = "test-launch")]
        JobKind::PlayDemo => Some(Player::demo(nickname.as_deref().unwrap_or_default())?),
    };
    #[cfg(not(feature = "test-launch"))]
    let _ = nickname;

    shared.emit(Event::JobStage("Reading metadata"));
    let repair = kind == JobKind::Repair;
    let default_java = {
        let configured = shared.settings.lock().unwrap().default_java_path.clone();
        let trimmed = configured.trim();
        (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
    };
    let plan = tokio::select! {
        _ = cancel.cancelled() => bail!("cancelled"),
        plan = shared.planner.plan(&instance, default_java.as_deref(), repair) => plan?,
    };

    shared.emit(Event::JobStage(if repair {
        "Checking every file"
    } else {
        "Checking files"
    }));
    let downloader = Downloader {
        client: shared.client.clone(),
        concurrency: shared.settings.lock().unwrap().concurrency,
    };
    let progress = shared.progress.lock().unwrap().clone();
    let index = shared.index.clone();
    let count =
        crate::engine::install(&plan, &downloader, index, repair, progress, cancel.clone()).await?;

    let Some(player) = player else {
        return Ok(count);
    };
    if cancel.is_cancelled() {
        bail!("cancelled");
    }
    let platform = shared.planner.platform;
    let spec = crate::engine::launch_spec(&plan, &shared.layout, &instance, &player, platform)?;
    shared.logger.log(&format!(
        "launching {id}: prepared in {} ms, {count} files downloaded",
        started.elapsed().as_millis()
    ));

    let stop = CancellationToken::new();
    *shared.game.lock().unwrap() = Some((id.to_owned(), stop.clone()));
    let instance_log = shared
        .instance_logs
        .lock()
        .unwrap()
        .entry(id.to_owned())
        .or_insert_with(|| Arc::new(Mutex::new(crate::service::LogBuffer::default())))
        .clone();
    instance_log.lock().unwrap().lines.clear();
    shared.log.lock().unwrap().lines.clear();
    shared.emit(Event::GameStarted {
        instance: id.to_owned(),
    });

    let game = shared.clone();
    tokio::spawn(async move {
        let log = instance_log.clone();
        let global_log = game.log.clone();
        let notify = game.notify.clone();
        let last_notify_ms = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let launch_time = Instant::now();
        let sink = move |line: &str| {
            log.lock().unwrap().push(line.to_owned());
            global_log.lock().unwrap().push(line.to_owned());
            let now_ms = launch_time.elapsed().as_millis() as u64;
            let prev = last_notify_ms.load(Ordering::Relaxed);
            if now_ms.saturating_sub(prev) >= 30
                && last_notify_ms
                    .compare_exchange(prev, now_ms, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                notify();
            }
        };
        let result = stl_java::run(spec, sink, stop).await;
        // Always flush one final repaint so trailing log lines show immediately.
        (game.notify)();
        *game.game.lock().unwrap() = None;
        match result {
            Ok(code) => {
                game.logger.log(&format!("game exited with {code:?}"));
                game.emit(Event::GameExited(code));
            }
            Err(e) => {
                game.emit(Event::GameExited(None));
                game.fail(e);
            }
        }
    });
    Ok(count)
}


pub(super) fn import_external_instances(
    shared: Arc<Shared>,
    imports: Vec<ExternalInstanceImport>,
) {
    if imports.is_empty() {
        shared.emit(Event::InstancesImported(Ok(Vec::new())));
        return;
    }
    let progress = Arc::new(Progress::default());
    progress.files_total.store(imports.len() as u64, Ordering::Relaxed);
    let task_id = shared.begin_download_task(
        format!("Importing {} instance(s)", imports.len()),
        progress.clone(),
    );
    tokio::spawn(async move {
        let layout = shared.layout.clone();
        let task_progress = progress.clone();
        let result = tokio::task::spawn_blocking(move || {
            let mut ids = Vec::with_capacity(imports.len());
            for import in imports {
                ids.push(crate::instance::import_external(&layout, import)?);
                task_progress.files_done.fetch_add(1, Ordering::Relaxed);
            }
            Ok::<_, anyhow::Error>(ids)
        })
        .await
        .map_err(|error| format!("Import task failed: {error}"))
        .and_then(|result| result.map_err(|error| format!("{error:#}")));

        shared.finish_download_task(task_id);
        if result.is_ok() {
            shared.send_instances();
        }
        shared.emit(Event::InstancesImported(result));
    });
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrpackManifest {
    format_version: u32,
    game: String,
    name: Option<String>,
    version_id: Option<String>,
    files: Vec<MrpackFile>,
    dependencies: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MrpackFile {
    path: String,
    hashes: HashMap<String, String>,
    #[serde(default)]
    downloads: Vec<String>,
    file_size: Option<u64>,
    env: Option<MrpackEnvironment>,
}

#[derive(Debug, Deserialize)]
struct MrpackEnvironment {
    client: Option<String>,
}

fn read_mrpack_manifest(archive_path: &Path) -> Result<MrpackManifest> {
    const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
    let file = File::open(archive_path)
        .with_context(|| format!("Cannot open modpack: {}", archive_path.display()))?;
    let mut archive = zip::ZipArchive::new(file).context("Invalid .mrpack ZIP archive")?;
    let mut entry = archive
        .by_name("modrinth.index.json")
        .context("This archive does not contain modrinth.index.json")?;
    let mut bytes = Vec::with_capacity(entry.size().min(MAX_MANIFEST_BYTES) as usize);
    (&mut entry)
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        bail!("Modpack manifest is unexpectedly large.");
    }
    let manifest: MrpackManifest = serde_json::from_slice(&bytes)
        .context("Cannot parse modrinth.index.json")?;
    if manifest.format_version != 1 || manifest.game != "minecraft" {
        bail!("Unsupported modpack format or game. Expected Modrinth format v1 for Minecraft.");
    }
    if manifest.files.len() > 10_000 {
        bail!("Modpack contains too many files.");
    }
    Ok(manifest)
}

fn safe_mrpack_relative_path(raw: &str) -> Result<PathBuf> {
    if raw.trim().is_empty() || raw.contains(['\\', ':', '\0']) {
        bail!("Modpack contains an unsafe file path.");
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        bail!("Modpack contains an absolute file path.");
    }
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            bail!("Modpack contains a path traversal entry.");
        }
    }
    Ok(path.to_path_buf())
}

fn reject_reserved_mrpack_path(relative: &Path) -> Result<()> {
    let first = relative
        .components()
        .find_map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .context("Modpack contains an empty file path.")?;
    let first = first.to_ascii_lowercase();
    if first.starts_with(".blaze-") || first == "instance.json" || first == "season-icon" {
        bail!("Modpack cannot write reserved launcher file: {first}");
    }
    Ok(())
}

fn ensure_no_symlink_parent(root: &Path, relative: &Path) -> Result<()> {
    let mut current = root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            bail!("Modpack contains an unsafe file path.");
        };
        current.push(name);
        let has_more = components.peek().is_some();
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                bail!("Modpack cannot write through a symbolic link.");
            }
            Ok(metadata) if has_more && !metadata.is_dir() => {
                bail!("Modpack path parent is not a directory.");
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn allowed_mrpack_url(raw: &str) -> Result<()> {
    let url = reqwest::Url::parse(raw).context("Modpack contains an invalid download URL")?;
    if url.scheme() != "https" {
        bail!("Modpack downloads must use HTTPS.");
    }
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let allowed = [
        "cdn.modrinth.com",
        "github.com",
        "raw.githubusercontent.com",
        "gitlab.com",
        "edge.forgecdn.net",
        "media.forgecdn.net",
    ];
    if !allowed.iter().any(|domain| host == *domain || host.ends_with(&format!(".{domain}"))) {
        bail!("Modpack download host is not allowed: {host}");
    }
    Ok(())
}

fn mrpack_instance(manifest: &MrpackManifest, mut instance: Instance) -> Result<Instance> {
    let game_version = manifest
        .dependencies
        .get("minecraft")
        .context("Modpack manifest does not specify a Minecraft version")?;
    instance.name = if instance.name.trim().is_empty() {
        manifest.name.clone().or_else(|| manifest.version_id.clone()).unwrap_or_else(|| "Imported Modpack".into())
    } else {
        instance.name.trim().to_owned()
    };
    instance.version = game_version.clone();
    instance.loader = if let Some(version) = manifest.dependencies.get("fabric-loader") {
        Loader::Fabric { version: version.clone() }
    } else if let Some(version) = manifest.dependencies.get("forge") {
        Loader::Forge { version: version.clone() }
    } else if let Some(version) = manifest.dependencies.get("neoforge") {
        Loader::NeoForge { version: version.clone() }
    } else if manifest.dependencies.contains_key("quilt-loader") {
        bail!("This modpack requires a mod loader that is not supported by this Blaze build yet.");
    } else {
        Loader::Vanilla
    };
    Ok(instance)
}

fn mrpack_download_items(manifest: &MrpackManifest, instance_dir: &Path) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    for file in &manifest.files {
        if file.env.as_ref().and_then(|env| env.client.as_deref()) == Some("unsupported") {
            continue;
        }
        let relative = safe_mrpack_relative_path(&file.path)?;
        reject_reserved_mrpack_path(&relative)?;
        let sha1 = file.hashes.get("sha1").context("Modpack file is missing its SHA-1 hash")?;
        if !is_sha1(sha1) {
            bail!("Modpack contains an invalid SHA-1 hash for {}", file.path);
        }
        let url = file.downloads.iter().find(|url| allowed_mrpack_url(url).is_ok())
            .context("Modpack file has no supported HTTPS download URL")?
            .clone();
        allowed_mrpack_url(&url)?;
        if file.file_size.is_some_and(|size| size > 1024 * 1024 * 1024) {
            bail!("Modpack file is larger than 1 GiB: {}", file.path);
        }
        items.push(Item {
            url,
            dest: instance_dir.join(relative),
            sha1: Some(sha1.clone()),
            size: file.file_size,
            executable: false,
        });
    }
    Ok(items)
}

fn extract_mrpack_overrides(archive_path: &Path, instance_dir: &Path) -> Result<usize> {
    const MAX_OVERRIDE_BYTES: u64 = 1024 * 1024 * 1024;
    extract_mrpack_overrides_with_limit(archive_path, instance_dir, MAX_OVERRIDE_BYTES)
}

fn extract_mrpack_overrides_with_limit(
    archive_path: &Path,
    instance_dir: &Path,
    max_override_bytes: u64,
) -> Result<usize> {
    let file = File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file).context("Invalid modpack ZIP archive")?;
    let mut extracted = 0usize;
    let mut total_bytes = 0u64;
    let mut buffer = [0_u8; 64 * 1024];
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let entry_name = entry.name().to_owned();
        let relative_name = entry_name
            .strip_prefix("overrides/")
            .or_else(|| entry_name.strip_prefix("client-overrides/"));
        let Some(relative_name) = relative_name else { continue };
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            bail!("Symbolic links are not allowed in modpack overrides.");
        }
        if entry.is_dir() || entry_name.ends_with('/') {
            continue;
        }
        let relative = safe_mrpack_relative_path(relative_name)?;
        reject_reserved_mrpack_path(&relative)?;
        ensure_no_symlink_parent(instance_dir, &relative)?;
        let destination = instance_dir.join(&relative);
        if !destination.starts_with(instance_dir) {
            bail!("Modpack override path escaped the instance directory.");
        }
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut output = File::create(&destination)?;
        loop {
            let count = entry.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            total_bytes = total_bytes.saturating_add(count as u64);
            if total_bytes > max_override_bytes {
                drop(output);
                let _ = std::fs::remove_file(&destination);
                bail!("Modpack override files exceed the 1 GiB safety limit.");
            }
            output.write_all(&buffer[..count])?;
        }
        output.flush()?;
        extracted += 1;
    }
    Ok(extracted)
}

pub(super) fn install_mrpack(shared: Arc<Shared>, archive: PathBuf, instance: Instance) {
    let cancel = CancellationToken::new();
    let display_name = if instance.name.trim().is_empty() { "modpack".to_owned() } else { instance.name.clone() };
    {
        let mut job = shared.job.lock().unwrap();
        let game = shared.game.lock().unwrap();
        if job.is_some() || game.is_some() {
            drop((job, game));
            shared.emit(Event::Error("Stop the current task or game before importing a modpack.".into()));
            return;
        }
        *job = Some((display_name.clone(), cancel.clone()));
    }
    let progress = Arc::new(Progress::default());
    *shared.progress.lock().unwrap() = progress.clone();
    let task_id = shared.begin_download_task(
        format!("Installing modpack · {}", display_name),
        progress,
    );
    shared.emit(Event::JobStarted { instance: display_name.clone(), kind: JobKind::ModpackInstall });

    tokio::spawn(async move {
        let result = install_mrpack_files(&shared, &archive, instance, cancel.clone()).await;
        *shared.job.lock().unwrap() = None;
        shared.finish_download_task(task_id);
        match result {
            Ok((instance_id, count)) => {
                shared.send_instances();
                shared.emit(Event::InstanceSaved(instance_id));
                shared.emit(Event::JobFinished(Ok(count)));
            }
            Err(error) => {
                let message = if cancel.is_cancelled() { "Cancelled.".to_owned() } else { format!("{error:#}") };
                shared.logger.log(&format!("mrpack import: {message}"));
                shared.emit(Event::JobFinished(Err(message)));
            }
        }
    });
}

async fn install_mrpack_files(
    shared: &Arc<Shared>,
    archive: &Path,
    draft: Instance,
    cancel: CancellationToken,
) -> Result<(String, usize)> {
    if cancel.is_cancelled() { bail!("cancelled"); }
    let archive_for_read = archive.to_path_buf();
    let manifest = tokio::task::spawn_blocking(move || read_mrpack_manifest(&archive_for_read))
        .await??;
    let instance = mrpack_instance(&manifest, draft)?;
    let saved = crate::instance::save(&shared.layout, instance)?;
    let instance_id = saved.id.clone();
    let instance_dir = shared.layout.instance(&instance_id);

    let result = async {
        shared.emit(Event::JobStage("Downloading modpack files"));
        shared.emit(Event::JobLog(format!("Preparing {}", saved.name)));
        let items = mrpack_download_items(&manifest, &instance_dir)?;
        let downloader = Downloader {
            client: shared.client.clone(),
            concurrency: shared.settings.lock().unwrap().concurrency,
        };
        let progress = shared.progress.lock().unwrap().clone();
        let downloaded = downloader.ensure(
            items,
            shared.index.clone(),
            false,
            progress,
            cancel.clone(),
        ).await?;
        if cancel.is_cancelled() { bail!("cancelled"); }
        shared.emit(Event::JobStage("Applying modpack overrides"));
        let archive_for_extract = archive.to_path_buf();
        let instance_dir_for_extract = instance_dir.clone();
        let extracted = tokio::task::spawn_blocking(move || {
            extract_mrpack_overrides(&archive_for_extract, &instance_dir_for_extract)
        }).await??;
        shared.emit(Event::JobLog(format!("Downloaded {downloaded} files and applied {extracted} override files")));
        Ok::<usize, anyhow::Error>(downloaded + extracted)
    }.await;

    match result {
        Ok(count) => Ok((instance_id, count)),
        Err(error) => {
            let _ = crate::instance::delete(&shared.layout, &instance_id);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_zip(path: &Path, entries: &[(&str, &[u8], Option<u32>)]) {
        let file = File::create(path).expect("create zip");
        let mut zip = zip::ZipWriter::new(file);
        for (name, data, mode) in entries {
            let mut opts = zip::write::SimpleFileOptions::default();
            if let Some(mode) = mode {
                opts = opts.unix_permissions(*mode);
            }
            zip.start_file(*name, opts).expect("start file");
            zip.write_all(data).expect("write data");
        }
        zip.finish().expect("finish zip");
    }

    #[test]
    fn mrpack_overrides_reject_reserved_instance_json() {
        let tmp = tempfile::tempdir().expect("tempdir");
        for reserved in ["overrides/instance.json", "client-overrides/INSTANCE.JSON", "overrides/.blaze-foo"] {
            let zip_path = tmp.path().join("pack.mrpack");
            let dest = tmp.path().join("inst");
            std::fs::create_dir_all(&dest).expect("mkdir");
            write_zip(&zip_path, &[(reserved, b"{}", None)]);
            assert!(extract_mrpack_overrides(&zip_path, &dest).is_err(), "{reserved}");
        }
    }

    #[test]
    fn mrpack_overrides_reject_symlinks() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let zip_path = tmp.path().join("symlink.mrpack");
        let dest = tmp.path().join("inst");
        std::fs::create_dir_all(&dest).expect("mkdir");
        {
            let file = File::create(&zip_path).expect("create zip");
            let mut zip = zip::ZipWriter::new(file);
            zip.add_symlink(
                "overrides/evil",
                "/etc/passwd",
                zip::write::SimpleFileOptions::default(),
            )
            .expect("add symlink");
            zip.finish().expect("finish zip");
        }
        assert!(extract_mrpack_overrides(&zip_path, &dest).is_err());
    }

    #[test]
    fn mrpack_overrides_enforce_actual_size_limit() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let zip_path = tmp.path().join("big.mrpack");
        let dest = tmp.path().join("inst");
        std::fs::create_dir_all(&dest).expect("mkdir");
        write_zip(&zip_path, &[("overrides/config/a.txt", b"0123456789abcdef", None)]);
        assert!(extract_mrpack_overrides_with_limit(&zip_path, &dest, 8).is_err());
        assert!(!dest.join("config/a.txt").exists());
    }

    #[test]
    fn mrpack_manifest_enforces_size_limit() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let zip_path = tmp.path().join("huge-manifest.mrpack");
        let payload = vec![b' '; 8 * 1024 * 1024 + 1024];
        write_zip(&zip_path, &[("modrinth.index.json", &payload, None)]);
        assert!(read_mrpack_manifest(&zip_path).is_err());
    }

    #[test]
    fn mrpack_path_rejects_nul_and_traversal() {
        for bad in ["mods/a\0b.jar", "../x.jar", "a\\b.jar", "C:/x.jar", ""] {
            assert!(safe_mrpack_relative_path(bad).is_err(), "{bad:?}");
        }
        assert!(safe_mrpack_relative_path("mods/sodium.jar").is_ok());
    }
}
