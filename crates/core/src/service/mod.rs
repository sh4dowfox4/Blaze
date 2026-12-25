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
}

/// Loads local state off the interface thread, then handles commands.
async fn serve(shared: Arc<Shared>, mut commands: mpsc::UnboundedReceiver<Command>) {
    shared.index.load();
    if let Ok(saved) = stl_fetch::read_json::<Settings>(&shared.layout.settings())
        && saved.schema == SETTINGS_SCHEMA
    {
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

async fn handle(shared: &Arc<Shared>, command: Command) {
    match command {
        Command::SignIn => accounts::sign_in(shared.clone()),
        Command::CancelSignIn => accounts::cancel(shared),
        Command::SignOut => accounts::sign_out(shared).await,
        Command::LoadVersions => jobs::load_versions(shared.clone()),
        Command::LoadLoaders {
            game_version,
            loader,
        } => jobs::load_loaders(shared.clone(), game_version, loader),
        Command::SaveSettings(mut settings) => {
            settings.schema = SETTINGS_SCHEMA;
            settings.concurrency = settings.concurrency.clamp(4, 64);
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
