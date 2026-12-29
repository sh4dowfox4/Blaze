//! Long-running work: version lists, install, repair and the game itself.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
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
            stl_fetch::write_json_async(&shared.layout.season_manifest(), &manifest).await?;
            Ok::<_, anyhow::Error>(manifest)
        }
        .await;

        let (manifest, error) = match fetched {
            Ok(manifest) => (Some(manifest), None),
            Err(network_error) => {
                let cached =
                    stl_fetch::read_json_async::<SeasonManifest>(&shared.layout.season_manifest())
                        .await;
                match cached {
                    Ok(manifest) if manifest.validate().is_ok() => (
                        Some(manifest),
                        Some(format!("Using the saved server season: {network_error:#}")),
                    ),
                    _ => (
                        None,
                        Some(format!("Cannot load server season: {network_error:#}")),
                    ),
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
        if job.is_some()
            || game
                .as_ref()
                .is_some_and(|(running_id, _)| running_id == &id)
        {
            drop((job, game));
            shared.emit(Event::Error(
                "Stop the current task or this season instance before installing.".into(),
            ));
            return;
        }
        *job = Some((id.clone(), cancel.clone()));
    }

    let progress = Arc::new(Progress::default());
    *shared.progress.lock().unwrap() = progress.clone();
    *shared.season_content_progress.lock().unwrap() = Arc::new(Progress::default());
    let task_id = shared.begin_download_task(
        format!("Installing season · {}", manifest.season.name),
        progress,
    );
    shared.emit(Event::JobStarted {
        instance: id.clone(),
        kind: JobKind::SeasonInstall,
    });

    tokio::spawn(async move {
        let result = install_season_files(&shared, &id, &manifest, task_id, cancel.clone()).await;
        shared.finish_download_task(task_id);
        *shared.job.lock().unwrap() = None;
        let result = result.map_err(|error| {
            let message = if cancel.is_cancelled() {
                "Cancelled.".to_owned()
            } else {
                format!("{error:#}")
            };
            shared
                .logger
                .log(&format!("season install {id}: {message}"));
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
    task_id: u64,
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
    shared.set_download_task_stage(task_id, "Installing Minecraft and mod loader");
    shared.emit(Event::JobStage("Installing Minecraft and mod loader"));
    let plan = tokio::select! {
        _ = cancel.cancelled() => bail!("season installation cancelled"),
        plan = shared.planner.plan(&instance, None, "auto", "hotspot", false) => plan?,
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
    shared.set_download_task_stage(task_id, "Downloading season mods and configuration");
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
        shared.set_download_task_stage(task_id, "Downloading season icon");
        shared.emit(Event::JobStage("Downloading season icon"));
        shared.emit(Event::JobLog("Downloading season icon".into()));
        let icon_path = instance_dir.join("season-icon");
        match season::download_icon(shared.client.inner(), icon_url, &icon_path, cancel.clone())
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

    shared.set_download_task_stage(task_id, "Finishing season setup");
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

fn installed_horizon_game_version(layout: &crate::layout::Layout) -> Option<String> {
    let horizon_dir = layout.root().join("horizon");
    if let Some(lock) = read_horizon_lock(&horizon_dir) {
        return Some(lock.version);
    }
    let entries = std::fs::read_dir(&horizon_dir).ok()?;
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|ft| ft.is_dir())
            && let Some(lock) = read_horizon_lock(&entry.path())
        {
            return Some(lock.version);
        }
    }
    None
}

/// Fills in only an empty Minecraft version for Horizon instances. Explicitly
/// selected versions (for example 26.3) must keep their own Horizon build.
pub(super) fn sync_horizon_instance_versions(shared: &Arc<Shared>) {
    let Some(version) = installed_horizon_game_version(&shared.layout) else {
        return;
    };
    let mut changed = false;
    for mut instance in crate::instance::list(&shared.layout) {
        if !matches!(instance.loader, Loader::Horizon) || !instance.version.trim().is_empty() {
            continue;
        }
        instance.version = version.clone();
        match crate::instance::save(&shared.layout, instance) {
            Ok(saved) => {
                changed = true;
                shared.logger.log(&format!(
                    "Horizon instance {} version filled with {}",
                    saved.id, version
                ));
            }
            Err(error) => shared.logger.log(&format!(
                "could not fill Horizon instance version: {error:#}"
            )),
        }
    }
    if changed {
        shared.send_instances();
    }
}

pub(super) fn load_loader_game_versions(shared: Arc<Shared>, loader: LoaderKind) {
    tokio::spawn(async move {
        let versions = shared
            .planner
            .loader_game_versions(loader)
            .await
            .map_err(|e| format!("{e:#}"));
        shared.emit(Event::LoaderGameVersions { loader, versions });
    });
}

pub(super) fn load_loaders(shared: Arc<Shared>, game_version: String, loader: LoaderKind) {
    tokio::spawn(async move {
        let loaders = shared
            .planner
            .loader_versions(loader, &game_version)
            .await
            .map_err(|e| format!("{e:#}"));
        shared.emit(Event::Loaders {
            game_version,
            loader,
            loaders,
        });
    });
}

pub(super) fn install_default_java(shared: Arc<Shared>) {
    install_custom_java(shared, "mojang".into(), 21, "hotspot".into());
}

fn find_extracted_java_exe(root: &Path, platform: stl_meta::Platform) -> Option<PathBuf> {
    let exe_name = match platform.os {
        "windows" => "javaw.exe",
        _ => "java",
    };
    let candidates = [
        root.join("bin").join(exe_name),
        root.join("Contents")
            .join("Home")
            .join("bin")
            .join(exe_name),
        root.join("jre.bundle")
            .join("Contents")
            .join("Home")
            .join("bin")
            .join(exe_name),
    ];
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            for sub in [
                p.join("bin").join(exe_name),
                p.join("Contents").join("Home").join("bin").join(exe_name),
            ] {
                if sub.is_file() {
                    return Some(sub);
                }
            }
        }
    }
    None
}

fn probe_java_executable(java: &Path) -> Result<crate::gc::JavaProbe> {
    let output = match std::process::Command::new(java).arg("-version").output() {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && java.exists() => {
            bail!(
                "Java binary exists at {}, but the OS cannot execute it (incompatible ELF/dynamic linker, e.g. a musl/Alpine build on glibc Linux). Delete it or re-download Java in Settings → Launcher.",
                java.display()
            );
        }
        Err(err) => {
            return Err(anyhow::Error::new(err)
                .context(format!("cannot execute Java at {}", java.display())));
        }
    };
    let mut combined = String::from_utf8_lossy(&output.stderr).into_owned();
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&stdout);
    }
    if !output.status.success() {
        bail!(
            "Java at {} exited with {} during `-version` check:\n{}",
            java.display(),
            output.status,
            combined.trim()
        );
    }
    crate::gc::parse_java_version_output(&combined).ok_or_else(|| {
        anyhow::anyhow!(
            "Could not parse version from `{} -version`:\n{}",
            java.display(),
            combined.trim()
        )
    })
}

fn sanitize_gc_args(args: &mut Vec<String>, java_major: u8, vm: &str) {
    args.retain(|arg| match arg.as_str() {
        "-XX:+UseG1GC" => crate::gc::check_gc_compatibility("g1gc", java_major, vm).is_ok(),
        "-XX:+UseZGC" => crate::gc::check_gc_compatibility("zgc", java_major, vm).is_ok(),
        "-XX:+ZGenerational" => java_major >= 21 && java_major < 24 && vm != "openj9",
        "-XX:+UseShenandoahGC" => {
            crate::gc::check_gc_compatibility("shenandoah", java_major, vm).is_ok()
        }
        "-XX:+UseParallelGC" => {
            crate::gc::check_gc_compatibility("parallel", java_major, vm).is_ok()
        }
        "-XX:+UseSerialGC" => crate::gc::check_gc_compatibility("serial", java_major, vm).is_ok(),
        "-XX:+UseConcMarkSweepGC" => {
            crate::gc::check_gc_compatibility("cms", java_major, vm).is_ok()
        }
        _ => true,
    });
}

async fn resolve_custom_java_url(
    client: &reqwest::Client,
    distribution: &str,
    version: u8,
    vm: &str,
    platform: stl_meta::Platform,
) -> Result<(String, &'static str)> {
    let (os_adoptium, os_azul, os_bell, ext) = match platform.os {
        "windows" => ("windows", "windows", "windows", "zip"),
        "osx" => ("mac", "macos", "macos", "tar.gz"),
        _ => ("linux", "linux_glibc", "linux-glibc", "tar.gz"),
    };
    let arch_short = match platform.arch {
        "arm64" | "aarch64" => "aarch64",
        _ => "x64",
    };

    match distribution {
        "graalvm" => {
            if !matches!(version, 17 | 21 | 25) {
                bail!("GraalVM Community Edition supports Java 17, 21 and 25 only.");
            }
            let os_graal = match platform.os {
                "windows" => "windows",
                "osx" => "macos",
                _ => "linux",
            };
            let api = "https://api.github.com/repos/graalvm/graalvm-ce-builds/releases?per_page=20";
            let releases: serde_json::Value = client
                .get(api)
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .send()
                .await
                .context("failed to query GraalVM GitHub releases")?
                .error_for_status()
                .context("GraalVM GitHub API returned an error")?
                .json()
                .await
                .context("invalid GraalVM GitHub API response")?;
            let prefix = format!("jdk-{version}.");
            let needle_prefix = format!("graalvm-community-jdk-{version}");
            let needle_suffix = format!("_{os_graal}-{arch_short}_bin.{ext}");
            let mut found_url = None;
            if let Some(arr) = releases.as_array() {
                for rel in arr {
                    if rel.get("draft").and_then(|v| v.as_bool()).unwrap_or(false)
                        || rel
                            .get("prerelease")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false)
                    {
                        continue;
                    }
                    let tag = rel.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
                    if !tag.starts_with(&prefix) {
                        continue;
                    }
                    if let Some(assets) = rel.get("assets").and_then(|v| v.as_array()) {
                        for asset in assets {
                            let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
                            if name.starts_with(&needle_prefix) && name.ends_with(&needle_suffix) {
                                if let Some(u) =
                                    asset.get("browser_download_url").and_then(|v| v.as_str())
                                {
                                    found_url = Some(u.to_owned());
                                    break;
                                }
                            }
                        }
                    }
                    if found_url.is_some() {
                        break;
                    }
                }
            }
            let url = found_url.ok_or_else(|| {
                anyhow::anyhow!(
                    "No GraalVM CE Java {version} build found for {os_graal}-{arch_short}"
                )
            })?;
            Ok((url, ext))
        }
        "zulu" => {
            let api = format!(
                "https://api.azul.com/metadata/v1/zulu/packages/?java_version={version}&os={os_azul}&arch={arch_short}&archive_type={ext}&java_package_type=jre&latest=true&release_status=ga"
            );
            let list: serde_json::Value = client
                .get(&api)
                .send()
                .await
                .context("failed to query Azul Zulu API")?
                .error_for_status()
                .context("Azul Zulu API returned an error")?
                .json()
                .await
                .context("invalid Azul Zulu API response")?;
            let url = list
                .as_array()
                .and_then(|arr| {
                    arr.iter().find_map(|item| {
                        let u = item.get("download_url").and_then(|v| v.as_str())?;
                        let lower = u.to_ascii_lowercase();
                        if platform.os == "linux"
                            && (lower.contains("musl") || lower.contains("alpine"))
                        {
                            return None;
                        }
                        Some(u.to_owned())
                    })
                })
                .ok_or_else(|| {
                    anyhow::anyhow!("No Azul Zulu Java {version} JRE found for this platform")
                })?;
            Ok((url, ext))
        }
        "liberica" => {
            let arch_bell = if arch_short == "aarch64" {
                "arm"
            } else {
                "x86"
            };
            let api = format!(
                "https://api.bell-sw.com/v1/liberica/releases?version-feature={version}&os={os_bell}&arch={arch_bell}&bitness=64&package-type={ext}&bundle-type=jre&release-type=ga"
            );
            let list: serde_json::Value = client
                .get(&api)
                .send()
                .await
                .context("failed to query BellSoft Liberica API")?
                .error_for_status()
                .context("BellSoft Liberica API returned an error")?
                .json()
                .await
                .context("invalid BellSoft Liberica API response")?;
            let url = list
                .as_array()
                .and_then(|arr| {
                    arr.iter().find_map(|item| {
                        let u = item.get("downloadUrl").and_then(|v| v.as_str())?;
                        let lower = u.to_ascii_lowercase();
                        if platform.os == "linux"
                            && (lower.contains("musl") || lower.contains("alpine"))
                        {
                            return None;
                        }
                        Some(u.to_owned())
                    })
                })
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "No BellSoft Liberica Java {version} JRE found for this platform"
                    )
                })?;
            Ok((url, ext))
        }
        _ => {
            // Adoptium Temurin (also used for OpenJ9 or fallback).
            let vm_slug = if vm == "openj9" { "openj9" } else { "hotspot" };
            let url = format!(
                "https://api.adoptium.net/v3/binary/latest/{version}/ga/{os_adoptium}/{arch_short}/jre/{vm_slug}/normal/eclipse"
            );
            Ok((url, ext))
        }
    }
}

pub(super) fn install_custom_java(
    shared: Arc<Shared>,
    distribution: String,
    version: u8,
    vm: String,
) {
    let dist = distribution.to_ascii_lowercase();
    let vm_clean = if dist == "graalvm" {
        "graalvm".to_owned()
    } else if dist == "temurin" && vm.eq_ignore_ascii_case("openj9") {
        "openj9".to_owned()
    } else {
        "hotspot".to_owned()
    };
    let label = format!("Java {version} ({dist} · {vm_clean})");
    let progress = Arc::new(Progress::default());
    let task_id = shared.begin_download_task(format!("Installing {label}"), progress.clone());

    tokio::spawn(async move {
        let result: Result<PathBuf> = async {
            let java_dir = shared.layout.java();
            let mojang_component = if dist == "mojang" {
                match version {
                    8 => Some("jre-legacy"),
                    17 => Some("java-runtime-gamma"),
                    21 => Some("java-runtime-delta"),
                    _ => None,
                }
            } else {
                None
            };

            if let Some(component) = mojang_component {
                let runtime = stl_java::runtime_files(
                    &shared.planner.cache,
                    &shared.planner.endpoints,
                    shared.planner.platform,
                    component,
                    &java_dir,
                    false,
                )
                .await
                .with_context(|| format!("Failed to fetch Mojang Java {version} metadata"))?;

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
                return Ok(stl_java::java_executable(
                    &java_dir,
                    component,
                    shared.planner.platform,
                ));
            }

            let effective_dist = if dist == "mojang" { "temurin" } else { &dist };
            let (url, ext) = resolve_custom_java_url(
                shared.client.inner(),
                effective_dist,
                version,
                &vm_clean,
                shared.planner.platform,
            )
            .await?;

            let folder_name = format!("{effective_dist}-{version}-{vm_clean}");
            let install_dir = java_dir.join(&folder_name);
            let archive_path = java_dir.join(format!(".{folder_name}.{ext}"));
            std::fs::create_dir_all(&java_dir)?;

            // Stream download
            let response = shared
                .client
                .inner()
                .get(&url)
                .send()
                .await
                .with_context(|| format!("Failed to download {label}"))?
                .error_for_status()
                .with_context(|| format!("Server returned an error downloading {label}"))?;

            let total = response.content_length().unwrap_or(0);
            progress.files_total.store(1, Ordering::Relaxed);
            progress.files_done.store(0, Ordering::Relaxed);
            progress.bytes_total.store(total, Ordering::Relaxed);
            progress.bytes_done.store(0, Ordering::Relaxed);

            let mut file = tokio::fs::File::create(&archive_path).await?;
            let mut stream = response.bytes_stream();
            let mut downloaded: u64 = 0;
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.context("Java download interrupted")?;
                downloaded = downloaded.saturating_add(chunk.len() as u64);
                tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await?;
                progress.bytes_done.store(downloaded, Ordering::Relaxed);
                if total == 0 {
                    progress.bytes_total.store(downloaded, Ordering::Relaxed);
                }
            }
            tokio::io::AsyncWriteExt::flush(&mut file).await?;
            drop(file);
            progress.files_done.store(1, Ordering::Relaxed);

            let archive_clone = archive_path.clone();
            let install_clone = install_dir.clone();
            let ext_owned = ext.to_owned();
            let platform = shared.planner.platform;
            let exe = tokio::task::spawn_blocking(move || -> Result<PathBuf> {
                let _ = std::fs::remove_dir_all(&install_clone);
                std::fs::create_dir_all(&install_clone)?;

                if ext_owned == "zip" {
                    const MAX_JAVA_EXTRACTED_BYTES: u64 = 2 * 1024 * 1024 * 1024;
                    let f = std::fs::File::open(&archive_clone)?;
                    let mut zip = zip::ZipArchive::new(f)?;
                    let mut total_bytes = 0u64;
                    let mut buf = [0_u8; 64 * 1024];
                    for i in 0..zip.len() {
                        let mut entry = zip.by_index(i)?;
                        if entry
                            .unix_mode()
                            .is_some_and(|mode| mode & 0o170000 == 0o120000)
                        {
                            bail!("Symbolic links are not allowed in Java archives.");
                        }
                        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
                            continue;
                        };
                        let out = install_clone.join(rel);
                        if entry.is_dir() {
                            std::fs::create_dir_all(&out)?;
                        } else {
                            if let Some(parent) = out.parent() {
                                std::fs::create_dir_all(parent)?;
                            }
                            let mut out_f = std::fs::File::create(&out)?;
                            loop {
                                let n = entry.read(&mut buf)?;
                                if n == 0 {
                                    break;
                                }
                                total_bytes = total_bytes.saturating_add(n as u64);
                                if total_bytes > MAX_JAVA_EXTRACTED_BYTES {
                                    drop(out_f);
                                    let _ = std::fs::remove_dir_all(&install_clone);
                                    bail!("Java archive exceeds the 2 GiB safety limit.");
                                }
                                out_f.write_all(&buf[..n])?;
                            }
                            out_f.flush()?;
                        }
                    }
                } else {
                    let status = std::process::Command::new("tar")
                        .arg("-xzf")
                        .arg(&archive_clone)
                        .arg("-C")
                        .arg(&install_clone)
                        .status()
                        .context("Failed to run tar to extract Java archive")?;
                    if !status.success() {
                        bail!("tar failed while extracting Java archive");
                    }
                }
                let _ = std::fs::remove_file(&archive_clone);

                // If archive extracted into a single wrapper directory, lift its contents up.
                let top: Vec<_> = std::fs::read_dir(&install_clone)?.flatten().collect();
                if top.len() == 1 && top[0].path().is_dir() {
                    let inner = top[0].path();
                    for item in std::fs::read_dir(&inner)?.flatten() {
                        let dest = install_clone.join(item.file_name());
                        let _ = std::fs::rename(item.path(), dest);
                    }
                    let _ = std::fs::remove_dir_all(&inner);
                }

                let exe = find_extracted_java_exe(&install_clone, platform).ok_or_else(|| {
                    anyhow::anyhow!("Extracted Java archive does not contain a java executable")
                })?;
                if let Err(err) = probe_java_executable(&exe) {
                    let _ = std::fs::remove_dir_all(&install_clone);
                    return Err(err);
                }
                Ok(exe)
            })
            .await??;

            Ok(exe)
        }
        .await;

        shared.finish_download_task(task_id);
        match result {
            Ok(exe) => {
                let exe_str = exe.display().to_string();
                let saved = {
                    let mut settings = shared.settings.lock().unwrap();
                    settings.default_java_path = exe_str.clone();
                    settings.clone()
                };
                let _ = stl_fetch::write_json(&shared.layout.settings(), &saved);
                shared.emit(Event::Settings(saved));
                shared.emit(Event::Warning(format!(
                    "{label} installed & selected: {exe_str}"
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
        format!(
            "{} · {}",
            if kind == JobKind::Repair {
                "Repairing Minecraft"
            } else {
                "Preparing Minecraft"
            },
            id
        ),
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
            let offline_nick = shared.settings.lock().unwrap().offline_username.clone();
            if !offline_nick.trim().is_empty() {
                Some(Player::offline(&offline_nick)?)
            } else {
                let session = shared.auth.lock().await.session().await?;
                if let Some(session) = session {
                    Some(Player::owner(&session))
                } else {
                    bail!(
                        "Sign in (Microsoft or offline nickname) in Settings → General before launching."
                    );
                }
            }
        }
        #[cfg(feature = "test-launch")]
        JobKind::PlayDemo => Some(Player::demo(nickname.as_deref().unwrap_or_default())?),
    };
    #[cfg(not(feature = "test-launch"))]
    let _ = nickname;

    shared.emit(Event::JobStage("Reading metadata"));
    let repair = kind == JobKind::Repair;
    let default_wrapper = shared
        .settings
        .lock()
        .unwrap()
        .default_wrapper_command
        .clone();

    if instance.loader == Loader::Horizon {
        return run_horizon(
            shared,
            id,
            &instance,
            player,
            repair,
            &default_wrapper,
            started,
            cancel,
        )
        .await;
    }

    let (default_java, default_gc, default_vm) = {
        let s = shared.settings.lock().unwrap();
        let trimmed = s.default_java_path.trim();
        let java = (!trimmed.is_empty()).then(|| PathBuf::from(trimmed));
        (java, s.default_gc.clone(), s.java_vm.clone())
    };
    let plan = tokio::select! {
        _ = cancel.cancelled() => bail!("cancelled"),
        plan = shared.planner.plan(&instance, default_java.as_deref(), &default_gc, &default_vm, repair) => plan?,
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
    let mut spec = crate::engine::launch_spec(
        &plan,
        &shared.layout,
        &instance,
        &player,
        platform,
        &default_wrapper,
    )?;
    let probe_path = spec.java.clone();
    let probe = tokio::task::spawn_blocking(move || probe_java_executable(&probe_path))
        .await
        .context("Java probe task failed")??;
    let required_java = plan.java_major.min(u8::MAX as u32) as u8;
    if probe.major < required_java {
        bail!(
            "Minecraft {} requires Java {}+, but selected Java at {} is Java {} ({}). Switch Java to Automatic or install Java {}+ in Settings → Launcher.",
            instance.version,
            required_java,
            spec.java.display(),
            probe.major,
            probe.vm,
            required_java
        );
    }
    sanitize_gc_args(&mut spec.args, probe.major, &probe.vm);
    shared.logger.log(&format!(
        "launching {id}: Java {} ({}) at {}, prepared in {} ms, {count} files downloaded",
        probe.major,
        probe.vm,
        spec.java.display(),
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

fn horizon_scan_skips_dir(name: &str) -> bool {
    matches!(name, "mc" | "builds" | ".local") || name.starts_with(".extract-")
}

fn find_horizon_executable(dir: &Path, platform: stl_meta::Platform) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut fallback: Option<PathBuf> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name.contains("prepare") || name.contains("server") {
            continue;
        }
        if path.is_file() {
            if platform.os == "windows" {
                if name.ends_with(".exe") {
                    if name.contains("horizon") {
                        return Some(path);
                    }
                    fallback = Some(path);
                }
            } else if name.ends_with(".appimage") || name == "horizon" || name == "horizon-client" {
                return Some(path);
            }
        } else if path.is_dir() && fallback.is_none() && !horizon_scan_skips_dir(&name) {
            if let Some(inner) = find_horizon_executable(&path, platform) {
                fallback = Some(inner);
            }
        }
    }
    fallback
}

fn find_horizon_prepare_executable(dir: &Path, platform: stl_meta::Platform) -> Option<PathBuf> {
    let target = if platform.os == "windows" {
        "horizon-prepare.exe"
    } else {
        "horizon-prepare"
    };
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if path.is_file() && name == target {
            return Some(path);
        }
        if path.is_dir()
            && !horizon_scan_skips_dir(&name)
            && let Some(inner) = find_horizon_prepare_executable(&path, platform)
        {
            return Some(inner);
        }
    }
    None
}

fn parse_horizon_pinned_manifest_hint(output: &str) -> Option<(String, PathBuf)> {
    let idx = output.find("save https://piston-meta.mojang.com/")?;
    let after = &output[idx + "save ".len()..];
    let (url, rest) = after.split_once(" as ")?;
    let url = url.trim();
    if !url.starts_with("https://piston-meta.mojang.com/") {
        return None;
    }
    let dest = rest
        .split(" and prepare again")
        .next()?
        .lines()
        .next()?
        .trim()
        .trim_end_matches('.');
    if dest.is_empty() {
        return None;
    }
    Some((url.to_owned(), PathBuf::from(dest)))
}

fn parse_missing_horizon_version(output: &str) -> Option<String> {
    let idx = output.find("Missing ")?;
    let after = &output[idx + "Missing ".len()..];
    let path_tok = after.split_whitespace().next()?;
    let norm = path_tok.replace('\\', "/");
    let after_versions = norm.split("/versions/").nth(1)?;
    let ver = after_versions.split('/').next()?;
    if stl_fetch::is_plain_name(ver) {
        Some(ver.to_owned())
    } else {
        None
    }
}

async fn stage_vanilla_for_horizon(
    shared: &Arc<Shared>,
    mc_version: &str,
    mc_dir: &Path,
    cancel: CancellationToken,
) -> Result<()> {
    if !stl_fetch::is_plain_name(mc_version) {
        bail!("invalid Minecraft version for Horizon staging: {mc_version:?}");
    }
    shared.emit(Event::JobStage("Downloading Minecraft files for Horizon"));
    shared.emit(Event::JobLog(format!(
        "Staging vanilla Minecraft {mc_version} for Horizon into {}",
        mc_dir.display()
    )));

    let mut vanilla = Instance::default();
    vanilla.id = format!(".horizon-stage-{mc_version}");
    vanilla.name = format!("Horizon Stage {mc_version}");
    vanilla.version = mc_version.to_owned();
    vanilla.loader = Loader::Vanilla;

    let plan = tokio::select! {
        _ = cancel.cancelled() => bail!("cancelled"),
        plan = shared.planner.plan(&vanilla, None, "auto", "hotspot", false) => plan?,
    };
    let downloader = Downloader {
        client: shared.client.clone(),
        concurrency: shared.settings.lock().unwrap().concurrency,
    };
    let progress = shared.progress.lock().unwrap().clone();
    crate::engine::install(
        &plan,
        &downloader,
        shared.index.clone(),
        false,
        progress,
        cancel.clone(),
    )
    .await?;

    let ver_dir = mc_dir.join("versions").join(mc_version);
    std::fs::create_dir_all(&ver_dir)?;

    let meta_json = shared
        .layout
        .meta()
        .join("versions")
        .join(format!("{mc_version}.json"));
    let target_json = ver_dir.join(format!("{mc_version}.json"));
    std::fs::copy(&meta_json, &target_json).with_context(|| {
        format!(
            "cannot copy version metadata {} to {}",
            meta_json.display(),
            target_json.display()
        )
    })?;

    let client_jar = plan
        .classpath
        .last()
        .ok_or_else(|| anyhow::anyhow!("vanilla plan for {mc_version} has no client JAR"))?;
    let target_jar = ver_dir.join(format!("{mc_version}.jar"));
    if target_jar.exists() {
        let _ = std::fs::remove_file(&target_jar);
    }
    if std::fs::hard_link(client_jar, &target_jar).is_err() {
        std::fs::copy(client_jar, &target_jar).with_context(|| {
            format!(
                "cannot copy client JAR {} to {}",
                client_jar.display(),
                target_jar.display()
            )
        })?;
    }

    let assets_src = shared.layout.assets();
    let assets_dst = mc_dir.join("assets");
    if !assets_dst.exists() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(&assets_src, &assets_dst).with_context(|| {
            format!(
                "cannot symlink assets {} -> {}",
                assets_dst.display(),
                assets_src.display()
            )
        })?;
        #[cfg(windows)]
        {
            if std::os::windows::fs::symlink_dir(&assets_src, &assets_dst).is_err() {
                // Fallback: copy assets directory if symlink privilege is unavailable.
                fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
                    std::fs::create_dir_all(dst)?;
                    for entry in std::fs::read_dir(src)? {
                        let entry = entry?;
                        let ty = entry.file_type()?;
                        if ty.is_dir() {
                            copy_dir_all(&entry.path(), &dst.join(entry.file_name()))?;
                        } else {
                            std::fs::copy(entry.path(), dst.join(entry.file_name()))?;
                        }
                    }
                    Ok(())
                }
                copy_dir_all(&assets_src, &assets_dst)?;
            }
        }
    }

    stage_libraries_from_version_json(shared, &target_json, mc_dir, cancel).await?;

    // Remove staging plan cache file so it doesn't clutter plans.
    let _ = std::fs::remove_file(shared.layout.plan(&vanilla.id));
    Ok(())
}

fn is_foreign_os_native(path: &str, platform: stl_meta::Platform) -> bool {
    let lower = path.to_ascii_lowercase();
    let Some(idx) = lower.rfind("-natives-") else {
        return false;
    };
    let rest = &lower[idx + "-natives-".len()..];
    let classifier = rest
        .split('/')
        .next()
        .unwrap_or(rest)
        .strip_suffix(".jar")
        .unwrap_or(rest);

    if classifier.starts_with("windows") && platform.os != "windows" {
        return true;
    }
    if classifier.starts_with("linux") && platform.os != "linux" {
        return true;
    }
    if (classifier.starts_with("macos") || classifier.starts_with("osx")) && platform.os != "osx" {
        return true;
    }
    if classifier.starts_with("freebsd")
        || classifier.starts_with("openbsd")
        || classifier.starts_with("solaris")
    {
        return true;
    }

    if (classifier.ends_with("-arm64") || classifier.ends_with("-aarch64"))
        && platform.arch != "aarch64"
    {
        return true;
    }
    if (classifier.ends_with("-x86_64") || classifier.ends_with("-amd64"))
        && platform.arch != "x86_64"
    {
        return true;
    }
    if classifier.ends_with("-x86")
        || classifier.ends_with("-x86_32")
        || classifier.ends_with("-arm32")
        || classifier.ends_with("-arm")
        || classifier.ends_with("-riscv64")
        || classifier.ends_with("-ppc64le")
        || classifier.ends_with("-s390x")
    {
        return true;
    }
    false
}

fn parse_missing_horizon_library(output: &str) -> Option<String> {
    let mut rest = output;
    while let Some(idx) = rest.find("Missing ") {
        let after = &rest[idx + "Missing ".len()..];
        let path_tok = after.split_whitespace().next().unwrap_or("");
        let norm = path_tok.replace('\\', "/");
        if let Some(after_libs) = norm.split("/libraries/").nth(1) {
            let rel =
                after_libs.trim_end_matches(|c: char| matches!(c, '.' | ',' | ':' | ';' | ')'));
            if !rel.is_empty() && !rel.contains("..") && !rel.starts_with('/') {
                return Some(rel.to_owned());
            }
        }
        rest = after;
    }
    None
}

fn link_or_copy_file(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::hard_link(src, dst).is_err() {
        std::fs::copy(src, dst).with_context(|| {
            format!(
                "cannot stage library {} to {}",
                src.display(),
                dst.display()
            )
        })?;
    }
    Ok(())
}

/// Ensures every non-foreign Mojang library referenced by `version_json` exists in
/// `<mc_dir>/libraries/<maven-path>` (hardlinking from Blaze's `store/` when available
/// and downloading any missing JARs) so `horizon-prepare` sees a complete `.minecraft` layout.
async fn stage_libraries_from_version_json(
    shared: &Arc<Shared>,
    version_json: &Path,
    mc_dir: &Path,
    cancel: CancellationToken,
) -> Result<()> {
    let bytes = tokio::fs::read(version_json)
        .await
        .with_context(|| format!("cannot read {}", version_json.display()))?;
    let parsed: serde_json::Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid JSON in {}", version_json.display()))?;
    let Some(libraries) = parsed.get("libraries").and_then(|v| v.as_array()) else {
        return Ok(());
    };
    let libs_root = mc_dir.join("libraries");
    let maven_root = shared.layout.store().join("maven");
    let platform = shared.planner.platform;
    tokio::fs::create_dir_all(&libs_root).await?;

    let mut missing_downloads: Vec<Item> = Vec::with_capacity(libraries.len());
    let mut link_after: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(libraries.len());
    let mut seen_dst = std::collections::HashSet::with_capacity(libraries.len());

    let mut queue_entry = |entry: &serde_json::Value| -> Result<()> {
        let Some(rel_path) = entry.get("path").and_then(|v| v.as_str()) else {
            return Ok(());
        };
        if is_foreign_os_native(rel_path, platform) {
            return Ok(());
        }
        let dst = stl_fetch::safe_join(&libs_root, rel_path)?;
        if dst.is_file() || !seen_dst.insert(dst.clone()) {
            return Ok(());
        }
        let sha1 = entry
            .get("sha1")
            .and_then(|v| v.as_str())
            .filter(|s| is_sha1(s))
            .map(str::to_ascii_lowercase);
        let src = sha1
            .as_deref()
            .map(|sha| shared.layout.object(sha, "jar"))
            .filter(|p| p.is_file())
            .or_else(|| {
                stl_fetch::safe_join(&maven_root, rel_path)
                    .ok()
                    .filter(|p| p.is_file())
            });
        if let Some(src) = src {
            link_or_copy_file(&src, &dst)?;
            return Ok(());
        }
        let Some(url) = entry
            .get("url")
            .and_then(|v| v.as_str())
            .filter(|u| !u.trim().is_empty())
        else {
            return Ok(());
        };
        let size = entry.get("size").and_then(|v| v.as_u64());
        let dest = match sha1.as_deref() {
            Some(sha) => shared.layout.object(sha, "jar"),
            None => dst.clone(),
        };
        if dest != dst {
            link_after.push((dest.clone(), dst));
        }
        missing_downloads.push(Item::new(url.to_owned(), dest, sha1, size, false));
        Ok(())
    };

    for lib in libraries {
        let Some(downloads) = lib.get("downloads") else {
            continue;
        };
        if let Some(artifact) = downloads.get("artifact") {
            queue_entry(artifact)?;
        }
        if let Some(classifiers) = downloads.get("classifiers").and_then(|v| v.as_object()) {
            for classifier in classifiers.values() {
                queue_entry(classifier)?;
            }
        }
    }

    if !missing_downloads.is_empty() {
        shared.emit(Event::JobStage(
            "Downloading Minecraft libraries for Horizon",
        ));
        shared.emit(Event::JobLog(format!(
            "Downloading {} missing Minecraft library file(s) for Horizon…",
            missing_downloads.len()
        )));
        let downloader = Downloader {
            client: shared.client.clone(),
            concurrency: shared.settings.lock().unwrap().concurrency,
        };
        let progress = shared.progress.lock().unwrap().clone();
        downloader
            .ensure(
                missing_downloads,
                shared.index.clone(),
                false,
                progress,
                cancel,
            )
            .await?;
        if let Err(err) = shared.index.save() {
            shared
                .logger
                .log(&format!("warning: could not save file index: {err:#}"));
        }
        for (src, dst) in link_after {
            if src.is_file() && !dst.is_file() {
                link_or_copy_file(&src, &dst)?;
            }
        }
    }
    Ok(())
}

async fn download_single_horizon_library(
    shared: &Arc<Shared>,
    mc_dir: &Path,
    preferred_ver: &str,
    rel_path: &str,
    cancel: CancellationToken,
) -> Result<bool> {
    let libs_root = mc_dir.join("libraries");
    let maven_root = shared.layout.store().join("maven");
    let dst = stl_fetch::safe_join(&libs_root, rel_path)?;
    if dst.is_file() {
        return Ok(true);
    }
    if let Ok(maven_src) = stl_fetch::safe_join(&maven_root, rel_path)
        && maven_src.is_file()
    {
        link_or_copy_file(&maven_src, &dst)?;
        return Ok(true);
    }

    let mut candidate_jsons: Vec<PathBuf> = Vec::new();
    if !preferred_ver.is_empty() {
        let p = mc_dir
            .join("versions")
            .join(preferred_ver)
            .join(format!("{preferred_ver}.json"));
        if p.is_file() {
            candidate_jsons.push(p);
        }
    }
    if let Ok(mut entries) = tokio::fs::read_dir(mc_dir.join("versions")).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let ver = entry.file_name().to_string_lossy().into_owned();
            let p = entry.path().join(format!("{ver}.json"));
            if p.is_file() && !candidate_jsons.contains(&p) {
                candidate_jsons.push(p);
            }
        }
    }

    let norm_target = rel_path.replace('\\', "/");
    let mut found: Option<(String, Option<String>, Option<u64>)> = None;
    'search: for json_path in candidate_jsons {
        let Ok(bytes) = tokio::fs::read(&json_path).await else {
            continue;
        };
        let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let Some(libraries) = parsed.get("libraries").and_then(|v| v.as_array()) else {
            continue;
        };
        for lib in libraries {
            let Some(downloads) = lib.get("downloads") else {
                continue;
            };
            let classifiers = downloads.get("classifiers").and_then(|v| v.as_object());
            for entry in downloads
                .get("artifact")
                .into_iter()
                .chain(classifiers.into_iter().flat_map(|map| map.values()))
            {
                let Some(path) = entry.get("path").and_then(|v| v.as_str()) else {
                    continue;
                };
                // Avoid allocating a normalized copy unless the entry uses Windows separators.
                let normalized_matches = path == norm_target
                    || (path.contains('\\') && path.replace('\\', "/") == norm_target);
                if normalized_matches {
                    let Some(url) = entry
                        .get("url")
                        .and_then(|v| v.as_str())
                        .filter(|u| !u.trim().is_empty())
                    else {
                        continue;
                    };
                    let sha1 = entry
                        .get("sha1")
                        .and_then(|v| v.as_str())
                        .filter(|s| is_sha1(s))
                        .map(str::to_ascii_lowercase);
                    let size = entry.get("size").and_then(|v| v.as_u64());
                    found = Some((url.to_owned(), sha1, size));
                    break 'search;
                }
            }
        }
    }

    let Some((url, sha1, size)) = found else {
        return Ok(false);
    };

    if let Some(sha) = sha1.as_deref() {
        let store_path = shared.layout.object(sha, "jar");
        if store_path.is_file() {
            link_or_copy_file(&store_path, &dst)?;
            return Ok(true);
        }
    }

    shared.emit(Event::JobStage("Downloading missing library for Horizon"));
    shared.emit(Event::JobLog(format!(
        "Downloading missing Horizon library {norm_target} from {url}"
    )));
    let downloader = Downloader {
        client: shared.client.clone(),
        concurrency: 1,
    };
    let progress = shared.progress.lock().unwrap().clone();
    let dest = match sha1.as_deref() {
        Some(sha) => shared.layout.object(sha, "jar"),
        None => dst.clone(),
    };
    downloader
        .ensure(
            vec![Item::new(url, dest.clone(), sha1, size, false)],
            shared.index.clone(),
            false,
            progress,
            cancel,
        )
        .await?;
    if let Err(err) = shared.index.save() {
        shared
            .logger
            .log(&format!("warning: could not save file index: {err:#}"));
    }
    if dest != dst && dest.is_file() && !dst.is_file() {
        link_or_copy_file(&dest, &dst)?;
    }
    Ok(dst.is_file())
}

fn parse_imported_horizon_client_version(output: &str) -> Option<String> {
    let idx = output.find("Imported client ")?;
    let after = &output[idx + "Imported client ".len()..];
    let ver = after.split(" from ").next()?.trim();
    if !ver.is_empty() && stl_fetch::is_plain_name(ver) {
        Some(ver.to_owned())
    } else {
        None
    }
}

fn parse_expected_server_jar_sha1(output: &str) -> Option<String> {
    let idx = output.find("server.jar is not the pinned file: expected sha1 ")?;
    let after = &output[idx + "server.jar is not the pinned file: expected sha1 ".len()..];
    let sha = after
        .split(|c: char| !c.is_ascii_hexdigit())
        .next()?
        .to_ascii_lowercase();
    is_sha1(&sha).then_some(sha)
}

fn find_local_horizon_mc_version(prepare_exe: &Path) -> Option<String> {
    let dir = prepare_exe.parent()?.join(".local/minecraft");
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<String> = None;
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if stl_fetch::is_plain_name(&name) {
            best = Some(name);
        }
    }
    best
}

async fn download_pinned_server_jar(
    shared: &Arc<Shared>,
    mc_dir: &Path,
    expected_sha1: &str,
    cancel: CancellationToken,
) -> Result<PathBuf> {
    if !is_sha1(expected_sha1) {
        bail!("invalid pinned server.jar sha1: {expected_sha1:?}");
    }
    let dir = mc_dir
        .join("versions")
        .join(format!("pinned-{expected_sha1}"));
    let dest = dir.join("server.jar");
    if dest.is_file()
        && stl_fetch::sha1_file_async(&dest)
            .await
            .map(|a| a.eq_ignore_ascii_case(expected_sha1))
            .unwrap_or(false)
    {
        return Ok(dest);
    }

    std::fs::create_dir_all(&dir)?;
    let url = format!("https://piston-data.mojang.com/v1/objects/{expected_sha1}/server.jar");
    shared.emit(Event::JobStage("Downloading pinned server.jar for Horizon"));
    shared.emit(Event::JobLog(format!(
        "Downloading pinned server.jar ({expected_sha1}) from {url}"
    )));
    let resp = shared
        .client
        .inner()
        .get(&url)
        .send()
        .await
        .with_context(|| format!("failed to download pinned server.jar from {url}"))?
        .error_for_status()
        .with_context(|| format!("pinned server.jar download returned an error ({url})"))?;
    let total = resp.content_length().unwrap_or(0);
    let progress = shared.progress.lock().unwrap().clone();
    progress.files_total.store(1, Ordering::Relaxed);
    progress.files_done.store(0, Ordering::Relaxed);
    progress.bytes_total.store(total, Ordering::Relaxed);
    progress.bytes_done.store(0, Ordering::Relaxed);

    let tmp = dir.join("server.jar.tmp");
    let mut file = tokio::fs::File::create(&tmp).await?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    while let Some(chunk) = stream.next().await {
        if cancel.is_cancelled() {
            drop(file);
            let _ = tokio::fs::remove_file(&tmp).await;
            bail!("cancelled");
        }
        let chunk = chunk.context("pinned server.jar download interrupted")?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await?;
        progress.bytes_done.store(downloaded, Ordering::Relaxed);
        if total == 0 {
            progress.bytes_total.store(downloaded, Ordering::Relaxed);
        }
    }
    tokio::io::AsyncWriteExt::flush(&mut file).await?;
    drop(file);
    progress.files_done.store(1, Ordering::Relaxed);

    let actual = stl_fetch::sha1_file_async(&tmp).await?;
    if !actual.eq_ignore_ascii_case(expected_sha1) {
        let _ = tokio::fs::remove_file(&tmp).await;
        bail!("pinned server.jar SHA-1 mismatch (expected {expected_sha1}, got {actual})");
    }
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

fn parse_missing_horizon_server_version(output: &str) -> Option<String> {
    let idx = output.find("No ")?;
    let after = &output[idx + "No ".len()..];
    let (ver, rest) = after.split_once(" server jar")?;
    let _ = rest;
    let ver = ver.trim();
    if !ver.is_empty() && stl_fetch::is_plain_name(ver) {
        Some(ver.to_owned())
    } else {
        None
    }
}

fn find_horizon_server_jar(mc_dir: &Path, preferred_ver: &str) -> Option<PathBuf> {
    if !preferred_ver.is_empty() {
        let p = mc_dir
            .join("versions")
            .join(preferred_ver)
            .join("server.jar");
        if p.is_file() {
            return Some(p);
        }
    }
    let versions_dir = mc_dir.join("versions");
    let entries = std::fs::read_dir(versions_dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path().join("server.jar");
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

async fn ensure_horizon_server_jar(
    shared: &Arc<Shared>,
    mc_version: &str,
    mc_dir: &Path,
    cancel: CancellationToken,
) -> Result<Option<PathBuf>> {
    if !stl_fetch::is_plain_name(mc_version) {
        return Ok(None);
    }
    let ver_dir = mc_dir.join("versions").join(mc_version);
    let json_path = ver_dir.join(format!("{mc_version}.json"));
    if !json_path.is_file() {
        return Ok(None);
    }
    let json_bytes = tokio::fs::read(&json_path)
        .await
        .with_context(|| format!("cannot read {}", json_path.display()))?;
    let parsed: serde_json::Value = serde_json::from_slice(&json_bytes)
        .with_context(|| format!("invalid JSON in {}", json_path.display()))?;
    let Some(server_obj) = parsed.get("downloads").and_then(|d| d.get("server")) else {
        return Ok(None);
    };
    let Some(url) = server_obj.get("url").and_then(|v| v.as_str()) else {
        return Ok(None);
    };
    let expected_sha1 = server_obj.get("sha1").and_then(|v| v.as_str());
    let dest = ver_dir.join("server.jar");

    if dest.is_file() {
        let valid = match expected_sha1 {
            Some(sha) if is_sha1(sha) => stl_fetch::sha1_file_async(&dest)
                .await
                .map(|actual| actual.eq_ignore_ascii_case(sha))
                .unwrap_or(false),
            _ => true,
        };
        if valid {
            return Ok(Some(dest));
        }
    }

    shared.emit(Event::JobStage(
        "Downloading Minecraft server.jar for Horizon",
    ));
    shared.emit(Event::JobLog(format!(
        "Downloading Minecraft {mc_version} server.jar from {url}"
    )));
    let resp = shared
        .client
        .inner()
        .get(url)
        .send()
        .await
        .with_context(|| format!("failed to download Minecraft {mc_version} server.jar"))?
        .error_for_status()
        .with_context(|| format!("server.jar download returned an error for {mc_version}"))?;
    let total = resp.content_length().unwrap_or(0);
    let progress = shared.progress.lock().unwrap().clone();
    progress.files_total.store(1, Ordering::Relaxed);
    progress.files_done.store(0, Ordering::Relaxed);
    progress.bytes_total.store(total, Ordering::Relaxed);
    progress.bytes_done.store(0, Ordering::Relaxed);

    let tmp = ver_dir.join("server.jar.tmp");
    let mut file = tokio::fs::File::create(&tmp).await?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    while let Some(chunk) = stream.next().await {
        if cancel.is_cancelled() {
            drop(file);
            let _ = tokio::fs::remove_file(&tmp).await;
            bail!("cancelled");
        }
        let chunk = chunk.context("server.jar download interrupted")?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await?;
        progress.bytes_done.store(downloaded, Ordering::Relaxed);
        if total == 0 {
            progress.bytes_total.store(downloaded, Ordering::Relaxed);
        }
    }
    tokio::io::AsyncWriteExt::flush(&mut file).await?;
    drop(file);
    progress.files_done.store(1, Ordering::Relaxed);

    if let Some(sha) = expected_sha1
        && is_sha1(sha)
    {
        let actual = stl_fetch::sha1_file_async(&tmp).await?;
        if !actual.eq_ignore_ascii_case(sha) {
            let _ = tokio::fs::remove_file(&tmp).await;
            bail!("downloaded server.jar SHA-1 mismatch (expected {sha}, got {actual})");
        }
    }

    tokio::fs::rename(&tmp, &dest)
        .await
        .with_context(|| format!("cannot save server.jar to {}", dest.display()))?;
    Ok(Some(dest))
}

#[derive(Clone, Debug)]
struct HorizonLock {
    version: String,
    manifest_sha1: String,
    client_sha1: String,
    server_sha1: String,
    java_major: u8,
}

fn read_horizon_lock(horizon_root: &Path) -> Option<HorizonLock> {
    read_horizon_lock_file(&horizon_root.join("research-lock.json"))
}

fn read_horizon_lock_file(lock_path: &Path) -> Option<HorizonLock> {
    let bytes = std::fs::read(lock_path).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let mc = json.get("minecraft")?;
    let version = mc.get("version")?.as_str()?.trim().to_owned();
    let manifest_sha1 = mc
        .get("manifest_sha1")?
        .as_str()?
        .trim()
        .to_ascii_lowercase();
    let client_sha1 = mc.get("client_sha1")?.as_str()?.trim().to_ascii_lowercase();
    let server_sha1 = mc.get("server_sha1")?.as_str()?.trim().to_ascii_lowercase();
    let java_major = mc
        .get("java_major")
        .and_then(|v| v.as_u64())
        .map(|v| v as u8)
        .unwrap_or(25);
    if !stl_fetch::is_plain_name(&version)
        || !is_sha1(&manifest_sha1)
        || !is_sha1(&client_sha1)
        || !is_sha1(&server_sha1)
    {
        return None;
    }
    Some(HorizonLock {
        version,
        manifest_sha1,
        client_sha1,
        server_sha1,
        java_major,
    })
}

fn horizon_resources_dir(horizon_root: &Path, fallback_ver: &str) -> PathBuf {
    let ver = read_horizon_lock(horizon_root)
        .map(|l| l.version)
        .or_else(|| {
            let dir = horizon_root.join(".local/minecraft");
            let entries = std::fs::read_dir(dir).ok()?;
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if stl_fetch::is_plain_name(&name) {
                    return Some(name);
                }
            }
            None
        })
        .unwrap_or_else(|| fallback_ver.trim().to_owned());
    horizon_root.join(".local/horizon-client").join(ver)
}

async fn ensure_horizon_assets(
    shared: &Arc<Shared>,
    mc_dir: &Path,
    manifest: &serde_json::Value,
    cancel: CancellationToken,
) {
    let assets_src = shared.layout.assets();
    if let Err(err) = std::fs::create_dir_all(&assets_src) {
        shared
            .logger
            .log(&format!("horizon assets dir error: {err}"));
        return;
    }
    let assets_dst = mc_dir.join("assets");
    if !assets_dst.exists() {
        #[cfg(unix)]
        {
            if let Err(err) = std::os::unix::fs::symlink(&assets_src, &assets_dst) {
                shared.logger.log(&format!(
                    "cannot symlink horizon assets {} -> {}: {err}",
                    assets_dst.display(),
                    assets_src.display()
                ));
            }
        }
        #[cfg(windows)]
        {
            let _ = std::os::windows::fs::symlink_dir(&assets_src, &assets_dst);
        }
    }

    let Some(idx_obj) = manifest.get("assetIndex") else {
        return;
    };
    let (Some(id), Some(url), Some(sha1)) = (
        idx_obj.get("id").and_then(|v| v.as_str()),
        idx_obj.get("url").and_then(|v| v.as_str()),
        idx_obj.get("sha1").and_then(|v| v.as_str()),
    ) else {
        return;
    };
    if !stl_fetch::is_plain_name(id) || !is_sha1(sha1) {
        return;
    }
    let index_path = assets_src.join("indexes").join(format!("{id}.json"));
    let index_size = idx_obj.get("size").and_then(|v| v.as_u64());
    let downloader = Downloader {
        client: shared.client.clone(),
        concurrency: shared.settings.lock().unwrap().concurrency,
    };
    let progress = shared.progress.lock().unwrap().clone();
    if let Err(err) = downloader
        .ensure(
            vec![Item::new(
                url.to_owned(),
                index_path.clone(),
                Some(sha1.to_ascii_lowercase()),
                index_size,
                false,
            )],
            shared.index.clone(),
            false,
            progress.clone(),
            cancel.clone(),
        )
        .await
    {
        shared.logger.log(&format!(
            "warning: horizon asset index download failed: {err:#}"
        ));
        return;
    }
    let Ok(index_bytes) = std::fs::read(&index_path) else {
        return;
    };
    let Ok(index_json) = serde_json::from_slice::<serde_json::Value>(&index_bytes) else {
        return;
    };
    let Some(objects) = index_json.get("objects").and_then(|v| v.as_object()) else {
        return;
    };
    let objects_dir = assets_src.join("objects");
    let mut items = Vec::with_capacity(objects.len());
    let mut seen = std::collections::HashSet::with_capacity(objects.len());
    for obj in objects.values() {
        let Some(hash) = obj
            .get("hash")
            .and_then(|v| v.as_str())
            .map(str::to_ascii_lowercase)
            .filter(|h| is_sha1(h))
        else {
            continue;
        };
        if !seen.insert(hash.clone()) {
            continue;
        }
        let prefix = &hash[..2];
        let dest = objects_dir.join(prefix).join(&hash);
        if dest.is_file() {
            continue;
        }
        let size = obj.get("size").and_then(|v| v.as_u64());
        items.push(Item::new(
            format!("https://resources.download.minecraft.net/{prefix}/{hash}"),
            dest,
            Some(hash),
            size,
            false,
        ));
    }
    if !items.is_empty() {
        shared.emit(Event::JobStage("Downloading Minecraft assets for Horizon"));
        shared.emit(Event::JobLog(format!(
            "Downloading {} missing Minecraft asset file(s) for Horizon…",
            items.len()
        )));
        if let Err(err) = downloader
            .ensure(items, shared.index.clone(), false, progress, cancel)
            .await
        {
            shared.logger.log(&format!(
                "warning: some Horizon asset objects failed to download: {err:#}"
            ));
            shared.emit(Event::JobLog(format!(
                "Warning: some optional Horizon sound/asset files could not be downloaded: {err:#}"
            )));
        }
        let _ = shared.index.save();
    }
}

async fn ensure_horizon_pinned_minecraft(
    shared: &Arc<Shared>,
    lock: &HorizonLock,
    mc_dir: &Path,
    cancel: CancellationToken,
) -> Result<(serde_json::Value, PathBuf)> {
    let ver = &lock.version;
    let ver_dir = mc_dir.join("versions").join(ver);
    tokio::fs::create_dir_all(&ver_dir).await?;

    // 1. Exact pinned Mojang version JSON.
    let manifest_path = ver_dir.join(format!("{ver}.json"));
    let manifest_ok = manifest_path.is_file()
        && stl_fetch::sha1_file_async(&manifest_path)
            .await
            .map(|a| a.eq_ignore_ascii_case(&lock.manifest_sha1))
            .unwrap_or(false);
    if !manifest_ok {
        let url = format!(
            "https://piston-meta.mojang.com/v1/packages/{}/{ver}.json",
            lock.manifest_sha1
        );
        shared.emit(Event::JobStage(
            "Fetching pinned Minecraft manifest for Horizon",
        ));
        shared.emit(Event::JobLog(format!(
            "Downloading pinned Minecraft {ver} manifest from {url}"
        )));
        let raw = shared
            .client
            .get_bytes(&url)
            .await
            .with_context(|| format!("failed to download pinned manifest {url}"))?;
        let tmp = ver_dir.join(format!("{ver}.json.tmp"));
        tokio::fs::write(&tmp, &raw).await?;
        let actual = stl_fetch::sha1_file_async(&tmp).await?;
        if !actual.eq_ignore_ascii_case(&lock.manifest_sha1) {
            let _ = tokio::fs::remove_file(&tmp).await;
            bail!(
                "pinned manifest SHA-1 mismatch for {ver} (expected {}, got {actual})",
                lock.manifest_sha1
            );
        }
        tokio::fs::rename(&tmp, &manifest_path).await?;
    }

    let manifest_bytes = tokio::fs::read(&manifest_path)
        .await
        .with_context(|| format!("cannot read {}", manifest_path.display()))?;
    let manifest: serde_json::Value = serde_json::from_slice(&manifest_bytes)
        .with_context(|| format!("invalid JSON in {}", manifest_path.display()))?;

    let downloader = Downloader {
        client: shared.client.clone(),
        concurrency: shared.settings.lock().unwrap().concurrency,
    };
    let progress = shared.progress.lock().unwrap().clone();

    // 2. Pinned client JAR.
    let client_path = ver_dir.join(format!("{ver}.jar"));
    let client_ok = client_path.is_file()
        && stl_fetch::sha1_file_async(&client_path)
            .await
            .map(|a| a.eq_ignore_ascii_case(&lock.client_sha1))
            .unwrap_or(false);
    if !client_ok {
        let store_client = shared.layout.object(&lock.client_sha1, "jar");
        if !store_client.is_file() {
            let client_obj = manifest.get("downloads").and_then(|d| d.get("client"));
            let fallback_url = format!(
                "https://piston-data.mojang.com/v1/objects/{}/client.jar",
                lock.client_sha1
            );
            let url = client_obj
                .and_then(|c| c.get("url"))
                .and_then(|v| v.as_str())
                .filter(|u| !u.trim().is_empty())
                .unwrap_or(&fallback_url);
            let size = client_obj
                .and_then(|c| c.get("size"))
                .and_then(|v| v.as_u64());
            shared.emit(Event::JobStage(
                "Downloading Minecraft client.jar for Horizon",
            ));
            shared.emit(Event::JobLog(format!(
                "Downloading pinned Minecraft {ver} client.jar from {url}"
            )));
            downloader
                .ensure(
                    vec![Item::new(
                        url.to_owned(),
                        store_client.clone(),
                        Some(lock.client_sha1.clone()),
                        size,
                        false,
                    )],
                    shared.index.clone(),
                    false,
                    progress.clone(),
                    cancel.clone(),
                )
                .await?;
            let _ = shared.index.save();
        }
        if client_path.exists() {
            let _ = std::fs::remove_file(&client_path);
        }
        link_or_copy_file(&store_client, &client_path)?;
    }

    // 3. Pinned server JAR.
    let server_path = ver_dir.join("server.jar");
    let server_ok = server_path.is_file()
        && stl_fetch::sha1_file_async(&server_path)
            .await
            .map(|a| a.eq_ignore_ascii_case(&lock.server_sha1))
            .unwrap_or(false);
    if !server_ok {
        let server_obj = manifest.get("downloads").and_then(|d| d.get("server"));
        let fallback_url = format!(
            "https://piston-data.mojang.com/v1/objects/{}/server.jar",
            lock.server_sha1
        );
        let url = server_obj
            .and_then(|s| s.get("url"))
            .and_then(|v| v.as_str())
            .filter(|u| !u.trim().is_empty())
            .unwrap_or(&fallback_url);
        let size = server_obj
            .and_then(|s| s.get("size"))
            .and_then(|v| v.as_u64());
        shared.emit(Event::JobStage(
            "Downloading Minecraft server.jar for Horizon",
        ));
        shared.emit(Event::JobLog(format!(
            "Downloading pinned Minecraft {ver} server.jar from {url}"
        )));
        downloader
            .ensure(
                vec![Item::new(
                    url.to_owned(),
                    server_path.clone(),
                    Some(lock.server_sha1.clone()),
                    size,
                    false,
                )],
                shared.index.clone(),
                false,
                progress,
                cancel.clone(),
            )
            .await?;
        let _ = shared.index.save();
    }

    // 4. All required client libraries for this OS/arch from the exact pinned manifest.
    stage_libraries_from_version_json(shared, &manifest_path, mc_dir, cancel.clone()).await?;

    // 5. Assets (best-effort so optional sounds don't block launching).
    ensure_horizon_assets(shared, mc_dir, &manifest, cancel).await;

    Ok((manifest, server_path))
}

async fn ensure_horizon_java(
    shared: &Arc<Shared>,
    java_major: u8,
    manifest: Option<&serde_json::Value>,
    cancel: CancellationToken,
) -> Result<Option<PathBuf>> {
    let java_dir = shared.layout.java();
    let platform = shared.planner.platform;

    let preferred_names: &[&str] = match java_major {
        25 => &[
            "java-runtime-epsilon",
            "graalvm-25-graalvm",
            "temurin-25-hotspot",
            "zulu-25-hotspot",
            "liberica-25-hotspot",
        ],
        21 => &[
            "java-runtime-delta",
            "graalvm-21-graalvm",
            "temurin-21-hotspot",
            "zulu-21-hotspot",
            "liberica-21-hotspot",
        ],
        _ => &[],
    };

    let mut found_exe = preferred_names
        .iter()
        .map(|name| stl_java::java_executable(&java_dir, name, platform))
        .find(|p| p.is_file());

    if found_exe.is_none()
        && let Ok(entries) = std::fs::read_dir(&java_dir)
    {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let exe = stl_java::java_executable(&java_dir, &name, platform);
            if exe.is_file() && crate::gc::infer_java_major_from_path(&exe) == Some(java_major) {
                found_exe = Some(exe);
                break;
            }
        }
    }

    if found_exe.is_none() {
        let default_path = PathBuf::from(shared.settings.lock().unwrap().default_java_path.trim());
        if default_path.is_file()
            && crate::gc::infer_java_major_from_path(&default_path) == Some(java_major)
        {
            found_exe = Some(default_path);
        }
    }

    if found_exe.is_none() {
        let component = manifest
            .and_then(|m| m.get("javaVersion"))
            .and_then(|j| j.get("component"))
            .and_then(|v| v.as_str())
            .filter(|s| stl_fetch::is_plain_name(s))
            .map(str::to_owned)
            .or_else(|| match java_major {
                25 => Some("java-runtime-epsilon".to_owned()),
                21 => Some("java-runtime-delta".to_owned()),
                _ => None,
            });
        if let Some(component) = component {
            shared.emit(Event::JobStage("Downloading Java for Horizon"));
            shared.emit(Event::JobLog(format!(
                "Downloading Mojang Java {java_major} ({component}) for horizon-prepare…"
            )));
            match stl_java::runtime_files(
                &shared.planner.cache,
                &shared.planner.endpoints,
                platform,
                &component,
                &java_dir,
                false,
            )
            .await
            {
                Ok(runtime) => {
                    let downloader = Downloader {
                        client: shared.client.clone(),
                        concurrency: shared.settings.lock().unwrap().concurrency,
                    };
                    let progress = shared.progress.lock().unwrap().clone();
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
                    let exe = stl_java::java_executable(&java_dir, &component, platform);
                    if exe.is_file() {
                        found_exe = Some(exe);
                    }
                }
                Err(err) => {
                    shared.logger.log(&format!(
                        "warning: could not auto-download Java {java_major} ({component}): {err:#}"
                    ));
                }
            }
        }
    }

    Ok(found_exe
        .as_deref()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(Path::to_path_buf))
}

async fn run_horizon_prepare_cmd(
    shared: &Arc<Shared>,
    prepare_exe: &Path,
    horizon_root: &Path,
    mc_dir: &Path,
    server_jar: Option<&Path>,
    java_home: Option<&Path>,
    cancel: CancellationToken,
) -> Result<std::result::Result<(), String>> {
    shared.emit(Event::JobStage("Preparing Horizon resources"));
    let server_suffix = server_jar
        .map(|j| format!(" --server-jar {}", j.display()))
        .unwrap_or_default();
    shared.emit(Event::JobLog(format!(
        "Running {} --prepare --root {} --minecraft-dir {}{server_suffix}",
        prepare_exe.display(),
        horizon_root.display(),
        mc_dir.display()
    )));
    shared.logger.log(&format!(
        "running {} --prepare --root {} --minecraft-dir {}{server_suffix}",
        prepare_exe.display(),
        horizon_root.display(),
        mc_dir.display()
    ));

    let mut cmd = tokio::process::Command::new(prepare_exe);
    cmd.arg("--prepare")
        .arg("--root")
        .arg(horizon_root)
        .arg("--minecraft-dir")
        .arg(mc_dir)
        .env("HORIZON_MINECRAFT_DIR", mc_dir)
        .env_remove("JAVA_TOOL_OPTIONS")
        .env_remove("_JAVA_OPTIONS")
        .env_remove("JDK_JAVA_OPTIONS")
        .current_dir(horizon_root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(jar) = server_jar {
        cmd.arg("--server-jar").arg(jar);
        cmd.env("HORIZON_SERVER_JAR", jar);
    }
    if let Some(home) = java_home {
        cmd.env("JAVA_HOME", home);
        let bin_dir = home.join("bin");
        let sep = if cfg!(windows) { ";" } else { ":" };
        let existing = std::env::var_os("PATH").unwrap_or_default();
        cmd.env(
            "PATH",
            format!("{}{sep}{}", bin_dir.display(), existing.to_string_lossy()),
        );
        shared
            .logger
            .log(&format!("horizon-prepare JAVA_HOME={}", home.display()));
    }

    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW

    let child = cmd
        .spawn()
        .with_context(|| format!("cannot run horizon-prepare at {}", prepare_exe.display()))?;

    let output = tokio::select! {
        _ = cancel.cancelled() => bail!("cancelled"),
        res = child.wait_with_output() => res.context("horizon-prepare failed to execute")?,
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    for line in stdout.lines().chain(stderr.lines()) {
        if !line.trim().is_empty() {
            shared.emit(Event::JobLog(line.to_owned()));
        }
    }

    if output.status.success() {
        return Ok(Ok(()));
    }

    let mut detail = String::new();
    if !stderr.trim().is_empty() {
        detail.push_str(stderr.trim());
    }
    if !stdout.trim().is_empty() {
        if !detail.is_empty() {
            detail.push('\n');
        }
        detail.push_str(stdout.trim());
    }
    Ok(Err(format!(
        "horizon-prepare exited with {}:\n{detail}",
        output.status
    )))
}

async fn run_horizon_sounds_cmd(
    shared: &Arc<Shared>,
    prepare_exe: &Path,
    horizon_root: &Path,
    mc_dir: &Path,
    cancel: CancellationToken,
) {
    shared.emit(Event::JobStage("Copying Horizon sounds"));
    shared.emit(Event::JobLog(
        "Copying sounds into Horizon resources…".into(),
    ));
    let mut cmd = tokio::process::Command::new(prepare_exe);
    cmd.arg("sounds")
        .arg("--root")
        .arg(horizon_root)
        .arg("--minecraft-dir")
        .arg(mc_dir)
        .current_dir(horizon_root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);

    let Ok(child) = cmd.spawn() else {
        return;
    };
    let output = tokio::select! {
        _ = cancel.cancelled() => return,
        res = child.wait_with_output() => match res {
            Ok(out) => out,
            Err(_) => return,
        },
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    for line in stdout.lines().chain(stderr.lines()) {
        if !line.trim().is_empty() {
            shared.emit(Event::JobLog(line.to_owned()));
        }
    }
}

async fn ensure_horizon_resources_prepared(
    shared: &Arc<Shared>,
    instance: &Instance,
    horizon_exe: &Path,
    repair: bool,
    cancel: CancellationToken,
) -> Result<()> {
    let horizon_dir = shared.layout.root.join("horizon");
    let horizon_root = horizon_exe.parent().unwrap_or(&horizon_dir);
    let resources_dir = horizon_resources_dir(horizon_root, &instance.version);
    let resources_manifest = resources_dir.join("horizon-resources.json");
    let marker = horizon_dir.join(".prepared");
    if !repair && resources_manifest.is_file() {
        return Ok(());
    }

    let platform = shared.planner.platform;
    let prepare_exe = find_horizon_prepare_executable(horizon_root, platform)
        .or_else(|| find_horizon_prepare_executable(&horizon_dir, platform));

    let Some(prepare_exe) = prepare_exe else {
        if horizon_exe.starts_with(&horizon_dir) {
            shared.logger.log(
                "horizon-prepare not found alongside Horizon binary; click Repair to re-download the full bundle",
            );
            shared.emit(Event::JobLog(
                "horizon-prepare not found — if launch fails, click Repair on this instance to fetch the full Horizon bundle.".into(),
            ));
        }
        return Ok(());
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&prepare_exe, std::fs::Permissions::from_mode(0o755));
    }

    let mc_dir = horizon_dir.join("mc");
    std::fs::create_dir_all(&mc_dir)?;

    let mut staged_versions = std::collections::HashSet::new();
    let mut server_jar: Option<PathBuf> = None;
    let preferred_ver: String;
    let java_home: Option<PathBuf>;

    if let Some(lock) = read_horizon_lock(horizon_root) {
        preferred_ver = lock.version.clone();
        let (manifest_json, pinned_server) =
            ensure_horizon_pinned_minecraft(shared, &lock, &mc_dir, cancel.clone()).await?;
        server_jar = Some(pinned_server);
        staged_versions.insert(preferred_ver.clone());
        java_home = ensure_horizon_java(
            shared,
            lock.java_major,
            Some(&manifest_json),
            cancel.clone(),
        )
        .await?;
    } else {
        preferred_ver = find_local_horizon_mc_version(&prepare_exe)
            .unwrap_or_else(|| instance.version.trim().to_owned());
        if !preferred_ver.is_empty() {
            let json_path = mc_dir
                .join("versions")
                .join(&preferred_ver)
                .join(format!("{preferred_ver}.json"));
            if repair || !json_path.is_file() {
                stage_vanilla_for_horizon(shared, &preferred_ver, &mc_dir, cancel.clone()).await?;
            } else {
                stage_libraries_from_version_json(shared, &json_path, &mc_dir, cancel.clone())
                    .await?;
            }
            server_jar =
                ensure_horizon_server_jar(shared, &preferred_ver, &mc_dir, cancel.clone()).await?;
            staged_versions.insert(preferred_ver.clone());
        }
        if server_jar.is_none() {
            server_jar = find_horizon_server_jar(&mc_dir, &preferred_ver);
        }
        java_home = ensure_horizon_java(shared, 25, None, cancel.clone()).await?;
    }

    let mut last_err = match run_horizon_prepare_cmd(
        shared,
        &prepare_exe,
        horizon_root,
        &mc_dir,
        server_jar.as_deref(),
        java_home.as_deref(),
        cancel.clone(),
    )
    .await?
    {
        Ok(()) => None,
        Err(err) => Some(err),
    };

    // Retry safety net for rare missing-version, pinned-manifest, missing-library,
    // or missing-server-jar hints.
    let mut fetched_manifests = std::collections::HashSet::new();
    let mut fetched_servers = std::collections::HashSet::new();
    let mut fetched_libs = std::collections::HashSet::new();
    for _ in 0..16 {
        let Some(err_text) = last_err.clone() else {
            break;
        };
        if let Some(rel_lib) = parse_missing_horizon_library(&err_text)
            && fetched_libs.insert(rel_lib.clone())
        {
            let hint_ver = parse_imported_horizon_client_version(&err_text)
                .unwrap_or_else(|| preferred_ver.clone());
            if download_single_horizon_library(shared, &mc_dir, &hint_ver, &rel_lib, cancel.clone())
                .await?
            {
                last_err = match run_horizon_prepare_cmd(
                    shared,
                    &prepare_exe,
                    horizon_root,
                    &mc_dir,
                    server_jar.as_deref(),
                    java_home.as_deref(),
                    cancel.clone(),
                )
                .await?
                {
                    Ok(()) => None,
                    Err(err) => Some(err),
                };
                continue;
            }
        }
        if let Some(req_ver) = parse_missing_horizon_version(&err_text)
            && staged_versions.insert(req_ver.clone())
        {
            shared.emit(Event::JobLog(format!(
                "Horizon requested Minecraft {req_ver}; downloading it automatically and retrying…"
            )));
            stage_vanilla_for_horizon(shared, &req_ver, &mc_dir, cancel.clone()).await?;
            if let Some(jar) =
                ensure_horizon_server_jar(shared, &req_ver, &mc_dir, cancel.clone()).await?
            {
                server_jar = Some(jar);
            }
            last_err = match run_horizon_prepare_cmd(
                shared,
                &prepare_exe,
                horizon_root,
                &mc_dir,
                server_jar.as_deref(),
                java_home.as_deref(),
                cancel.clone(),
            )
            .await?
            {
                Ok(()) => None,
                Err(err) => Some(err),
            };
            continue;
        }
        if let Some((url, dest)) = parse_horizon_pinned_manifest_hint(&err_text)
            && fetched_manifests.insert(url.clone())
        {
            shared.emit(Event::JobStage(
                "Fetching pinned Mojang manifest for Horizon",
            ));
            shared.emit(Event::JobLog(format!(
                "Downloading raw Mojang manifest {url} -> {}",
                dest.display()
            )));
            let raw_bytes = shared
                .client
                .get_bytes(&url)
                .await
                .with_context(|| format!("failed to fetch pinned manifest {url}"))?;
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&dest, &raw_bytes)
                .with_context(|| format!("failed to write pinned manifest {}", dest.display()))?;
            last_err = match run_horizon_prepare_cmd(
                shared,
                &prepare_exe,
                horizon_root,
                &mc_dir,
                server_jar.as_deref(),
                java_home.as_deref(),
                cancel.clone(),
            )
            .await?
            {
                Ok(()) => None,
                Err(err) => Some(err),
            };
            continue;
        }
        if let Some(req_ver) = parse_missing_horizon_server_version(&err_text)
            && fetched_servers.insert(req_ver.clone())
        {
            let json_path = mc_dir
                .join("versions")
                .join(&req_ver)
                .join(format!("{req_ver}.json"));
            if !json_path.is_file() {
                stage_vanilla_for_horizon(shared, &req_ver, &mc_dir, cancel.clone()).await?;
            }
            if let Some(jar) =
                ensure_horizon_server_jar(shared, &req_ver, &mc_dir, cancel.clone()).await?
            {
                server_jar = Some(jar);
                last_err = match run_horizon_prepare_cmd(
                    shared,
                    &prepare_exe,
                    horizon_root,
                    &mc_dir,
                    server_jar.as_deref(),
                    java_home.as_deref(),
                    cancel.clone(),
                )
                .await?
                {
                    Ok(()) => None,
                    Err(err) => Some(err),
                };
                continue;
            }
        }
        if let Some(expected_sha1) = parse_expected_server_jar_sha1(&err_text)
            && fetched_servers.insert(expected_sha1.clone())
        {
            if let Some(imported_ver) = parse_imported_horizon_client_version(&err_text) {
                let json_path = mc_dir
                    .join("versions")
                    .join(&imported_ver)
                    .join(format!("{imported_ver}.json"));
                if !json_path.is_file() {
                    let _ =
                        stage_vanilla_for_horizon(shared, &imported_ver, &mc_dir, cancel.clone())
                            .await;
                }
                if let Ok(Some(jar)) =
                    ensure_horizon_server_jar(shared, &imported_ver, &mc_dir, cancel.clone()).await
                    && stl_fetch::sha1_file_async(&jar)
                        .await
                        .map(|a| a.eq_ignore_ascii_case(&expected_sha1))
                        .unwrap_or(false)
                {
                    server_jar = Some(jar);
                }
            }
            let already_matches = match server_jar.as_deref() {
                Some(path) => stl_fetch::sha1_file_async(path)
                    .await
                    .ok()
                    .is_some_and(|a| a.eq_ignore_ascii_case(&expected_sha1)),
                None => false,
            };
            if !already_matches {
                server_jar = Some(
                    download_pinned_server_jar(shared, &mc_dir, &expected_sha1, cancel.clone())
                        .await?,
                );
            }
            last_err = match run_horizon_prepare_cmd(
                shared,
                &prepare_exe,
                horizon_root,
                &mc_dir,
                server_jar.as_deref(),
                java_home.as_deref(),
                cancel.clone(),
            )
            .await?
            {
                Ok(()) => None,
                Err(err) => Some(err),
            };
            continue;
        }
        break;
    }

    if let Some(err_text) = last_err {
        bail!("{err_text}");
    }

    run_horizon_sounds_cmd(shared, &prepare_exe, horizon_root, &mc_dir, cancel).await;

    let _ = std::fs::create_dir_all(&horizon_dir);
    let _ = std::fs::write(&marker, "ok\n");
    shared.logger.log("horizon-prepare completed successfully");
    Ok(())
}

const HORIZON_RELEASES_API: &str = "https://api.github.com/repos/horizon-rust/horizon/releases";
const HORIZON_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/horizon-rust/horizon/releases/latest";
const HORIZON_MAIN_LOCK_URL: &str =
    "https://raw.githubusercontent.com/horizon-rust/horizon/main/research-lock.json";
const HORIZON_RELEASE_STAMP_FILE: &str = ".horizon-release.json";
const HORIZON_RELEASE_CHECK_SECS: u64 = 24 * 60 * 60;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HorizonReleaseStamp {
    channel: String,
    identity: String,
    checked_unix: u64,
}

struct HorizonReleaseAsset {
    name: String,
    url: String,
    identity: String,
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn read_horizon_release_stamp(horizon_dir: &Path) -> Option<HorizonReleaseStamp> {
    let bytes = std::fs::read(horizon_dir.join(HORIZON_RELEASE_STAMP_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_horizon_release_stamp(horizon_dir: &Path, stamp: &HorizonReleaseStamp) {
    if let Ok(bytes) = serde_json::to_vec_pretty(stamp) {
        let _ = std::fs::write(horizon_dir.join(HORIZON_RELEASE_STAMP_FILE), bytes);
    }
}

fn select_horizon_asset(
    assets: &[serde_json::Value],
    platform: stl_meta::Platform,
) -> Option<HorizonReleaseAsset> {
    let want_arm = matches!(platform.arch, "arm64" | "aarch64");
    let os = platform.os.to_ascii_lowercase();
    let preferred: &[&str] = match (os.as_str(), want_arm) {
        ("windows", true) => &["horizon-windows-arm64.zip"],
        ("windows", false) => &["horizon-windows-x64.zip"],
        ("osx", true) => &["horizon-macos-arm64.zip"],
        ("osx", false) => &["horizon-macos-x64.zip"],
        ("linux", true) => &["horizon-linux-arm64.tar.gz"],
        ("linux", false) => &[
            "horizon-linux-x86_64.tar.gz",
            "horizon-linux-musl-x86_64.tar.gz",
        ],
        _ => &[],
    };
    let asset_from = |asset: &serde_json::Value| -> Option<HorizonReleaseAsset> {
        let name = asset.get("name").and_then(|v| v.as_str())?.to_owned();
        let url = asset
            .get("browser_download_url")
            .and_then(|v| v.as_str())?
            .to_owned();
        let identity = asset
            .get("digest")
            .and_then(|v| v.as_str())
            .or_else(|| asset.get("updated_at").and_then(|v| v.as_str()))
            .map(str::to_owned)
            .or_else(|| {
                asset
                    .get("size")
                    .and_then(|v| v.as_u64())
                    .map(|size| size.to_string())
            })
            .unwrap_or_default();
        Some(HorizonReleaseAsset {
            name,
            url,
            identity,
        })
    };
    for wanted in preferred {
        for asset in assets {
            let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.eq_ignore_ascii_case(wanted) {
                return asset_from(asset);
            }
        }
    }
    // Fallback for renamed/extension variants: never pick the server,
    // source archive or signature files.
    for asset in assets {
        let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let lower = name.to_ascii_lowercase();
        if lower.contains("server")
            || lower.contains("source")
            || lower.contains("sha256")
            || lower.ends_with(".json")
            || lower.ends_with(".sig")
            || lower.ends_with(".appimage")
        {
            continue;
        }
        let os_ok = match os.as_str() {
            "windows" => lower.starts_with("horizon-windows"),
            "osx" => lower.starts_with("horizon-macos"),
            _ => lower.starts_with("horizon-linux"),
        };
        if !os_ok {
            continue;
        }
        let is_arm = lower.contains("arm64") || lower.contains("aarch64");
        if is_arm != want_arm && (is_arm || lower.contains("x86_64") || lower.contains("x64")) {
            continue;
        }
        if lower.ends_with(".zip") || lower.ends_with(".tar.gz") {
            return asset_from(asset);
        }
    }
    None
}

async fn fetch_horizon_release(
    client: &reqwest::Client,
    tag: &str,
) -> Result<(String, Vec<serde_json::Value>)> {
    let url = if tag.trim().is_empty() {
        HORIZON_LATEST_RELEASE_API.to_owned()
    } else {
        format!("{HORIZON_RELEASES_API}/tags/{tag}")
    };
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
        .context("failed to query Horizon GitHub Releases API")?
        .error_for_status()
        .context("Horizon GitHub Releases API returned an error")?;
    let release: serde_json::Value = response
        .json()
        .await
        .context("invalid Horizon release JSON")?;
    let tag = release
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or(tag)
        .to_owned();
    let assets = release
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if assets.is_empty() {
        bail!("Horizon release has no downloadable assets");
    }
    Ok((tag, assets))
}

async fn fetch_horizon_lock_version(client: &reqwest::Client, url: &str) -> Option<String> {
    let response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let lock: serde_json::Value = response.json().await.ok()?;
    lock.get("minecraft")?
        .get("version")?
        .as_str()
        .map(str::trim)
        .filter(|value| stl_fetch::is_plain_name(value))
        .map(str::to_owned)
}

async fn horizon_release_supports_version(
    client: &reqwest::Client,
    tag: &str,
    target: &str,
) -> bool {
    let url =
        format!("https://raw.githubusercontent.com/horizon-rust/horizon/{tag}/research-lock.json");
    fetch_horizon_lock_version(client, &url).await.as_deref() == Some(target)
}

async fn horizon_release_for_version(
    client: &reqwest::Client,
    target: &str,
) -> Result<(String, String, Vec<serde_json::Value>)> {
    let target = target.trim();
    let main_version = fetch_horizon_lock_version(client, HORIZON_MAIN_LOCK_URL).await;
    if target.is_empty() || main_version.as_deref() == Some(target) {
        let (tag, assets) = fetch_horizon_release(client, "nightly").await?;
        return Ok((tag, "nightly".to_owned(), assets));
    }

    let mut checked = std::collections::HashSet::new();
    if let Ok((tag, assets)) = fetch_horizon_release(client, "").await {
        checked.insert(tag.clone());
        if horizon_release_supports_version(client, &tag, target).await {
            let channel = if tag.starts_with("nightly") {
                "nightly"
            } else {
                "stable"
            };
            return Ok((tag, channel.to_owned(), assets));
        }
    }

    for page in 1..=3 {
        let url = format!("{HORIZON_RELEASES_API}?per_page=100&page={page}");
        let response = client
            .get(&url)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await
            .context("failed to query Horizon GitHub Releases API")?
            .error_for_status()
            .context("Horizon GitHub Releases API returned an error")?;
        let releases: serde_json::Value = response
            .json()
            .await
            .context("invalid Horizon releases JSON")?;
        let Some(list) = releases.as_array() else {
            break;
        };
        if list.is_empty() {
            break;
        }
        for release in list {
            if release
                .get("draft")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                continue;
            }
            let Some(tag) = release.get("tag_name").and_then(|v| v.as_str()) else {
                continue;
            };
            if tag.starts_with("launcher@")
                || tag.starts_with("sdk-")
                || tag.starts_with("mod-index-")
                || tag == "nightly"
                || !checked.insert(tag.to_owned())
            {
                continue;
            }
            let assets = release
                .get("assets")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            if assets.is_empty() {
                continue;
            }
            if horizon_release_supports_version(client, tag, target).await {
                let channel = if tag.starts_with("nightly") {
                    "nightly"
                } else {
                    "stable"
                };
                return Ok((tag.to_owned(), channel.to_owned(), assets));
            }
        }
    }
    bail!("No Horizon release supports Minecraft {target}");
}

fn sanitize_horizon_build_version(value: &str) -> String {
    let cleaned: String = value
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "default".to_owned()
    } else {
        cleaned
    }
}

fn horizon_build_root(horizon_dir: &Path, version: &str) -> PathBuf {
    horizon_dir
        .join("builds")
        .join(sanitize_horizon_build_version(version))
}

fn horizon_build_version(build_root: &Path) -> Option<String> {
    if let Some(lock) = read_horizon_lock(build_root) {
        return Some(lock.version);
    }
    let entries = std::fs::read_dir(build_root).ok()?;
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if horizon_scan_skips_dir(&name) {
            continue;
        }
        if let Some(lock) = read_horizon_lock(&entry.path()) {
            return Some(lock.version);
        }
    }
    None
}

fn find_horizon_build_for_version(
    horizon_dir: &Path,
    version: &str,
    platform: stl_meta::Platform,
) -> Option<(PathBuf, PathBuf)> {
    let mut roots = vec![horizon_dir.to_path_buf()];
    if let Ok(entries) = std::fs::read_dir(horizon_dir.join("builds")) {
        let mut builds = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
            .collect::<Vec<_>>();
        builds.sort();
        roots.extend(builds);
    }
    for root in roots {
        let Some(build_version) = horizon_build_version(&root) else {
            continue;
        };
        if !version.trim().is_empty() && build_version != version.trim() {
            continue;
        }
        if let Some(exe) = find_horizon_executable(&root, platform) {
            return Some((exe, root));
        }
    }
    None
}

fn copy_horizon_path(source: &Path, destination: &Path) -> Result<()> {
    let metadata = std::fs::symlink_metadata(source)?;
    if metadata.file_type().is_symlink() {
        return Ok(());
    }
    if metadata.is_dir() {
        std::fs::create_dir_all(destination)?;
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            copy_horizon_path(&entry.path(), &destination.join(entry.file_name()))?;
        }
    } else {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(source, destination)?;
    }
    Ok(())
}

/// Moves a freshly extracted Horizon archive over the installed copy while
/// preserving the prepared resources and caches inside `.local`.
fn merge_extracted_horizon(extracted: &Path, destination: &Path) -> Result<PathBuf> {
    let entries: Vec<_> = std::fs::read_dir(extracted)?.flatten().collect();
    let dirs: Vec<_> = entries
        .iter()
        .filter(|entry| entry.path().is_dir())
        .collect();
    let (source_root, target_root) = if entries.len() == 1 && dirs.len() == 1 {
        (dirs[0].path(), destination.join(dirs[0].file_name()))
    } else {
        (extracted.to_path_buf(), destination.to_path_buf())
    };
    std::fs::create_dir_all(&target_root)?;
    for entry in std::fs::read_dir(&source_root)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".local" {
            continue;
        }
        let dest = target_root.join(&name);
        let existing_meta = std::fs::symlink_metadata(&dest).ok();
        if existing_meta.is_some() {
            if dest.is_dir() {
                let _ = std::fs::remove_dir_all(&dest);
            } else {
                let _ = std::fs::remove_file(&dest);
            }
        }
        if std::fs::rename(entry.path(), &dest).is_err() {
            copy_horizon_path(&entry.path(), &dest)?;
        }
    }
    Ok(target_root)
}

async fn resolve_horizon_binary(
    shared: &Arc<Shared>,
    instance: &Instance,
    repair: bool,
    cancel: CancellationToken,
) -> Result<(PathBuf, usize)> {
    if let Some(custom) = instance.horizon_binary_path.as_deref()
        && !custom.as_os_str().is_empty()
    {
        if custom.is_file() {
            return Ok((custom.to_path_buf(), 0));
        }
        bail!(
            "Configured Horizon executable does not exist: {}",
            custom.display()
        );
    }

    let horizon_dir = shared.layout.root.join("horizon");
    let platform = shared.planner.platform;
    let target_version = instance.version.trim().to_owned();
    let installed_build = find_horizon_build_for_version(&horizon_dir, &target_version, platform);
    let existing = if repair {
        None
    } else {
        installed_build.clone()
    };
    let now = now_unix_secs();

    if let Some((exe, build_root)) = &existing {
        let stamp = read_horizon_release_stamp(build_root);
        let is_nightly = stamp
            .as_ref()
            .map(|stamp| stamp.channel == "nightly")
            .unwrap_or_else(|| build_root == &horizon_dir);
        if !is_nightly {
            return Ok((exe.clone(), 0));
        }
        let recently_checked = stamp.as_ref().is_some_and(|stamp| {
            now.saturating_sub(stamp.checked_unix) < HORIZON_RELEASE_CHECK_SECS
        });
        if recently_checked {
            return Ok((exe.clone(), 0));
        }
    }

    let release = match horizon_release_for_version(shared.client.inner(), &target_version).await {
        Ok(release) => release,
        Err(error) => {
            if let Some((existing, _)) = existing {
                shared.logger.log(&format!(
                    "Horizon release check failed, keeping installed binary: {error:#}"
                ));
                return Ok((existing, 0));
            }
            return Err(error);
        }
    };
    let (tag, channel, assets) = release;
    let Some(asset) = select_horizon_asset(&assets, platform) else {
        if let Some((existing, _)) = existing {
            shared
                .logger
                .log("No compatible Horizon asset found; keeping installed binary");
            return Ok((existing, 0));
        }
        bail!(
            "No compatible Horizon binary found for {}/{}. Set a custom Horizon executable path in instance settings.",
            platform.os,
            platform.arch
        );
    };
    let identity = format!("{tag}:{}:{}", asset.name, asset.identity);
    let destination_root = if channel == "nightly" {
        horizon_dir.clone()
    } else if let Some((_, root)) = &existing {
        root.clone()
    } else {
        horizon_build_root(&horizon_dir, &target_version)
    };

    if let Some((exe, root)) = &existing
        && root == &destination_root
        && let Some(stamp) = read_horizon_release_stamp(&destination_root)
        && stamp.channel == channel
        && stamp.identity == identity
    {
        write_horizon_release_stamp(
            &destination_root,
            &HorizonReleaseStamp {
                channel,
                identity,
                checked_unix: now,
            },
        );
        return Ok((exe.clone(), 0));
    }

    if repair
        && let Some((old_exe, _)) = installed_build
        && let Some(parent) = old_exe.parent()
        && parent != horizon_dir
        && parent != destination_root
    {
        let _ = std::fs::remove_dir_all(parent);
    }
    std::fs::create_dir_all(&destination_root)?;

    shared.emit(Event::JobStage(if existing.is_some() {
        "Updating Horizon (Rust)"
    } else {
        "Fetching Horizon (Rust) release"
    }));
    shared.logger.log(&format!(
        "downloading Horizon asset {} from {} (Minecraft {target_version})",
        asset.name, asset.url
    ));

    let dest_file = destination_root.join(&asset.name);
    let dl_resp = shared
        .client
        .inner()
        .get(&asset.url)
        .send()
        .await
        .context("failed to download Horizon binary")?
        .error_for_status()
        .context("Horizon download returned an error")?;
    let total = dl_resp.content_length().unwrap_or(0);
    let progress = shared.progress.lock().unwrap().clone();
    progress.files_total.store(1, Ordering::Relaxed);
    progress.files_done.store(0, Ordering::Relaxed);
    progress.bytes_total.store(total, Ordering::Relaxed);
    progress.bytes_done.store(0, Ordering::Relaxed);

    let mut file = tokio::fs::File::create(&dest_file).await?;
    let mut stream = dl_resp.bytes_stream();
    let mut downloaded: u64 = 0;
    while let Some(chunk) = stream.next().await {
        if cancel.is_cancelled() {
            drop(file);
            let _ = tokio::fs::remove_file(&dest_file).await;
            bail!("cancelled");
        }
        let chunk = chunk.context("Horizon download interrupted")?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await?;
        progress.bytes_done.store(downloaded, Ordering::Relaxed);
        if total == 0 {
            progress.bytes_total.store(downloaded, Ordering::Relaxed);
        }
    }
    tokio::io::AsyncWriteExt::flush(&mut file).await?;
    drop(file);
    progress.files_done.store(1, Ordering::Relaxed);

    let lower = asset.name.to_ascii_lowercase();
    let extract_dir = destination_root.join(format!(".extract-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&extract_dir);
    std::fs::create_dir_all(&extract_dir)?;

    let exe = if lower.ends_with(".zip") {
        let arc = dest_file.clone();
        let out_dir = extract_dir.clone();
        tokio::task::spawn_blocking(move || -> Result<PathBuf> {
            let f = std::fs::File::open(&arc)?;
            let mut zip = zip::ZipArchive::new(f)?;
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i)?;
                let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
                    continue;
                };
                let out = out_dir.join(rel);
                if entry.is_dir() {
                    std::fs::create_dir_all(&out)?;
                } else {
                    if let Some(parent) = out.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    let mut out_f = std::fs::File::create(&out)?;
                    std::io::copy(&mut entry, &mut out_f)?;
                }
            }
            let _ = std::fs::remove_file(&arc);
            find_horizon_executable(&out_dir, platform)
                .ok_or_else(|| anyhow::anyhow!("Horizon archive did not contain an executable"))
        })
        .await??
    } else if lower.ends_with(".tar.gz") {
        let arc = dest_file.clone();
        let out_dir = extract_dir.clone();
        tokio::task::spawn_blocking(move || -> Result<PathBuf> {
            let status = std::process::Command::new("tar")
                .arg("-xzf")
                .arg(&arc)
                .arg("-C")
                .arg(&out_dir)
                .status()
                .context("failed to run tar to extract Horizon archive")?;
            if !status.success() {
                bail!("tar failed while extracting Horizon archive");
            }
            let _ = std::fs::remove_file(&arc);
            find_horizon_executable(&out_dir, platform)
                .ok_or_else(|| anyhow::anyhow!("Horizon archive did not contain an executable"))
        })
        .await??
    } else {
        dest_file
    };

    let _ = exe;
    let merged_root = tokio::task::spawn_blocking({
        let extract_dir = extract_dir.clone();
        let destination_root = destination_root.clone();
        move || -> Result<PathBuf> {
            let root = merge_extracted_horizon(&extract_dir, &destination_root)?;
            let _ = std::fs::remove_dir_all(&extract_dir);
            Ok(root)
        }
    })
    .await??;

    let installed = find_horizon_executable(&merged_root, platform)
        .or_else(|| find_horizon_executable(&destination_root, platform))
        .ok_or_else(|| anyhow::anyhow!("Horizon archive did not contain an executable"))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&installed, std::fs::Permissions::from_mode(0o755));
    }

    write_horizon_release_stamp(
        &destination_root,
        &HorizonReleaseStamp {
            channel,
            identity,
            checked_unix: now,
        },
    );

    Ok((installed, 1))
}

#[allow(clippy::too_many_arguments)]
async fn run_horizon(
    shared: &Arc<Shared>,
    id: &str,
    instance: &Instance,
    player: Option<Player>,
    repair: bool,
    default_wrapper: &str,
    started: Instant,
    cancel: CancellationToken,
) -> Result<usize> {
    let (horizon_exe, count) =
        resolve_horizon_binary(shared, instance, repair, cancel.clone()).await?;
    ensure_horizon_resources_prepared(shared, instance, &horizon_exe, repair, cancel.clone())
        .await?;
    sync_horizon_instance_versions(shared);
    if player.is_none() {
        return Ok(count);
    }
    if cancel.is_cancelled() {
        bail!("cancelled");
    }

    let game_dir = shared.layout.instance(id);
    std::fs::create_dir_all(&game_dir).context("cannot create the instance directory")?;
    crate::instance::migrate_horizon_instance(&game_dir);

    let wrapper_raw = instance
        .wrapper_command
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_wrapper)
        .trim();
    let wrapper = if wrapper_raw.is_empty() {
        Vec::new()
    } else {
        crate::args::split(wrapper_raw)?
    };

    // Pass prepared `--resources` and launch from `game_dir` so saves/options/mods stay
    // isolated per instance across all Horizon versions (including v0.2.97, which does
    // not accept `--game-dir` or `--home`).
    let horizon_root = horizon_exe.parent().unwrap_or(&game_dir);
    let resources_dir = horizon_resources_dir(horizon_root, &instance.version);
    let mut args = vec![
        "--resources".to_owned(),
        resources_dir.to_string_lossy().into_owned(),
    ];
    if let Some(ref p) = player {
        let name = p.name.trim();
        if !name.is_empty() {
            args.push("--name".to_owned());
            args.push(name.to_owned());
        }
    }
    if instance.window_width > 0 {
        args.push("--width".to_owned());
        args.push(instance.window_width.to_string());
    }
    if instance.window_height > 0 {
        args.push("--height".to_owned());
        args.push(instance.window_height.to_string());
    }
    let spec = stl_java::LaunchSpec {
        java: horizon_exe.clone(),
        wrapper,
        args,
        cwd: game_dir,
        secrets: Vec::new(),
    };
    shared.logger.log(&format!(
        "launching Horizon (Rust) {id}: {} prepared in {} ms, {count} files downloaded",
        horizon_exe.display(),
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
        (game.notify)();
        *game.game.lock().unwrap() = None;
        match result {
            Ok(code) => {
                game.logger.log(&format!("Horizon exited with {code:?}"));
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

pub(super) fn import_external_instances(shared: Arc<Shared>, imports: Vec<ExternalInstanceImport>) {
    if imports.is_empty() {
        shared.emit(Event::InstancesImported(Ok(Vec::new())));
        return;
    }
    let progress = Arc::new(Progress::default());
    progress
        .files_total
        .store(imports.len() as u64, Ordering::Relaxed);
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
    let manifest: MrpackManifest =
        serde_json::from_slice(&bytes).context("Cannot parse modrinth.index.json")?;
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
        "mediafilez.forgecdn.net",
        "mediafiles.forgecdn.net",
    ];
    if !allowed.iter().any(|domain| {
        host == *domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    }) {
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
        manifest
            .name
            .clone()
            .or_else(|| manifest.version_id.clone())
            .unwrap_or_else(|| "Imported Modpack".into())
    } else {
        instance.name.trim().to_owned()
    };
    instance.version = game_version.clone();
    instance.loader = match (
        manifest.dependencies.get("fabric-loader"),
        manifest.dependencies.get("forge"),
        manifest.dependencies.get("neoforge"),
    ) {
        (Some(version), _, _) => Loader::Fabric {
            version: version.clone(),
        },
        (_, Some(version), _) => Loader::Forge {
            version: version.clone(),
        },
        (_, _, Some(version)) => Loader::NeoForge {
            version: version.clone(),
        },
        _ if manifest.dependencies.contains_key("quilt-loader") => {
            bail!(
                "This modpack requires a mod loader that is not supported by this Blaze build yet."
            );
        }
        _ => Loader::Vanilla,
    };
    Ok(instance)
}

fn mrpack_download_items(manifest: &MrpackManifest, instance_dir: &Path) -> Result<Vec<Item>> {
    let mut items = Vec::with_capacity(manifest.files.len());
    for file in &manifest.files {
        if file.env.as_ref().and_then(|env| env.client.as_deref()) == Some("unsupported") {
            continue;
        }
        let relative = safe_mrpack_relative_path(&file.path)?;
        reject_reserved_mrpack_path(&relative)?;
        let sha1 = file
            .hashes
            .get("sha1")
            .context("Modpack file is missing its SHA-1 hash")?;
        if !is_sha1(sha1) {
            bail!("Modpack contains an invalid SHA-1 hash for {}", file.path);
        }
        let allowed_urls: Vec<String> = file
            .downloads
            .iter()
            .filter(|url| allowed_mrpack_url(url).is_ok())
            .cloned()
            .collect();
        let Some((primary_url, fallback_urls)) = allowed_urls.split_first() else {
            bail!(
                "Modpack file has no supported HTTPS download URL: {}",
                file.path
            );
        };
        if file.file_size.is_some_and(|size| size > 1024 * 1024 * 1024) {
            bail!("Modpack file is larger than 1 GiB: {}", file.path);
        }
        items.push(Item {
            url: primary_url.clone(),
            fallback_urls: fallback_urls.to_vec(),
            dest: instance_dir.join(relative),
            sha1: Some(sha1.to_ascii_lowercase()),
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

/// Reads the optional `pack.png` avatar at the archive root and saves it as
/// the imported instance icon.
fn extract_mrpack_icon(archive_path: &Path, instance_dir: &Path) -> Result<Option<PathBuf>> {
    const MAX_ICON_BYTES: u64 = 2 * 1024 * 1024;
    let file = File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file).context("Invalid .mrpack ZIP archive")?;
    let Ok(mut entry) = archive.by_name("pack.png") else {
        return Ok(None);
    };
    if entry.size() > MAX_ICON_BYTES {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    (&mut entry)
        .take(MAX_ICON_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_ICON_BYTES {
        return Ok(None);
    }
    let Some(extension) = crate::detect_image_extension(&bytes) else {
        return Ok(None);
    };
    let icon_path = instance_dir.join(format!("icon.{extension}"));
    std::fs::write(&icon_path, &bytes)?;
    Ok(Some(icon_path))
}

fn extract_mrpack_overrides_with_limit(
    archive_path: &Path,
    instance_dir: &Path,
    max_override_bytes: u64,
) -> Result<usize> {
    extract_zip_overrides_with_limit(
        archive_path,
        instance_dir,
        &["overrides/", "client-overrides/"],
        max_override_bytes,
    )
}

fn extract_zip_overrides_with_limit(
    archive_path: &Path,
    instance_dir: &Path,
    prefixes: &[&str],
    max_override_bytes: u64,
) -> Result<usize> {
    const MAX_OVERRIDE_ENTRIES: usize = 50_000;
    let file = File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file).context("Invalid modpack ZIP archive")?;
    let mut extracted = 0usize;
    let mut total_bytes = 0u64;
    let mut buffer = [0_u8; 64 * 1024];
    let mut created_dirs = std::collections::HashSet::<PathBuf>::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let entry_name = entry.name().replace('\\', "/");
        let relative_name = prefixes
            .iter()
            .find_map(|prefix| entry_name.strip_prefix(prefix));
        let Some(relative_name) = relative_name else {
            continue;
        };
        if entry
            .unix_mode()
            .is_some_and(|mode| mode & 0o170000 == 0o120000)
        {
            bail!("Symbolic links are not allowed in modpack overrides.");
        }
        if entry.is_dir() || entry_name.ends_with('/') || relative_name.is_empty() {
            continue;
        }
        if extracted >= MAX_OVERRIDE_ENTRIES {
            bail!("Modpack overrides contain too many files.");
        }
        let relative = safe_mrpack_relative_path(relative_name)?;
        reject_reserved_mrpack_path(&relative)?;
        ensure_no_symlink_parent(instance_dir, &relative)?;
        let destination = instance_dir.join(&relative);
        if !destination.starts_with(instance_dir) {
            bail!("Modpack override path escaped the instance directory.");
        }
        if let Some(parent) = destination.parent()
            && created_dirs.insert(parent.to_path_buf())
        {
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

const MAX_MODPACK_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_MODPACK_ICON_BYTES: usize = 5 * 1024 * 1024;
// The shared client already bounds connect time and idle-read stalls. These
// are only generous upper bounds for complete transfers: a 60-second total
// timeout used to abort large mod files partway through on slower links.
const CURSEFORGE_FILE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30 * 60);
const CURSEFORGE_ARCHIVE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60 * 60);

pub(super) fn install_catalog_modpack(
    shared: Arc<Shared>,
    request_id: u64,
    request: crate::catalog::CatalogAutoInstallRequest,
) {
    let cancel = CancellationToken::new();
    let display_name = if request.project_title.trim().is_empty() {
        "modpack".to_owned()
    } else {
        request.project_title.clone()
    };
    let progress = Arc::new(Progress::default());
    let task_id = shared.begin_cancellable_download_task(
        format!("Installing modpack · {display_name}"),
        progress.clone(),
        cancel.clone(),
    );
    shared.emit(Event::CatalogInstallStarted {
        request_id,
        instance: display_name.clone(),
        project_title: display_name.clone(),
    });

    tokio::spawn(async move {
        let result = install_catalog_modpack_files(
            &shared,
            request_id,
            task_id,
            &request,
            progress,
            cancel.clone(),
            None,
        )
        .await;
        shared.finish_download_task(task_id);
        emit_catalog_modpack_result(&shared, request_id, display_name, cancel, result);
    });
}

pub(super) fn update_catalog_modpack(
    shared: Arc<Shared>,
    request_id: u64,
    instance_id: String,
    request: crate::catalog::CatalogAutoInstallRequest,
) {
    let cancel = CancellationToken::new();
    let display_name = if request.project_title.trim().is_empty() {
        "modpack".to_owned()
    } else {
        request.project_title.clone()
    };
    let progress = Arc::new(Progress::default());
    let task_id = shared.begin_cancellable_download_task(
        format!("Updating modpack · {display_name}"),
        progress.clone(),
        cancel.clone(),
    );
    shared.emit(Event::CatalogInstallStarted {
        request_id,
        instance: instance_id.clone(),
        project_title: display_name.clone(),
    });

    tokio::spawn(async move {
        let result = match crate::instance::load(&shared.layout, &instance_id) {
            Ok(existing) => install_catalog_modpack_files(
                &shared,
                request_id,
                task_id,
                &request,
                progress,
                cancel.clone(),
                Some(existing),
            )
            .await
            .map(|(id, count)| (id, count)),
            Err(error) => Err(error),
        };
        shared.finish_download_task(task_id);
        let cancel_for_message = cancel.clone();
        match result {
            Ok((updated_id, _count)) => {
                shared.send_instances();
                shared.emit(Event::CatalogModpackUpdated {
                    request_id,
                    instance: updated_id,
                    project_title: display_name,
                    result: Ok(()),
                });
            }
            Err(error) => {
                let message = if cancel_for_message.is_cancelled() {
                    "Cancelled.".to_owned()
                } else {
                    format!("{error:#}")
                };
                shared
                    .logger
                    .log(&format!("catalog modpack update: {message}"));
                shared.emit(Event::CatalogModpackUpdated {
                    request_id,
                    instance: instance_id,
                    project_title: display_name,
                    result: Err(message),
                });
            }
        }
    });
}

pub(super) fn install_catalog_modpack_version(
    shared: Arc<Shared>,
    request_id: u64,
    request: crate::catalog::CatalogInstallRequest,
    icon_url: Option<String>,
) {
    let cancel = CancellationToken::new();
    let display_name = if request.project_title.trim().is_empty() {
        "modpack".to_owned()
    } else {
        request.project_title.clone()
    };
    let progress = Arc::new(Progress::default());
    let task_id = shared.begin_cancellable_download_task(
        format!("Installing modpack · {display_name}"),
        progress.clone(),
        cancel.clone(),
    );
    shared.emit(Event::CatalogInstallStarted {
        request_id,
        instance: display_name.clone(),
        project_title: display_name.clone(),
    });

    tokio::spawn(async move {
        let result = install_catalog_modpack_chosen(
            &shared,
            request_id,
            task_id,
            request.provider,
            &request.project_id,
            &request.project_title,
            &request.version,
            icon_url.as_deref(),
            None,
            progress,
            cancel.clone(),
        )
        .await;
        shared.finish_download_task(task_id);
        emit_catalog_modpack_result(&shared, request_id, display_name, cancel, result);
    });
}

fn emit_catalog_modpack_result(
    shared: &Arc<Shared>,
    request_id: u64,
    display_name: String,
    cancel: CancellationToken,
    result: Result<(String, usize)>,
) {
    match result {
        Ok((instance_id, _count)) => {
            shared.send_instances();
            shared.emit(Event::InstanceSaved(instance_id.clone()));
            shared.emit(Event::CatalogInstallFinished {
                request_id,
                instance: instance_id,
                project_title: display_name,
                result: Ok(()),
            });
        }
        Err(error) => {
            let message = if cancel.is_cancelled() {
                "Cancelled.".to_owned()
            } else {
                format!("{error:#}")
            };
            shared
                .logger
                .log(&format!("catalog modpack install: {message}"));
            shared.emit(Event::CatalogInstallFinished {
                request_id,
                instance: display_name.clone(),
                project_title: display_name,
                result: Err(message),
            });
        }
    }
}

async fn install_catalog_modpack_files(
    shared: &Arc<Shared>,
    request_id: u64,
    task_id: u64,
    request: &crate::catalog::CatalogAutoInstallRequest,
    progress: Arc<Progress>,
    cancel: CancellationToken,
    target_instance: Option<Instance>,
) -> Result<(String, usize)> {
    shared.set_download_task_stage(task_id, "Fetching modpack versions");
    let versions_req = crate::catalog::CatalogVersionsRequest {
        request_key: format!("modpack:{}", request.project_id),
        provider: request.provider,
        project_id: request.project_id.clone(),
        kind: "modpacks".to_owned(),
        game_version: String::new(),
        loader: String::new(),
    };
    let versions = tokio::select! {
        _ = cancel.cancelled() => bail!("cancelled"),
        res = crate::catalog::versions(&shared.client, &shared.layout, &versions_req) => res?,
    };
    let expected_ext = match request.provider {
        crate::catalog::CatalogProvider::Modrinth => "mrpack",
        crate::catalog::CatalogProvider::CurseForge => "zip",
        crate::catalog::CatalogProvider::Custom | crate::catalog::CatalogProvider::CustomMine => {
            "mrpack"
        }
        crate::catalog::CatalogProvider::Horizon => "hpack",
    };
    let chosen = versions
        .iter()
        .filter(|v| {
            v.file_name
                .rsplit_once('.')
                .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case(expected_ext))
        })
        .max_by(|left, right| {
            crate::catalog::release_channel_priority(&left.version_type)
                .cmp(&crate::catalog::release_channel_priority(
                    &right.version_type,
                ))
                .then_with(|| left.updated.cmp(&right.updated))
        })
        .or_else(|| {
            versions.iter().max_by(|left, right| {
                crate::catalog::release_channel_priority(&left.version_type)
                    .cmp(&crate::catalog::release_channel_priority(
                        &right.version_type,
                    ))
                    .then_with(|| left.updated.cmp(&right.updated))
            })
        })
        .ok_or_else(|| anyhow::anyhow!("No downloadable versions found for this modpack"))?;

    install_catalog_modpack_chosen(
        shared,
        request_id,
        task_id,
        request.provider,
        &request.project_id,
        &request.project_title,
        chosen,
        request.icon_url.as_deref(),
        target_instance,
        progress,
        cancel,
    )
    .await
}

async fn download_modpack_archive_with_retry(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
    progress: &Progress,
    cancel: &CancellationToken,
) -> Result<()> {
    let mut last_err = anyhow::anyhow!("no attempt made");
    let mut next_delay: Option<std::time::Duration> = None;
    for attempt in 0..=6 {
        if cancel.is_cancelled() {
            bail!("cancelled");
        }
        if attempt > 0 {
            let sleep_for = next_delay.take().unwrap_or_else(|| {
                std::time::Duration::from_millis((500u64 << attempt.min(5)).min(16_000))
            });
            tokio::select! {
                _ = cancel.cancelled() => bail!("cancelled"),
                _ = tokio::time::sleep(sleep_for) => {}
            }
        }
        let part = dest.with_extension("part");
        let resp = tokio::select! {
            _ = cancel.cancelled() => bail!("cancelled"),
            r = client.get(url).timeout(CURSEFORGE_ARCHIVE_TIMEOUT).send() => r,
        };
        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                last_err = e.into();
                continue;
            }
        };
        let status = resp.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            next_delay = parse_curseforge_retry_after(resp.headers());
            last_err = anyhow::anyhow!("HTTP 429 Too Many Requests");
            continue;
        }
        if !status.is_success() {
            let detail = response_error_detail(resp).await;
            last_err = anyhow::anyhow!("modpack download returned {detail}");
            if status.is_client_error() {
                return Err(last_err);
            }
            continue;
        }
        let total = resp.content_length().or(expected_size).unwrap_or(0);
        if total > MAX_MODPACK_ARCHIVE_BYTES {
            bail!("Modpack archive exceeds the 512 MiB safety limit");
        }
        progress.files_total.store(1, Ordering::Relaxed);
        progress.files_done.store(0, Ordering::Relaxed);
        progress.bytes_total.store(total, Ordering::Relaxed);
        progress.bytes_done.store(0, Ordering::Relaxed);

        let mut file = tokio::fs::File::create(&part).await?;
        let mut stream = resp.bytes_stream();
        let mut downloaded: u64 = 0;
        let mut ok = true;
        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => {
                    drop(file);
                    let _ = tokio::fs::remove_file(&part).await;
                    bail!("cancelled");
                }
                chunk = stream.next() => chunk,
            };
            let Some(chunk) = next else { break };
            match chunk {
                Ok(bytes) => {
                    downloaded = downloaded.saturating_add(bytes.len() as u64);
                    if downloaded > MAX_MODPACK_ARCHIVE_BYTES {
                        drop(file);
                        let _ = tokio::fs::remove_file(&part).await;
                        bail!("Modpack archive exceeds the 512 MiB safety limit");
                    }
                    if let Err(e) = tokio::io::AsyncWriteExt::write_all(&mut file, &bytes).await {
                        last_err = e.into();
                        ok = false;
                        break;
                    }
                    progress.bytes_done.store(downloaded, Ordering::Relaxed);
                    if total == 0 {
                        progress.bytes_total.store(downloaded, Ordering::Relaxed);
                    }
                }
                Err(e) => {
                    last_err = e.into();
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            let _ = tokio::io::AsyncWriteExt::flush(&mut file).await;
            drop(file);
            tokio::fs::rename(&part, dest).await?;
            progress.files_done.store(1, Ordering::Relaxed);
            return Ok(());
        }
        drop(file);
        let _ = tokio::fs::remove_file(&part).await;
    }
    Err(last_err.context("failed to download modpack archive"))
}

#[allow(clippy::too_many_arguments)]
async fn install_catalog_modpack_chosen(
    shared: &Arc<Shared>,
    request_id: u64,
    task_id: u64,
    provider: crate::catalog::CatalogProvider,
    project_id: &str,
    project_title: &str,
    chosen: &crate::catalog::CatalogVersion,
    icon_url: Option<&str>,
    target_instance: Option<Instance>,
    progress: Arc<Progress>,
    cancel: CancellationToken,
) -> Result<(String, usize)> {
    crate::catalog::validate_download_url(provider, &chosen.download_url)?;
    let is_mrpack = chosen
        .file_name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("mrpack"));
    let ext = if is_mrpack { "mrpack" } else { "zip" };
    let tmp_dir = shared.layout.root.join("updates");
    tokio::fs::create_dir_all(&tmp_dir).await?;
    let tmp_archive = tmp_dir.join(format!(
        "catalog-modpack-{}-{request_id}.{ext}",
        std::process::id()
    ));

    shared.set_download_task_stage(task_id, "Downloading modpack archive");
    shared.logger.log(&format!(
        "modpack download: {project_title} ({})",
        chosen.file_name
    ));
    if let Err(err) = download_modpack_archive_with_retry(
        shared.client.inner(),
        &chosen.download_url,
        &tmp_archive,
        chosen.size,
        &progress,
        &cancel,
    )
    .await
    {
        let _ = tokio::fs::remove_file(&tmp_archive).await;
        return Err(err);
    }

    let mut draft = match target_instance {
        Some(instance) => instance,
        None => {
            let mut draft = Instance::default();
            draft.name = project_title.to_owned();
            draft
        }
    };
    draft.modpack = Some(crate::instance::ModpackOrigin {
        provider: provider.as_str().to_owned(),
        project_id: project_id.to_owned(),
        title: project_title.to_owned(),
    });
    shared.set_download_task_stage(task_id, "Installing modpack & downloading mods…");
    progress.files_total.store(0, Ordering::Relaxed);
    progress.files_done.store(0, Ordering::Relaxed);
    progress.bytes_total.store(0, Ordering::Relaxed);
    progress.bytes_done.store(0, Ordering::Relaxed);
    let result = if is_mrpack {
        install_mrpack_files(
            shared,
            &tmp_archive,
            draft,
            progress,
            Some(task_id),
            cancel.clone(),
        )
        .await
    } else {
        install_curseforge_modpack_zip(
            shared,
            &tmp_archive,
            draft,
            progress,
            Some(task_id),
            cancel.clone(),
        )
        .await
    };
    let _ = tokio::fs::remove_file(&tmp_archive).await;
    if let Ok((ref instance_id, _)) = result
        && let Some(raw_icon) = icon_url.map(str::trim).filter(|u| !u.is_empty())
        && crate::catalog::validate_image_url(raw_icon).is_ok()
    {
        shared.set_download_task_stage(task_id, "Saving modpack icon…");
        if let Ok(resp) = shared
            .client
            .inner()
            .get(raw_icon)
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await
            && resp.status().is_success()
            && resp
                .content_length()
                .is_none_or(|len| len <= MAX_MODPACK_ICON_BYTES as u64)
        {
            let mut stream = resp.bytes_stream();
            let mut bytes = Vec::new();
            let mut too_big = false;
            while let Some(Ok(chunk)) = stream.next().await {
                if cancel.is_cancelled() {
                    too_big = true;
                    break;
                }
                if bytes.len().saturating_add(chunk.len()) > MAX_MODPACK_ICON_BYTES {
                    too_big = true;
                    break;
                }
                bytes.extend_from_slice(&chunk);
            }
            if !too_big && !bytes.is_empty() {
                let lower_path = raw_icon
                    .split('?')
                    .next()
                    .unwrap_or(raw_icon)
                    .to_ascii_lowercase();
                let ext = if lower_path.ends_with(".webp") {
                    "webp"
                } else if lower_path.ends_with(".jpg") || lower_path.ends_with(".jpeg") {
                    "jpg"
                } else {
                    "png"
                };
                let icon_path = shared
                    .layout
                    .instance(instance_id)
                    .join(format!("icon.{ext}"));
                if tokio::fs::write(&icon_path, &bytes).await.is_ok()
                    && let Ok(mut inst) = crate::instance::load(&shared.layout, instance_id)
                {
                    inst.icon_path = Some(icon_path);
                    let _ = crate::instance::save(&shared.layout, inst);
                }
            }
        }
    }
    result
}

fn sanitize_curseforge_filename(raw: &str) -> Option<String> {
    let clean = raw.trim();
    let lower = clean.to_ascii_lowercase();
    if clean.is_empty()
        || clean.len() > 180
        || clean == "."
        || clean == ".."
        || clean.contains(['/', '\\', ':', '\0'])
        || clean.contains("..")
        || clean.chars().any(char::is_control)
        || !(lower.ends_with(".jar") || lower.ends_with(".zip"))
    {
        return None;
    }
    Some(clean.to_owned())
}

fn curseforge_filename_from_response(resp: &reqwest::Response) -> Option<String> {
    let cd_name = resp
        .headers()
        .get(reqwest::header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(|cd| {
            cd.split(';').find_map(|part| {
                let trimmed = part.trim();
                let val = trimmed
                    .strip_prefix("filename=")
                    .or_else(|| trimmed.strip_prefix("FILENAME="))?;
                sanitize_curseforge_filename(val.trim().trim_matches('"').trim_matches('\''))
            })
        });
    cd_name.or_else(|| {
        resp.url()
            .path_segments()
            .and_then(|mut s| s.next_back())
            .and_then(|seg| {
                let decoded = seg.replace("%20", " ").replace("%2B", "+");
                sanitize_curseforge_filename(&decoded)
            })
    })
}

#[derive(Clone, Debug)]
struct CfFileMeta {
    file_name: Option<String>,
    size: Option<u64>,
    sha1: Option<String>,
    available: bool,
    class_subdir: &'static str,
}

/// The proxy and CurseForge may ask for a backoff longer than the 15-second
/// clamp used by regular CDN downloads (`stl_fetch::parse_retry_after`).
fn parse_curseforge_retry_after(
    headers: &reqwest::header::HeaderMap,
) -> Option<std::time::Duration> {
    let raw = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim();
    let secs: u64 = raw.parse().ok()?;
    Some(std::time::Duration::from_secs(secs.clamp(1, 60)))
}

/// Reads the beginning of an error response so proxy error codes such as
/// `untrusted_download_url` or `download_rejected` are shown to the user
/// instead of only the bare HTTP status.
async fn response_error_detail(resp: reqwest::Response) -> String {
    let status = resp.status();
    let mut detail = String::new();
    let mut stream = resp.bytes_stream();
    while detail.len() < 400 {
        let Some(next) = stream.next().await else {
            break;
        };
        let Ok(chunk) = next else {
            break;
        };
        let remaining = 400 - detail.len();
        let take = remaining.min(chunk.len());
        detail.push_str(&String::from_utf8_lossy(&chunk[..take]));
        if chunk.len() > take {
            break;
        }
    }
    let mut collapsed = String::with_capacity(detail.len());
    for word in detail.split_whitespace() {
        if !collapsed.is_empty() {
            collapsed.push(' ');
        }
        collapsed.push_str(word);
    }
    if collapsed.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {collapsed}")
    }
}

#[derive(Clone, Debug)]
struct CurseforgeDownload {
    pid: u64,
    fid: u64,
    url: String,
    orig_dest: PathBuf,
    sha1: Option<String>,
    size: Option<u64>,
    resolve_name: bool,
    available: bool,
}

fn read_curseforge_file_meta(entry: &serde_json::Value, resolved: &mut HashMap<u64, CfFileMeta>) {
    let Some(id) = entry.get("id").and_then(|v| v.as_u64()) else {
        return;
    };
    let file_name = entry
        .get("fileName")
        .and_then(|v| v.as_str())
        .and_then(sanitize_curseforge_filename);
    let size = entry.get("fileLength").and_then(|v| v.as_u64());
    let sha1 = entry
        .get("hashes")
        .and_then(|h| h.as_array())
        .and_then(|hashes| {
            hashes
                .iter()
                .find(|h| h.get("algo").and_then(|a| a.as_u64()) == Some(1))
                .and_then(|h| h.get("value").and_then(|v| v.as_str()))
                .filter(|h| is_sha1(h))
                .map(str::to_ascii_lowercase)
        });
    let available = entry
        .get("isAvailable")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let class_subdir = match entry.get("classId").and_then(|v| v.as_u64()) {
        Some(12) => "resourcepacks",
        Some(6552) => "shaderpacks",
        _ => "mods",
    };
    resolved.insert(
        id,
        CfFileMeta {
            file_name,
            size,
            sha1,
            available,
            class_subdir,
        },
    );
}

async fn resolve_curseforge_files_metadata(
    client: &reqwest::Client,
    proxy: &str,
    file_ids: &[u64],
    cancel: &CancellationToken,
) -> HashMap<u64, CfFileMeta> {
    let batch_url = format!("{proxy}/mods/files");
    let mut resolved = HashMap::new();
    let mut pending: std::collections::VecDeque<Vec<u64>> =
        file_ids.chunks(100).map(<[u64]>::to_vec).collect();
    while let Some(chunk) = pending.pop_front() {
        if cancel.is_cancelled() {
            break;
        }
        let mut next_delay: Option<std::time::Duration> = None;
        let mut split_chunk = false;
        for attempt in 0..=4u32 {
            if attempt > 0 {
                let sleep_for = next_delay.take().unwrap_or_else(|| {
                    std::time::Duration::from_millis(400u64 << (attempt - 1).min(4))
                });
                tokio::select! {
                    _ = cancel.cancelled() => return resolved,
                    _ = tokio::time::sleep(sleep_for) => {}
                }
            }
            let resp = tokio::select! {
                _ = cancel.cancelled() => return resolved,
                r = client
                    .post(&batch_url)
                    .json(&serde_json::json!({ "fileIds": &chunk }))
                    .timeout(std::time::Duration::from_secs(30))
                    .send() => r,
            };
            let Ok(resp) = resp else { continue };
            let status = resp.status();
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                next_delay = parse_curseforge_retry_after(resp.headers());
                continue;
            }
            if !status.is_success() {
                if status.is_client_error() {
                    // A single unknown file ID can make CurseForge reject the
                    // entire batch; split it so the rest of the metadata is kept.
                    if chunk.len() > 1 {
                        split_chunk = true;
                    }
                    break;
                }
                continue;
            }
            if let Ok(json) = resp.json::<serde_json::Value>().await
                && let Some(arr) = json.get("data").and_then(|d| d.as_array())
            {
                for entry in arr {
                    read_curseforge_file_meta(entry, &mut resolved);
                }
                break;
            }
        }
        if split_chunk {
            let mid = chunk.len() / 2;
            pending.push_front(chunk[mid..].to_vec());
            pending.push_front(chunk[..mid].to_vec());
        }
    }
    resolved
}

async fn download_curseforge_file(
    client: &reqwest::Client,
    job: &CurseforgeDownload,
    progress: &Progress,
    cancel: &CancellationToken,
    max_attempts: u32,
) -> std::result::Result<(PathBuf, String), String> {
    let mut last_err = String::from("download failed");
    let mut next_delay: Option<std::time::Duration> = None;
    for attempt in 0..=max_attempts {
        if cancel.is_cancelled() {
            return Err("cancelled".to_owned());
        }
        if attempt > 0 {
            let delay = next_delay.take().unwrap_or_else(|| {
                std::time::Duration::from_millis(800u64 << (attempt - 1).min(4))
            });
            tokio::select! {
                _ = cancel.cancelled() => return Err("cancelled".to_owned()),
                _ = tokio::time::sleep(delay) => {}
            }
        }
        let resp = tokio::select! {
            _ = cancel.cancelled() => return Err("cancelled".to_owned()),
            r = client.get(&job.url).timeout(CURSEFORGE_FILE_TIMEOUT).send() => r,
        };
        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                last_err = e.to_string();
                continue;
            }
        };
        let status = resp.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            next_delay = parse_curseforge_retry_after(resp.headers());
            last_err = "HTTP 429".to_owned();
            continue;
        }
        if !status.is_success() {
            last_err = response_error_detail(resp).await;
            if status.is_client_error() {
                break;
            }
            continue;
        }
        let mut added_total = 0u64;
        if job.size.is_none()
            && let Some(cl) = resp.content_length()
        {
            progress.bytes_total.fetch_add(cl, Ordering::Relaxed);
            added_total = cl;
        }
        let dest = if job.resolve_name {
            curseforge_filename_from_response(&resp)
                .and_then(|real| job.orig_dest.parent().map(|p| p.join(real)))
                .unwrap_or_else(|| job.orig_dest.clone())
        } else {
            job.orig_dest.clone()
        };
        if let Some(parent) = dest.parent()
            && let Err(e) = tokio::fs::create_dir_all(parent).await
        {
            if added_total > 0 {
                progress
                    .bytes_total
                    .fetch_sub(added_total, Ordering::Relaxed);
            }
            last_err = e.to_string();
            continue;
        }
        let mut part_os = dest.as_os_str().to_owned();
        part_os.push(format!(
            ".{}.{}-{}.part",
            std::process::id(),
            job.pid,
            job.fid
        ));
        let tmp = PathBuf::from(part_os);
        let mut file = match tokio::fs::File::create(&tmp).await {
            Ok(f) => f,
            Err(e) => {
                if added_total > 0 {
                    progress
                        .bytes_total
                        .fetch_sub(added_total, Ordering::Relaxed);
                }
                last_err = e.to_string();
                continue;
            }
        };
        let mut stream = resp.bytes_stream();
        let mut received = 0u64;
        let mut ok = true;
        use sha1::Digest as _;
        let mut hasher = sha1::Sha1::new();
        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => {
                    ok = false;
                    last_err = "cancelled".to_owned();
                    break;
                }
                chunk = stream.next() => chunk,
            };
            let Some(chunk) = next else { break };
            match chunk {
                Ok(bytes) => {
                    hasher.update(&bytes);
                    received = received.saturating_add(bytes.len() as u64);
                    progress
                        .bytes_done
                        .fetch_add(bytes.len() as u64, Ordering::Relaxed);
                    if let Err(e) = tokio::io::AsyncWriteExt::write_all(&mut file, &bytes).await {
                        ok = false;
                        last_err = e.to_string();
                        break;
                    }
                }
                Err(e) => {
                    ok = false;
                    last_err = e.to_string();
                    break;
                }
            }
        }
        let _ = tokio::io::AsyncWriteExt::flush(&mut file).await;
        drop(file);
        if ok {
            let actual_sha1 = format!("{:x}", hasher.finalize());
            if job
                .sha1
                .as_deref()
                .is_some_and(|exp| !exp.eq_ignore_ascii_case(&actual_sha1))
            {
                last_err = "SHA-1 mismatch".to_owned();
            } else if let Err(e) = tokio::fs::rename(&tmp, &dest).await {
                last_err = format!("rename failed: {e}");
            } else {
                return Ok((dest, actual_sha1));
            }
        }
        progress.bytes_done.fetch_sub(received, Ordering::Relaxed);
        if added_total > 0 {
            progress
                .bytes_total
                .fetch_sub(added_total, Ordering::Relaxed);
        }
        let _ = tokio::fs::remove_file(&tmp).await;
        if last_err == "cancelled" {
            return Err(last_err);
        }
    }
    Err(last_err)
}

async fn install_curseforge_modpack_zip(
    shared: &Arc<Shared>,
    archive: &Path,
    mut draft: Instance,
    progress: Arc<Progress>,
    task_id: Option<u64>,
    cancel: CancellationToken,
) -> Result<(String, usize)> {
    const MAX_MANIFEST_BYTES: u64 = 8 * 1024 * 1024;
    if cancel.is_cancelled() {
        bail!("cancelled");
    }
    let is_new_instance = draft.id.is_empty();
    if let Some(tid) = task_id {
        shared.set_download_task_stage(tid, "Reading CurseForge manifest");
    }
    let archive_path = archive.to_path_buf();
    let layout = shared.layout.clone();
    let (instance_id, overrides_prefix, mod_refs) =
        tokio::task::spawn_blocking(move || -> Result<(String, String, Vec<(u64, u64)>)> {
            let file = std::fs::File::open(&archive_path)
                .context("cannot open downloaded modpack ZIP")?;
            let mut zip = zip::ZipArchive::new(file).context("invalid modpack ZIP archive")?;
            let manifest: serde_json::Value = {
                let mut entry = zip
                    .by_name("manifest.json")
                    .context("CurseForge modpack archive has no manifest.json")?;
                let mut buf = Vec::with_capacity(entry.size().min(MAX_MANIFEST_BYTES) as usize);
                (&mut entry)
                    .take(MAX_MANIFEST_BYTES + 1)
                    .read_to_end(&mut buf)?;
                if buf.len() as u64 > MAX_MANIFEST_BYTES {
                    bail!("CurseForge manifest.json exceeds the 8 MiB limit");
                }
                serde_json::from_slice(&buf).context("invalid modpack manifest.json")?
            };
            if draft.id.is_empty()
                && let Some(name) = manifest
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
            {
                draft.name = name.trim().to_owned();
            }
            if let Some(mc_ver) = manifest
                .get("minecraft")
                .and_then(|m| m.get("version"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                draft.version = mc_ver.trim().to_owned();
            }
            if draft.version.trim().is_empty() {
                bail!("CurseForge modpack manifest does not specify a Minecraft version");
            }
            if let Some(loaders) = manifest
                .get("minecraft")
                .and_then(|m| m.get("modLoaders"))
                .and_then(|v| v.as_array())
            {
                let primary = loaders
                    .iter()
                    .find(|l| l.get("primary").and_then(|v| v.as_bool()).unwrap_or(false))
                    .or_else(|| loaders.first());
                if let Some(id) = primary.and_then(|l| l.get("id")).and_then(|v| v.as_str()) {
                    if let Some(ver) = id.strip_prefix("fabric-") {
                        draft.loader = Loader::Fabric {
                            version: ver.to_owned(),
                        };
                    } else if let Some(ver) = id.strip_prefix("neoforge-") {
                        draft.loader = Loader::NeoForge {
                            version: ver.to_owned(),
                        };
                    } else if let Some(ver) = id.strip_prefix("forge-") {
                        draft.loader = Loader::Forge {
                            version: ver.to_owned(),
                        };
                    } else if id.starts_with("quilt-") {
                        bail!("This modpack requires Quilt, which is not supported by this Blaze build yet.");
                    } else if !id.eq_ignore_ascii_case("vanilla") && !id.trim().is_empty() {
                        bail!("This modpack requires an unsupported mod loader: {id}");
                    }
                }
            }
            let overrides_prefix = manifest
                .get("overrides")
                .and_then(|v| v.as_str())
                .unwrap_or("overrides")
                .trim_matches('/')
                .to_owned();
            let mod_refs: Vec<(u64, u64)> = manifest
                .get("files")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            let pid = item.get("projectID")?.as_u64()?;
                            let fid = item.get("fileID")?.as_u64()?;
                            Some((pid, fid))
                        })
                        .collect()
                })
                .unwrap_or_default();

            let saved = crate::instance::save(&layout, draft)?;
            Ok((saved.id, overrides_prefix, mod_refs))
        })
        .await??;

    let instance_dir = shared.layout.instance(&instance_id);
    let outcome = async {
        let mut downloaded = 0usize;
        let mut cached_hits = 0usize;
        let mut failed_entries: Vec<(u64, u64, String)> = Vec::with_capacity(mod_refs.len());
        let mods_cache = shared.layout.store().join("mods-cache");

        if !mod_refs.is_empty() {
            if let Some(tid) = task_id {
                shared.set_download_task_stage(tid, "Resolving mod files metadata");
            }
            let proxy = crate::catalog::CURSEFORGE_PROXY_API.trim_end_matches('/');
            let concurrency = shared.settings.lock().unwrap().concurrency.clamp(4, 8);
            let file_ids: Vec<u64> = mod_refs.iter().map(|(_, fid)| *fid).collect();
            let resolved_meta =
                resolve_curseforge_files_metadata(shared.client.inner(), proxy, &file_ids, &cancel).await;

            if let Some(tid) = task_id {
                shared.set_download_task_stage(tid, "Downloading modpack files");
            }

            let mut to_download: Vec<CurseforgeDownload> = Vec::with_capacity(mod_refs.len());
            for (pid, fid) in mod_refs {
                let meta = resolved_meta.get(&fid);
                // `isAvailable: false` is sometimes stale in CurseForge batch
                // metadata, so such files still get one direct download attempt.
                let available = meta.map(|m| m.available).unwrap_or(true);
                let subdir = meta.map(|m| m.class_subdir).unwrap_or("mods");
                let has_known_name = meta.and_then(|m| m.file_name.as_deref()).is_some();
                let file_name = meta
                    .and_then(|m| m.file_name.clone())
                    .unwrap_or_else(|| format!("cf-{pid}-{fid}.jar"));
                let orig_dest = instance_dir.join(subdir).join(&file_name);
                let sha1 = meta.and_then(|m| m.sha1.clone());
                let size = meta.and_then(|m| m.size);
                let url = format!("{proxy}/mods/{pid}/files/{fid}/download");
                to_download.push(CurseforgeDownload {
                    pid,
                    fid,
                    url,
                    orig_dest,
                    sha1,
                    size,
                    resolve_name: !has_known_name,
                    available,
                });
            }

            // Check local content-addressed mods-cache off the async runtime.
            let total_downloads = to_download.len();
            progress
                .files_total
                .store(total_downloads as u64, Ordering::Relaxed);
            progress.files_done.store(0, Ordering::Relaxed);
            progress.bytes_total.store(0, Ordering::Relaxed);
            progress.bytes_done.store(0, Ordering::Relaxed);
            let cache_root_check = mods_cache.clone();
            let progress_for_cache = progress.clone();
            let (remaining, hits) = tokio::task::spawn_blocking(move || {
                let mut remaining = Vec::with_capacity(to_download.len());
                let mut hits = 0usize;
                for entry in to_download {
                    if let Some(sha1) = entry.sha1.as_deref()
                        && sha1.len() >= 2
                    {
                        let cache_path = cache_root_check.join(&sha1[..2]).join(sha1);
                        if cache_path.is_file()
                            && stl_fetch::sha1_file(&cache_path)
                                .is_ok_and(|actual| actual.eq_ignore_ascii_case(sha1))
                        {
                            if let Some(parent) = entry.orig_dest.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            if std::fs::hard_link(&cache_path, &entry.orig_dest).is_ok()
                                || std::fs::copy(&cache_path, &entry.orig_dest).is_ok()
                            {
                                hits += 1;
                                progress_for_cache
                                    .files_done
                                    .fetch_add(1, Ordering::Relaxed);
                                continue;
                            }
                        }
                    }
                    remaining.push(entry);
                }
                (remaining, hits)
            })
            .await?;
            cached_hits = hits;

            let known_bytes: u64 = remaining.iter().filter_map(|entry| entry.size).sum();
            progress.files_total.store(
                (cached_hits + remaining.len()) as u64,
                Ordering::Relaxed,
            );
            progress.files_done.store(cached_hits as u64, Ordering::Relaxed);
            progress.bytes_total.store(known_bytes, Ordering::Relaxed);
            progress.bytes_done.store(0, Ordering::Relaxed);

            let results: Vec<(CurseforgeDownload, std::result::Result<(PathBuf, String), String>)> =
                futures_util::stream::iter(remaining)
                    .map(|job| {
                        let client = shared.client.clone();
                        let progress = progress.clone();
                        let cancel = cancel.clone();
                        async move {
                            let max_attempts = if job.available { 4 } else { 0 };
                            let result = download_curseforge_file(
                                client.inner(),
                                &job,
                                &progress,
                                &cancel,
                                max_attempts,
                            )
                            .await;
                            (job, result)
                        }
                    })
                    .buffer_unordered(concurrency)
                    .collect()
                    .await;

            let result_count = results.len();
            let mut to_cache: Vec<(PathBuf, String)> = Vec::with_capacity(result_count);
            let mut failed_first: Vec<(CurseforgeDownload, String)> =
                Vec::with_capacity(result_count);
            for (job, result) in results {
                match result {
                    Ok((dest, hash)) => {
                        progress.files_done.fetch_add(1, Ordering::Relaxed);
                        downloaded += 1;
                        to_cache.push((dest, hash));
                    }
                    Err(err) => {
                        if job.available {
                            failed_first.push((job, err));
                        } else {
                            progress.files_done.fetch_add(1, Ordering::Relaxed);
                            failed_entries.push((job.pid, job.fid, err));
                        }
                    }
                }
            }

            if !failed_first.is_empty() && !cancel.is_cancelled() {
                // Retry failures once more after a short pause with reduced
                // concurrency. Transient proxy/CDN rate limits are the most
                // common reason for partially installed CurseForge modpacks.
                tokio::select! {
                    _ = cancel.cancelled() => {}
                    _ = tokio::time::sleep(std::time::Duration::from_millis(1_500)) => {}
                }
                let retry_concurrency = concurrency.min(2);
                let retries: Vec<(
                    CurseforgeDownload,
                    std::result::Result<(PathBuf, String), String>,
                    String,
                )> = futures_util::stream::iter(failed_first)
                    .map(|(job, first_err)| {
                        let client = shared.client.clone();
                        let progress = progress.clone();
                        let cancel = cancel.clone();
                        async move {
                            let result = if cancel.is_cancelled() {
                                Err(first_err.clone())
                            } else {
                                download_curseforge_file(
                                    client.inner(),
                                    &job,
                                    &progress,
                                    &cancel,
                                    6,
                                )
                                .await
                            };
                            (job, result, first_err)
                        }
                    })
                    .buffer_unordered(retry_concurrency)
                    .collect()
                    .await;
                for (job, result, first_err) in retries {
                    progress.files_done.fetch_add(1, Ordering::Relaxed);
                    match result {
                        Ok((dest, hash)) => {
                            downloaded += 1;
                            to_cache.push((dest, hash));
                        }
                        Err(err) => {
                            let message = if err == "download failed" { first_err } else { err };
                            failed_entries.push((job.pid, job.fid, message));
                        }
                    }
                }
            }
            if !to_cache.is_empty() {
                let cache_root_save = mods_cache.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    for (dest, sha1) in to_cache {
                        if sha1.len() >= 2 && dest.is_file() {
                            let cache_path = cache_root_save.join(&sha1[..2]).join(&sha1);
                            if !cache_path.is_file() {
                                if let Some(parent) = cache_path.parent() {
                                    let _ = std::fs::create_dir_all(parent);
                                }
                                let _ = std::fs::hard_link(&dest, &cache_path);
                            }
                        }
                    }
                })
                .await;
            }
        }

        if cancel.is_cancelled() {
            bail!("cancelled");
        }
        if downloaded == 0 && cached_hits == 0 && !failed_entries.is_empty() {
            let sample = failed_entries
                .first()
                .map(|(p, f, e)| format!("project {p} file {f}: {e}"))
                .unwrap_or_default();
            bail!(
                "Could not download any of the {} CurseForge modpack files ({sample})",
                failed_entries.len()
            );
        }

        if let Some(tid) = task_id {
            shared.set_download_task_stage(tid, "Applying modpack overrides");
        }
        let archive_for_extract = archive.to_path_buf();
        let instance_dir_for_extract = instance_dir.clone();
        let extracted = tokio::task::spawn_blocking(move || -> Result<usize> {
            let prefix = format!("{overrides_prefix}/");
            extract_zip_overrides_with_limit(
                &archive_for_extract,
                &instance_dir_for_extract,
                &[prefix.as_str()],
                1024 * 1024 * 1024,
            )
        })
        .await??;

        if !failed_entries.is_empty() {
            let mut report = String::from(
                "Some CurseForge modpack files could not be downloaded automatically:\n\n",
            );
            for (pid, fid, err) in &failed_entries {
                let line = format!("- projectID={pid} fileID={fid}: {err}");
                shared
                    .logger
                    .log(&format!("curseforge modpack {instance_id}: {line}"));
                report.push_str(&line);
                report.push('\n');
            }
            let _ = tokio::fs::write(instance_dir.join("missing-mods.txt"), report).await;
            shared.emit(Event::Warning(format!(
                "CurseForge modpack installed, but {} file(s) could not be downloaded (see missing-mods.txt).",
                failed_entries.len()
            )));
        }

        Ok::<usize, anyhow::Error>(extracted + downloaded + cached_hits)
    }
    .await;

    match outcome {
        Ok(count) => Ok((instance_id, count)),
        Err(error) => {
            if is_new_instance {
                let _ = crate::instance::delete(&shared.layout, &instance_id);
            }
            Err(error)
        }
    }
}

pub(super) fn install_mrpack(shared: Arc<Shared>, archive: PathBuf, instance: Instance) {
    let cancel = CancellationToken::new();
    let display_name = if instance.name.trim().is_empty() {
        "modpack".to_owned()
    } else {
        instance.name.clone()
    };
    {
        let mut job = shared.job.lock().unwrap();
        let game = shared.game.lock().unwrap();
        if job.is_some() || game.is_some() {
            drop((job, game));
            shared.emit(Event::Error(
                "Stop the current task or game before importing a modpack.".into(),
            ));
            return;
        }
        *job = Some((display_name.clone(), cancel.clone()));
    }
    let progress = Arc::new(Progress::default());
    *shared.progress.lock().unwrap() = progress.clone();
    let task_id =
        shared.begin_download_task(format!("Installing modpack · {}", display_name), progress);
    shared.emit(Event::JobStarted {
        instance: display_name.clone(),
        kind: JobKind::ModpackInstall,
    });

    tokio::spawn(async move {
        let progress = shared.progress.lock().unwrap().clone();
        let result =
            install_mrpack_files(&shared, &archive, instance, progress, None, cancel.clone()).await;
        *shared.job.lock().unwrap() = None;
        shared.finish_download_task(task_id);
        match result {
            Ok((instance_id, count)) => {
                shared.send_instances();
                shared.emit(Event::InstanceSaved(instance_id));
                shared.emit(Event::JobFinished(Ok(count)));
            }
            Err(error) => {
                let message = if cancel.is_cancelled() {
                    "Cancelled.".to_owned()
                } else {
                    format!("{error:#}")
                };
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
    progress: Arc<Progress>,
    task_id: Option<u64>,
    cancel: CancellationToken,
) -> Result<(String, usize)> {
    if cancel.is_cancelled() {
        bail!("cancelled");
    }
    let is_new_instance = draft.id.is_empty();
    let archive_for_read = archive.to_path_buf();
    let manifest =
        tokio::task::spawn_blocking(move || read_mrpack_manifest(&archive_for_read)).await??;
    let instance = mrpack_instance(&manifest, draft)?;
    let saved = crate::instance::save(&shared.layout, instance)?;
    let instance_id = saved.id.clone();
    let instance_dir = shared.layout.instance(&instance_id);

    let result = async {
        shared.emit(Event::JobStage("Downloading modpack files"));
        shared.emit(Event::JobLog(format!("Preparing {}", saved.name)));
        let all_items = mrpack_download_items(&manifest, &instance_dir)?;
        let mods_cache = shared.layout.store().join("mods-cache");
        let cache_root_check = mods_cache.clone();
        let (items_to_download, cached_pairs, cached_hits) =
            tokio::task::spawn_blocking(move || {
                let mut items_to_download = Vec::with_capacity(all_items.len());
                let mut cached_pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
                let mut cached_hits = 0usize;
                for item in all_items {
                    if let Some(sha1) = item.sha1.as_deref()
                        && sha1.len() >= 2
                    {
                        let cache_path = cache_root_check.join(&sha1[..2]).join(sha1);
                        if cache_path.is_file()
                            && stl_fetch::sha1_file(&cache_path)
                                .is_ok_and(|actual| actual.eq_ignore_ascii_case(sha1))
                        {
                            if let Some(parent) = item.dest.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            if std::fs::hard_link(&cache_path, &item.dest).is_ok()
                                || std::fs::copy(&cache_path, &item.dest).is_ok()
                            {
                                cached_hits += 1;
                                continue;
                            }
                        }
                        cached_pairs.push((item.dest.clone(), cache_path));
                    }
                    items_to_download.push(item);
                }
                (items_to_download, cached_pairs, cached_hits)
            })
            .await?;
        let downloader = Downloader {
            client: shared.client.clone(),
            concurrency: shared.settings.lock().unwrap().concurrency,
        };
        let downloaded = downloader.ensure(
            items_to_download,
            shared.index.clone(),
            false,
            progress,
            cancel.clone(),
        ).await?;
        let index_to_save = shared.index.clone();
        let _ = tokio::task::spawn_blocking(move || {
            for (dest, cache_path) in cached_pairs {
                if dest.is_file() && !cache_path.is_file() {
                    if let Some(parent) = cache_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::hard_link(&dest, &cache_path);
                }
            }
            let _ = index_to_save.save();
        })
        .await;
        if cancel.is_cancelled() { bail!("cancelled"); }
        if let Some(tid) = task_id {
            shared.set_download_task_stage(tid, "Applying modpack overrides");
        }
        shared.emit(Event::JobStage("Applying modpack overrides"));
        let archive_for_extract = archive.to_path_buf();
        let instance_dir_for_extract = instance_dir.clone();
        let (extracted, icon_path) = tokio::task::spawn_blocking(move || -> Result<(usize, Option<PathBuf>)> {
            let extracted = extract_mrpack_overrides(&archive_for_extract, &instance_dir_for_extract)?;
            let icon = extract_mrpack_icon(&archive_for_extract, &instance_dir_for_extract)?;
            Ok((extracted, icon))
        }).await??;
        if let Some(icon_path) = icon_path
            && let Ok(mut inst) = crate::instance::load(&shared.layout, &instance_id)
        {
            inst.icon_path = Some(icon_path);
            let _ = crate::instance::save(&shared.layout, inst);
        }
        shared.emit(Event::JobLog(format!("Downloaded {downloaded} files ({cached_hits} from cache) and applied {extracted} override files")));
        Ok::<usize, anyhow::Error>(downloaded + cached_hits + extracted)
    }.await;

    match result {
        Ok(count) => Ok((instance_id, count)),
        Err(error) => {
            if is_new_instance {
                let _ = crate::instance::delete(&shared.layout, &instance_id);
            }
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
        for reserved in [
            "overrides/instance.json",
            "client-overrides/INSTANCE.JSON",
            "overrides/.blaze-foo",
        ] {
            let zip_path = tmp.path().join("pack.mrpack");
            let dest = tmp.path().join("inst");
            std::fs::create_dir_all(&dest).expect("mkdir");
            write_zip(&zip_path, &[(reserved, b"{}", None)]);
            assert!(
                extract_mrpack_overrides(&zip_path, &dest).is_err(),
                "{reserved}"
            );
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
        write_zip(
            &zip_path,
            &[("overrides/config/a.txt", b"0123456789abcdef", None)],
        );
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

    #[test]
    fn parses_expected_server_jar_and_imported_version() {
        let sample = "Imported client 26.3 from /home/u/.local/share/blaze/horizon/mc\nerror: /home/u/.local/share/blaze/horizon/mc/versions/26.4.1/server.jar is not the pinned file: expected sha1 33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c, got 20079a472e74225dc17f924ae69eb7710b372f58";
        assert_eq!(
            parse_imported_horizon_client_version(sample).as_deref(),
            Some("26.3")
        );
        assert_eq!(
            parse_expected_server_jar_sha1(sample).as_deref(),
            Some("33680f5f2ac32864d6d7cf5e56a705fdb3e05f4c")
        );
    }

    #[test]
    fn parses_missing_horizon_server_version() {
        let sample = "error: No 26.3 server jar. Horizon does not download the game: download the 26.3 server jar yourself.";
        assert_eq!(
            parse_missing_horizon_server_version(sample).as_deref(),
            Some("26.3")
        );
        assert!(parse_missing_horizon_server_version("other error").is_none());
    }

    #[test]
    fn selects_horizon_nightly_assets_per_platform() {
        let assets = serde_json::json!([
            {"name": "horizon-server-linux-x86_64.tar.gz", "browser_download_url": "https://example.invalid/server", "size": 1},
            {"name": "horizon-linux-musl-x86_64.tar.gz", "browser_download_url": "https://example.invalid/musl", "size": 2},
            {"name": "horizon-linux-x86_64.tar.gz", "browser_download_url": "https://example.invalid/linux", "size": 3},
            {"name": "horizon-windows-x64.zip", "browser_download_url": "https://example.invalid/win", "size": 4},
            {"name": "horizon-windows-arm64.zip", "browser_download_url": "https://example.invalid/winarm", "size": 5},
            {"name": "horizon-macos-arm64.zip", "browser_download_url": "https://example.invalid/macarm", "size": 6},
            {"name": "horizon-macos-x64.zip", "browser_download_url": "https://example.invalid/mac", "size": 7},
            {"name": "horizon-source.tar.gz", "browser_download_url": "https://example.invalid/source", "size": 8}
        ]);
        let assets = assets.as_array().unwrap();
        let linux = select_horizon_asset(assets, stl_meta::Platform::LINUX).unwrap();
        assert_eq!(linux.name, "horizon-linux-x86_64.tar.gz");
        let mac_arm = select_horizon_asset(
            assets,
            stl_meta::Platform {
                os: "osx",
                arch: "aarch64",
            },
        )
        .unwrap();
        assert_eq!(mac_arm.name, "horizon-macos-arm64.zip");
        let win_arm = select_horizon_asset(assets, stl_meta::Platform::WINDOWS_ARM64).unwrap();
        assert_eq!(win_arm.name, "horizon-windows-arm64.zip");
        let win = select_horizon_asset(assets, stl_meta::Platform::WINDOWS).unwrap();
        assert_eq!(win.name, "horizon-windows-x64.zip");
    }

    #[test]
    fn parses_horizon_pinned_manifest_hint() {
        let sample = "error: /home/u/.local/share/blaze/horizon/mc/versions/26.3/26.3.json is not a 26.3 version file Horizon knows (sha1 8a56e7): Prepare from the Horizon launcher, or save https://piston-meta.mojang.com/v1/packages/11f1aefe473eefba0af62e3286c33b692807b2eb/26.3.json as /home/u/.local/share/blaze/horizon/horizon-linux-x86_64/.local/minecraft/26.3/manifest.json and prepare again.";
        let (url, dest) = parse_horizon_pinned_manifest_hint(sample).expect("should parse");
        assert_eq!(
            url,
            "https://piston-meta.mojang.com/v1/packages/11f1aefe473eefba0af62e3286c33b692807b2eb/26.3.json"
        );
        assert_eq!(
            dest,
            PathBuf::from(
                "/home/u/.local/share/blaze/horizon/horizon-linux-x86_64/.local/minecraft/26.3/manifest.json"
            )
        );
        assert!(parse_horizon_pinned_manifest_hint("unrelated error").is_none());
    }

    #[test]
    fn parses_missing_minecraft_version_from_horizon_prepare() {
        let sample = "error: Missing /home/sh4dowfox4/.minecraft/versions/26.3/26.3.json. Horizon does not download the game.";
        assert_eq!(
            parse_missing_horizon_version(sample).as_deref(),
            Some("26.3")
        );
        let win_sample =
            r"error: Missing C:\Users\u\AppData\Roaming\.minecraft\versions\26.4.1\26.4.1.json.";
        assert_eq!(
            parse_missing_horizon_version(win_sample).as_deref(),
            Some("26.4.1")
        );
        assert_eq!(parse_missing_horizon_version("some other error"), None);
    }

    #[test]
    fn curseforge_retry_after_uses_proxy_window() {
        let mut headers = reqwest::header::HeaderMap::new();
        assert!(parse_curseforge_retry_after(&headers).is_none());
        headers.insert(reqwest::header::RETRY_AFTER, "45".parse().unwrap());
        assert_eq!(
            parse_curseforge_retry_after(&headers),
            Some(std::time::Duration::from_secs(45))
        );
        headers.insert(reqwest::header::RETRY_AFTER, "600".parse().unwrap());
        assert_eq!(
            parse_curseforge_retry_after(&headers),
            Some(std::time::Duration::from_secs(60))
        );
    }

    #[test]
    fn curseforge_batch_metadata_maps_resource_packs_and_hashes() {
        let mut resolved = HashMap::new();
        let entry = serde_json::json!({
            "id": 55,
            "fileName": "pack.zip",
            "fileLength": 1234,
            "isAvailable": true,
            "classId": 12,
            "hashes": [{"algo": 1, "value": "0123456789abcdef0123456789abcdef01234567"}]
        });
        read_curseforge_file_meta(&entry, &mut resolved);
        let meta = resolved.get(&55).expect("metadata");
        assert_eq!(meta.class_subdir, "resourcepacks");
        assert_eq!(meta.file_name.as_deref(), Some("pack.zip"));
        assert_eq!(meta.size, Some(1234));
        assert_eq!(
            meta.sha1.as_deref(),
            Some("0123456789abcdef0123456789abcdef01234567")
        );
    }
}
