//! The boundary between the interface and the core: a background tokio runtime
//! that receives [`Command`]s and reports [`Event`]s.

mod accounts;
mod jobs;
mod messages;

use std::sync::{Arc, Mutex, mpsc as std_mpsc};

use anyhow::Result;
use stl_auth::Auth;
use stl_fetch::{FileIndex, HttpClient, Progress};
use stl_meta::MetaCache;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use messages::{Command, Event, JobKind, LogBuffer};

use crate::config::{Config, SETTINGS_SCHEMA, Settings};
use crate::layout::Layout;
use crate::logger::Logger;
use crate::planner::Planner;

/// Asks the interface to repaint soon. Called from background threads.
type Notify = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    layout: Layout,
    planner: Planner,
    client: HttpClient,
    index: Arc<FileIndex>,
    logger: Logger,
    events: std_mpsc::Sender<Event>,
    notify: Notify,
    auth: tokio::sync::Mutex<Auth>,
    settings: Mutex<Settings>,
    log: Arc<Mutex<LogBuffer>>,
    instance_logs: Mutex<std::collections::HashMap<String, Arc<Mutex<LogBuffer>>>>,
    progress: Mutex<Arc<Progress>>,
    season_content_progress: Mutex<Arc<Progress>>,
    /// The running download or repair, with the instance it works on.
    job: Mutex<Option<(String, CancellationToken)>>,
    game: Mutex<Option<(String, CancellationToken)>>,
    sign_in: Mutex<Option<CancellationToken>>,
}

impl Shared {
    fn emit(&self, event: Event) {
        let _ = self.events.send(event);
        (self.notify)();
    }

    fn fail(&self, error: anyhow::Error) {
        let message = format!("{error:#}");
        self.logger.log(&message);
        self.emit(Event::Error(message));
    }

    fn send_instances(&self) {
        self.emit(Event::Instances(crate::instance::list(&self.layout)));
    }
}

/// Handle held by the interface. None of its methods block on I/O.
pub struct Core {
    commands: mpsc::UnboundedSender<Command>,
    events: std_mpsc::Receiver<Event>,
    shared: Arc<Shared>,
}

impl Core {
    pub fn start(config: Config, notify: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let layout = Layout::new(config.data_dir);
        let client = HttpClient::new(config.allow_http)?;
        let (commands, receiver) = mpsc::unbounded_channel();
        let (sender, events) = std_mpsc::channel();
        let settings = Settings::default();
        let auth = Auth::new(
            client.inner().clone(),
            config.auth,
            config.tokens,
        );
        let shared = Arc::new(Shared {
            planner: Planner {
                layout: layout.clone(),
                cache: MetaCache {
                    client: client.clone(),
                    dir: layout.meta(),
                },
                endpoints: config.endpoints,
                platform: config.platform,
            },
            client,
            index: Arc::new(FileIndex::new(layout.root())),
            logger: Logger::open(&layout.logs()),
            events: sender,
            notify: Arc::new(notify),
            auth: tokio::sync::Mutex::new(auth),
            settings: Mutex::new(settings),
            log: Arc::default(),
            instance_logs: Mutex::default(),
            progress: Mutex::default(),
            season_content_progress: Mutex::default(),
            job: Mutex::default(),
            game: Mutex::default(),
            sign_in: Mutex::default(),
            layout,
        });
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("core".into())
            .spawn(move || runtime.block_on(serve(worker, receiver)))?;
        Ok(Self {
            commands,
            events,
            shared,
        })
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn wait_event(&self, timeout: std::time::Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }

    pub fn log(&self) -> Arc<Mutex<LogBuffer>> {
        self.shared.log.clone()
    }

    pub fn log_for(&self, instance: &str) -> Arc<Mutex<LogBuffer>> {
        self.shared
            .instance_logs
            .lock()
            .unwrap()
            .entry(instance.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(LogBuffer::default())))
            .clone()
    }

    /// Counters of the current or most recent job.
    pub fn progress(&self) -> Arc<Progress> {
        self.shared.progress.lock().unwrap().clone()
    }

    /// Download counters for the current server-season archives.
    pub fn season_content_progress(&self) -> Arc<Progress> {
        self.shared.season_content_progress.lock().unwrap().clone()
    }

    pub fn instance_folder(&self, id: &str) -> std::path::PathBuf {
        self.shared.layout.instance(id)
    }

    pub fn instances_directory(&self) -> std::path::PathBuf {
        self.shared.layout.instances()
    }

    pub fn java_directory(&self) -> std::path::PathBuf {
        self.shared.layout.java()
    }
}

/// Loads local state off the interface thread, then handles commands.
async fn serve(shared: Arc<Shared>, mut commands: mpsc::UnboundedReceiver<Command>) {
    shared.index.load();
    if let Ok(mut saved) = stl_fetch::read_json::<Settings>(&shared.layout.settings())
        && saved.schema == SETTINGS_SCHEMA
    {
        if !saved.instances_directory.trim().is_empty() {
            match shared.layout.use_instances_directory(std::path::Path::new(&saved.instances_directory)) {
                Ok(path) => saved.instances_directory = path.display().to_string(),
                Err(error) => {
                    shared.logger.log(&format!("Cannot restore custom instances directory: {error:#}"));
                    saved.instances_directory.clear();
                }
            }
        }
        *shared.settings.lock().unwrap() = saved;
    }
    let settings = shared.settings.lock().unwrap().clone();
    shared.emit(Event::Settings(settings));
    shared.send_instances();
    tokio::spawn(accounts::restore(shared.clone()));

    while let Some(command) = commands.recv().await {
        handle(&shared, command).await;
    }
    // The interface has closed: stop work and leave the game running.
    if let Some((_, token)) = shared.job.lock().unwrap().take() {
        token.cancel();
    }
}

fn refresh_instance_files(shared: &Shared, instance: String) {
    match crate::instance::files(&shared.layout, &instance) {
        Ok(files) => shared.emit(Event::InstanceFiles { instance, files }),
        Err(error) => shared.fail(error),
    }
}

async fn handle(shared: &Arc<Shared>, command: Command) {
    match command {
        Command::SignIn => accounts::sign_in(shared.clone()),
        Command::CancelSignIn => accounts::cancel(shared),
        Command::SignOut => accounts::sign_out(shared).await,
        Command::LoadVersions => jobs::load_versions(shared.clone()),
        Command::SearchCatalog { request_id, request } => {
            let shared = shared.clone();
            tokio::spawn(async move {
                match crate::catalog::search(&shared.client, &request).await {
                    Ok(result) => shared.emit(Event::CatalogSearchResults {
                        request_id,
                        results: result.projects,
                        total_hits: result.total_hits,
                    }),
                    Err(error) => shared.emit(Event::CatalogSearchFailed {
                        request_id,
                        error: format!("{error:#}"),
                    }),
                }
            });
        }
        Command::LoadCatalogDetails(request) => {
            let shared = shared.clone();
            tokio::spawn(async move {
                let request_key = request.request_key.clone();
                match crate::catalog::details(&shared.client, &request).await {
                    Ok(details) => shared.emit(Event::CatalogDetailsLoaded {
                        request_key,
                        details,
                    }),
                    Err(error) => shared.emit(Event::CatalogDetailsFailed {
                        request_key,
                        error: format!("{error:#}"),
                    }),
                }
            });
        }
        Command::LoadCatalogVersions(request) => {
            let shared = shared.clone();
            tokio::spawn(async move {
                let request_key = request.request_key.clone();
                match crate::catalog::versions(&shared.client, &request).await {
                    Ok(versions) => shared.emit(Event::CatalogVersionsLoaded {
                        request_key,
                        versions,
                    }),
                    Err(error) => shared.emit(Event::CatalogVersionsFailed {
                        request_key,
                        error: format!("{error:#}"),
                    }),
                }
            });
        }
        Command::InstallCatalogAuto { request_id, instance, request } => {
            let shared = shared.clone();
            tokio::spawn(async move {
                let project_title = request.project_title.clone();
                shared.emit(Event::CatalogInstallStarted {
                    request_id,
                    instance: instance.clone(),
                    project_title: project_title.clone(),
                });
                let result = crate::catalog::install_latest_for_instance(
                    &shared.layout,
                    shared.index.clone(),
                    shared.client.clone(),
                    instance.clone(),
                    request,
                )
                .await
                .map_err(|error| format!("{error:#}"));
                if result.is_ok() {
                    refresh_instance_files(&shared, instance.clone());
                }
                shared.emit(Event::CatalogInstallFinished {
                    request_id,
                    instance,
                    project_title,
                    result,
                });
            });
        }
        Command::InstallCatalogVersion { request_id, instance, request } => {
            let shared = shared.clone();
            tokio::spawn(async move {
                let project_title = request.project_title.clone();
                shared.emit(Event::CatalogInstallStarted {
                    request_id,
                    instance: instance.clone(),
                    project_title: project_title.clone(),
                });
                let result = crate::catalog::install_for_instance(
                    &shared.layout,
                    shared.index.clone(),
                    shared.client.clone(),
                    instance.clone(),
                    request,
                )
                .await
                .map_err(|error| format!("{error:#}"));
                if result.is_ok() {
                    refresh_instance_files(&shared, instance.clone());
                }
                shared.emit(Event::CatalogInstallFinished {
                    request_id,
                    instance,
                    project_title,
                    result,
                });
            });
        }
        Command::LoadLoaders {
            game_version,
            loader,
        } => jobs::load_loaders(shared.clone(), game_version, loader),
        Command::SaveSettings(mut settings) => {
            settings.schema = SETTINGS_SCHEMA;
            settings.concurrency = settings.concurrency.clamp(4, 64);
            let requested = if settings.instances_directory.trim().is_empty() {
                shared.layout.root.join("instances")
            } else {
                std::path::PathBuf::from(settings.instances_directory.trim())
            };
            match shared.layout.change_instances_directory(&requested) {
                Ok(path) => settings.instances_directory = path.display().to_string(),
                Err(error) => {
                    shared.fail(error);
                    return;
                }
            }
            match stl_fetch::write_json(&shared.layout.settings(), &settings) {
                Ok(()) => {
                    *shared.settings.lock().unwrap() = settings.clone();
                    shared.emit(Event::Settings(settings));
                    shared.send_instances();
                }
                Err(e) => shared.fail(e),
            }
        }
        Command::LoadSeasonManifest(url) => jobs::load_season_manifest(shared.clone(), url),
        Command::InstallSeason(manifest) => jobs::install_season(shared.clone(), manifest),
        Command::ImportExternalInstances(imports) => {
            jobs::import_external_instances(shared.clone(), imports);
        }
        Command::InstallMrpack { archive, instance } => {
            jobs::install_mrpack(shared.clone(), archive, instance);
        }
        Command::SaveInstance(instance) => match crate::instance::save(&shared.layout, instance) {
            Ok(saved) => {
                shared.send_instances();
                shared.emit(Event::InstanceSaved(saved.id));
            }
            Err(e) => shared.fail(e),
        },
        Command::DeleteInstance(id) => jobs::delete(shared, &id),
        Command::RefreshInstanceFiles(id) => {
            match crate::instance::files(&shared.layout, &id) {
                Ok(files) => shared.emit(Event::InstanceFiles { instance: id, files }),
                Err(e) => shared.fail(e),
            }
        }
        Command::ToggleInstanceFile { instance, file } => {
            match crate::instance::toggle_file(&shared.layout, &instance, &file) {
                Ok(()) => match crate::instance::files(&shared.layout, &instance) {
                    Ok(files) => shared.emit(Event::InstanceFiles { instance, files }),
                    Err(e) => shared.fail(e),
                },
                Err(e) => shared.fail(e),
            }
        }
        Command::DeleteInstanceFile { instance, file } => {
            match crate::instance::delete_file(&shared.layout, &instance, &file) {
                Ok(()) => match crate::instance::files(&shared.layout, &instance) {
                    Ok(files) => shared.emit(Event::InstanceFiles { instance, files }),
                    Err(e) => shared.fail(e),
                },
                Err(e) => shared.fail(e),
            }
        }
        Command::SetInstanceFilesEnabled {
            instance,
            files,
            enabled,
        } => {
            match crate::instance::set_files_enabled(&shared.layout, &instance, &files, enabled) {
                Ok(()) => refresh_instance_files(shared, instance),
                Err(error) => {
                    shared.fail(error);
                    refresh_instance_files(shared, instance);
                }
            }
        }
        Command::DeleteInstanceFiles { instance, files } => {
            match crate::instance::delete_files(&shared.layout, &instance, &files) {
                Ok(()) => refresh_instance_files(shared, instance),
                Err(error) => {
                    shared.fail(error);
                    refresh_instance_files(shared, instance);
                }
            }
        }
        Command::AddPlaytime { instance, seconds } => {
            if let Err(error) = crate::instance::add_playtime(&shared.layout, &instance, seconds) {
                shared.fail(error);
            } else {
                shared.send_instances();
            }
        }
        Command::Play(id) => jobs::start(shared.clone(), id, JobKind::Play, None),
        #[cfg(feature = "test-launch")]
        Command::PlayDemo { instance, nickname } => {
            jobs::start(shared.clone(), instance, JobKind::PlayDemo, Some(nickname));
        }
        Command::Repair(id) => jobs::start(shared.clone(), id, JobKind::Repair, None),
        Command::CancelJob => {
            if let Some((_, token)) = shared.job.lock().unwrap().as_ref() {
                token.cancel();
            }
        }
        Command::StopGame => {
            if let Some((_, token)) = shared.game.lock().unwrap().as_ref() {
                token.cancel();
            }
        }
    }
}
