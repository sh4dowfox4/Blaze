//! Long-running work: version lists, install, repair and the game itself.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use stl_fetch::{Downloader, Progress};
use tokio_util::sync::CancellationToken;

use super::{Event, JobKind, Shared};
use crate::player::Player;
use crate::instance::LoaderKind;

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