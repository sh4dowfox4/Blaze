//! Long-running work: version lists, install, repair and the game itself.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use stl_fetch::{Downloader, Progress};
use tokio_util::sync::CancellationToken;

use super::{Event, JobKind, Shared};
use crate::instance::{Instance, Loader, LoaderKind};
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
        plan = shared.planner.plan(&instance, false) => plan?,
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
    *shared.progress.lock().unwrap() = Arc::new(Progress::default());
    shared.emit(Event::JobStarted {
        instance: id.clone(),
        kind,
    });

    tokio::spawn(async move {
        let result = run(&shared, &id, kind, nickname, cancel.clone()).await;
        *shared.job.lock().unwrap() = None;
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
    let plan = tokio::select! {
        _ = cancel.cancelled() => bail!("cancelled"),
        plan = shared.planner.plan(&instance, repair) => plan?,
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
        let sink = move |line: &str| {
            log.lock().unwrap().push(line.to_string().clone());
            global_log.lock().unwrap().push(line.to_string());
            notify();
        };
        let result = stl_java::run(spec, sink, stop).await;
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
