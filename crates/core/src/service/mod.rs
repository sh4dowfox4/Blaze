//! The boundary between the interface and the core: a background tokio runtime
//! that receives [`Command`]s and reports [`Event`]s.

mod accounts;
mod jobs;
mod messages;

use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::sync::atomic::{AtomicU64, Ordering};
use std::collections::HashMap;

use anyhow::Result;
use futures_util::StreamExt;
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
    update_progress: Mutex<Arc<Progress>>,
    download_tasks: Mutex<HashMap<u64, (DownloadTaskInfo, Option<CancellationToken>)>>,
    next_download_task_id: AtomicU64,
    /// The running download or repair, with the instance it works on.
    job: Mutex<Option<(String, CancellationToken)>>,
    game: Mutex<Option<(String, CancellationToken)>>,
    sign_in: Mutex<Option<CancellationToken>>,
    files_refresh: Mutex<Option<CancellationToken>>,
}

#[derive(Clone)]
pub struct DownloadTaskInfo {
    pub id: u64,
    pub title: String,
    pub stage: Option<String>,
    pub progress: Arc<Progress>,
    pub can_cancel: bool,
}

impl Shared {
    pub(super) fn begin_download_task(&self, title: String, progress: Arc<Progress>) -> u64 {
        self.begin_download_task_inner(title, progress, None)
    }

    pub(super) fn begin_cancellable_download_task(
        &self,
        title: String,
        progress: Arc<Progress>,
        cancel: CancellationToken,
    ) -> u64 {
        self.begin_download_task_inner(title, progress, Some(cancel))
    }

    fn begin_download_task_inner(
        &self,
        title: String,
        progress: Arc<Progress>,
        cancel: Option<CancellationToken>,
    ) -> u64 {
        let id = self.next_download_task_id.fetch_add(1, Ordering::Relaxed).max(1);
        self.logger.log(&format!("download task started: {title}"));
        let can_cancel = cancel.is_some();
        self.download_tasks.lock().unwrap().insert(
            id,
            (
                DownloadTaskInfo {
                    id,
                    title,
                    stage: None,
                    progress,
                    can_cancel,
                },
                cancel,
            ),
        );
        (self.notify)();
        id
    }

    pub(super) fn set_download_task_stage(&self, id: u64, stage: impl Into<String>) {
        if let Some((task, _)) = self.download_tasks.lock().unwrap().get_mut(&id) {
            task.stage = Some(stage.into());
        }
        (self.notify)();
    }

    pub(super) fn finish_download_task(&self, id: u64) {
        if let Some((task, _)) = self.download_tasks.lock().unwrap().remove(&id) {
            self.logger.log(&format!("download task ended: {}", task.title));
        }
        (self.notify)();
    }

    pub(super) fn cancel_download_task(&self, id: u64) {
        if let Some((_, Some(cancel))) = self.download_tasks.lock().unwrap().get(&id) {
            cancel.cancel();
        }
    }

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
            update_progress: Mutex::default(),
            download_tasks: Mutex::default(),
            next_download_task_id: AtomicU64::new(1),
            job: Mutex::default(),
            game: Mutex::default(),
            sign_in: Mutex::default(),
            files_refresh: Mutex::default(),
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

    /// Download counters for the active launcher self-update.
    pub fn update_progress(&self) -> Arc<Progress> {
        self.shared.update_progress.lock().unwrap().clone()
    }

    /// Active background downloads and their live counters, for the global progress panel.
    pub fn download_tasks(&self) -> Vec<DownloadTaskInfo> {
        let mut tasks = self
            .shared
            .download_tasks
            .lock()
            .unwrap()
            .values()
            .map(|(info, _)| info.clone())
            .collect::<Vec<_>>();
        tasks.sort_by_key(|task| task.id);
        tasks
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

    /// Lists Blaze-managed Java runtimes already downloaded into `<data_dir>/java/`.
    pub fn installed_java_runtimes(&self) -> Vec<(String, std::path::PathBuf)> {
        let java_dir = self.shared.layout.java();
        let Ok(entries) = std::fs::read_dir(&java_dir) else {
            return Vec::new();
        };
        let platform = self.shared.planner.platform;
        let mut runtimes = Vec::new();
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                continue;
            }
            let component = entry.file_name().to_string_lossy().into_owned();
            let exe = stl_java::java_executable(&java_dir, &component, platform);
            if exe.is_file() {
                runtimes.push((component, exe));
            }
        }
        runtimes.sort_by(|a, b| a.0.cmp(&b.0));
        runtimes
    }

    /// Removes a Blaze-managed Java runtime folder under `<data_dir>/java/`.
    pub fn delete_java_runtime(&self, component: &str) -> Result<()> {
        if !stl_fetch::is_plain_name(component) {
            anyhow::bail!("invalid Java runtime name: {component:?}");
        }
        let target = self.shared.layout.java().join(component);
        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }
        let updated = {
            let mut settings = self.shared.settings.lock().unwrap();
            let current = settings.default_java_path.trim();
            if !current.is_empty() && std::path::Path::new(current).starts_with(&target) {
                settings.default_java_path.clear();
                Some(settings.clone())
            } else {
                None
            }
        };
        if let Some(saved) = updated {
            let _ = stl_fetch::write_json(&self.shared.layout.settings(), &saved);
            self.shared.emit(Event::Settings(saved));
        }
        Ok(())
    }
}

/// Loads local state off the interface thread, then handles commands.
async fn serve(shared: Arc<Shared>, mut commands: mpsc::UnboundedReceiver<Command>) {
    shared.emit(Event::StartupProgress("local_data".into()));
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

    // Index loading and Microsoft session restore run fully in the background
    // so the launcher window opens immediately.
    let index = shared.index.clone();
    tokio::task::spawn_blocking(move || index.load());
    tokio::spawn(accounts::restore(shared.clone()));
    shared.emit(Event::StartupReady);

    while let Some(command) = commands.recv().await {
        handle(&shared, command).await;
    }
    // The interface has closed: stop work and leave the game running.
    if let Some((_, token)) = shared.job.lock().unwrap().take() {
        token.cancel();
    }
}

fn refresh_instance_files(shared: &Arc<Shared>, instance: String) {
    let cancel = CancellationToken::new();
    if let Some(previous) = shared.files_refresh.lock().unwrap().replace(cancel.clone()) {
        previous.cancel();
    }

    let worker = shared.clone();
    tokio::spawn(async move {
        let layout = worker.layout.clone();
        let scan_instance = instance.clone();
        let files = match tokio::task::spawn_blocking(move || {
            crate::instance::files(&layout, &scan_instance)
        })
        .await
        {
            Ok(Ok(files)) => files,
            Ok(Err(error)) => {
                if !cancel.is_cancelled() {
                    worker.fail(error);
                }
                return;
            }
            Err(error) => {
                if !cancel.is_cancelled() {
                    worker.fail(anyhow::anyhow!("instance file scan failed: {error}"));
                }
                return;
            }
        };

        if cancel.is_cancelled() {
            return;
        }

        // Show the local JAR metadata immediately. Provider lookups happen in the
        // background and update individual rows as soon as a match is resolved.
        worker.emit(Event::InstanceFiles {
            instance: instance.clone(),
            files: files.clone(),
        });

        let pending = files
            .into_iter()
            .filter(|file| {
                let active_name = file.filename.strip_suffix(".disabled").unwrap_or(&file.filename);
                match file.category.as_str() {
                    "mods" => active_name.to_ascii_lowercase().ends_with(".jar"),
                    "shaderpacks" => active_name.to_ascii_lowercase().ends_with(".zip"),
                    _ => false,
                }
            })
            .collect::<Vec<_>>();
        if pending.is_empty() || cancel.is_cancelled() {
            return;
        }

        let instance_root = worker.layout.instance(&instance);
        // Metadata is surfaced as soon as providers respond. Icon downloads
        // run separately with their own small concurrency limit so a slow CDN
        // cannot hold up author/version labels for the rest of the mods.
        let icon_slots = Arc::new(tokio::sync::Semaphore::new(4));
        futures_util::stream::iter(pending)
            .for_each_concurrent(6, |file| {
                let worker = worker.clone();
                let instance = instance.clone();
                let icon_slots = icon_slots.clone();
                let cancel = cancel.clone();
                let jar_path = instance_root.join(&file.category).join(&file.filename);
                async move {
                    if cancel.is_cancelled() {
                        return;
                    }
                    let hash_path = jar_path.clone();
                    let sha1 = match tokio::task::spawn_blocking(move || stl_fetch::sha1_file(&hash_path)).await {
                        Ok(Ok(sha1)) => sha1,
                        Ok(Err(error)) => {
                            worker.logger.log(&format!("could not hash mod {}: {error}", file.filename));
                            return;
                        }
                        Err(error) => {
                            worker.logger.log(&format!("mod hash worker failed for {}: {error}", file.filename));
                            return;
                        }
                    };
                    if cancel.is_cancelled() {
                        return;
                    }
                    worker.emit(Event::InstanceFileHashUpdated {
                        instance: instance.clone(),
                        category: file.category.clone(),
                        filename: file.filename.clone(),
                        sha1: sha1.clone(),
                    });
                    let mut lookup_file = file.clone();
                    lookup_file.mod_sha1 = Some(sha1.clone());
                    match crate::mod_lookup::resolve_installed_project(
                        &worker.client,
                        &worker.layout,
                        &lookup_file,
                        &jar_path,
                    ).await {
                        Ok(Some(metadata)) => {
                            if cancel.is_cancelled() {
                                return;
                            }
                            let icon_url = metadata.icon_url.clone();
                            let needs_icon = metadata.icon_path.is_none() && icon_url.is_some();
                            worker.emit(Event::InstanceFileMetadataUpdated {
                                instance: instance.clone(),
                                category: file.category.clone(),
                                filename: file.filename.clone(),
                                sha1: sha1.clone(),
                                name: metadata.name,
                                version: metadata.version,
                                author: metadata.author,
                                icon_path: metadata.icon_path,
                                project_url: metadata.project_url,
                                provider: Some(metadata.provider),
                                project_id: metadata.project_id,
                            });

                            if needs_icon && let Some(icon_url) = icon_url {
                                let icon_worker = worker.clone();
                                let icon_instance = instance.clone();
                                let icon_filename = file.filename.clone();
                                let icon_sha1 = sha1.clone();
                                let icon_category = file.category.clone();
                                let icon_slots = icon_slots.clone();
                                let icon_cancel = cancel.clone();
                                tokio::spawn(async move {
                                    let Ok(_permit) = icon_slots.acquire_owned().await else {
                                        return;
                                    };
                                    if icon_cancel.is_cancelled() {
                                        return;
                                    }
                                    match crate::mod_lookup::download_installed_project_icon(
                                        &icon_worker.client,
                                        &icon_worker.layout,
                                        &icon_category,
                                        &icon_sha1,
                                        &icon_url,
                                    ).await {
                                        Ok(Some(icon_path)) => {
                                            if !icon_cancel.is_cancelled() {
                                                icon_worker.emit(Event::InstanceFileIconUpdated {
                                                    instance: icon_instance,
                                                    category: icon_category.clone(),
                                                    filename: icon_filename,
                                                    sha1: icon_sha1,
                                                    icon_path,
                                                });
                                            }
                                        }
                                        Ok(None) => {},
                                        Err(error) => icon_worker.logger.log(&format!(
                                            "mod icon download failed for {}: {error:#}", icon_filename
                                        )),
                                    }
                                });
                            }
                        }
                        Ok(None) => {}
                        Err(error) => worker.logger.log(&format!(
                            "mod metadata lookup failed for {}: {error:#}", file.filename
                        )),
                    }
                }
            })
            .await;
    });
}

async fn handle(shared: &Arc<Shared>, command: Command) {
    match command {
        Command::SignIn => accounts::sign_in(shared.clone()),
        Command::SignInOffline(nick) => accounts::sign_in_offline(shared.clone(), nick).await,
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
                let cancel = CancellationToken::new();
                shared.emit(Event::CatalogInstallStarted {
                    request_id,
                    instance: instance.clone(),
                    project_title: project_title.clone(),
                });
                let progress = Arc::new(Progress::default());
                let task_id = shared.begin_cancellable_download_task(
                    format!("Installing mod: {} · {}", project_title, instance),
                    progress.clone(),
                    cancel.clone(),
                );
                let result = crate::catalog::install_latest_for_instance(
                    &shared.layout,
                    shared.index.clone(),
                    shared.client.clone(),
                    instance.clone(),
                    request,
                    progress,
                    cancel,
                )
                .await
                .map_err(|error| format!("{error:#}"));
                shared.finish_download_task(task_id);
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
                let cancel = CancellationToken::new();
                shared.emit(Event::CatalogInstallStarted {
                    request_id,
                    instance: instance.clone(),
                    project_title: project_title.clone(),
                });
                let progress = Arc::new(Progress::default());
                let install_label = match request.kind.as_str() {
                    "shaders" => "shaderpack",
                    "resourcepacks" => "resource pack",
                    _ => "mod",
                };
                let task_id = shared.begin_cancellable_download_task(
                    format!("Installing {install_label}: {} · {}", project_title, instance),
                    progress.clone(),
                    cancel.clone(),
                );
                let result = crate::catalog::install_for_instance(
                    &shared.layout,
                    shared.index.clone(),
                    shared.client.clone(),
                    instance.clone(),
                    request,
                    progress,
                    cancel,
                )
                .await
                .map_err(|error| format!("{error:#}"));
                shared.finish_download_task(task_id);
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
        Command::LoadLoaderGameVersions(loader) => {
            jobs::load_loader_game_versions(shared.clone(), loader);
        }
        Command::SaveSettings(mut settings) => {
            settings.schema = SETTINGS_SCHEMA;
            settings.concurrency = settings.concurrency.clamp(4, 64);
            let shared = shared.clone();
            tokio::spawn(async move {
                let layout = shared.layout.clone();
                let result = tokio::task::spawn_blocking(move || {
                    let requested = if settings.instances_directory.trim().is_empty() {
                        layout.root.join("instances")
                    } else {
                        std::path::PathBuf::from(settings.instances_directory.trim())
                    };
                    let path = layout.change_instances_directory(&requested)?;
                    settings.instances_directory = path.display().to_string();
                    stl_fetch::write_json(&layout.settings(), &settings)?;
                    Ok::<_, anyhow::Error>(settings)
                })
                .await;
                match result {
                    Ok(Ok(saved)) => {
                        *shared.settings.lock().unwrap() = saved.clone();
                        shared.emit(Event::Settings(saved));
                        shared.send_instances();
                    }
                    Ok(Err(error)) => shared.fail(error),
                    Err(error) => shared.fail(anyhow::anyhow!("settings save failed: {error}")),
                }
            });
        }
        Command::LoadSeasonManifest(url) => jobs::load_season_manifest(shared.clone(), url),
        Command::InstallSeason(manifest) => jobs::install_season(shared.clone(), manifest),
        Command::ImportExternalInstances(imports) => {
            jobs::import_external_instances(shared.clone(), imports);
        }
        Command::InstallCatalogModpack { request_id, request } => {
            jobs::install_catalog_modpack(shared.clone(), request_id, request);
        }
        Command::InstallCatalogModpackVersion {
            request_id,
            request,
            icon_url,
        } => {
            jobs::install_catalog_modpack_version(shared.clone(), request_id, request, icon_url);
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
            refresh_instance_files(shared, id);
        }
        Command::ToggleInstanceFile { instance, file } => {
            match crate::instance::toggle_file(&shared.layout, &instance, &file) {
                Ok(()) => refresh_instance_files(shared, instance),
                Err(error) => shared.fail(error),
            }
        }
        Command::DeleteInstanceFile { instance, file } => {
            match crate::instance::delete_file(&shared.layout, &instance, &file) {
                Ok(()) => refresh_instance_files(shared, instance),
                Err(error) => shared.fail(error),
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
        Command::InstallDefaultJava => jobs::install_default_java(shared.clone()),
        Command::InstallCustomJava {
            distribution,
            version,
            vm,
        } => jobs::install_custom_java(shared.clone(), distribution, version, vm),
        Command::CheckForUpdate { manual } => {
            let shared = shared.clone();
            tokio::spawn(async move {
                shared.emit(Event::UpdateCheckStarted);
                match crate::updater::check_for_update(&shared.client).await {
                    Ok(Some(info)) => {
                        shared.logger.log(&format!(
                            "update available: {} -> {}",
                            info.current_version, info.latest_version
                        ));
                        shared.emit(Event::UpdateAvailable(info));
                    }
                    Ok(None) => shared.emit(Event::UpdateUpToDate { manual }),
                    Err(error) => {
                        let message = format!("{error:#}");
                        shared.logger.log(&format!("update check failed: {message}"));
                        shared.emit(Event::UpdateCheckFailed {
                            manual,
                            error: message,
                        });
                    }
                }
            });
        }
        Command::InstallUpdate(info) => {
            let shared = shared.clone();
            let progress = Arc::new(Progress::default());
            *shared.update_progress.lock().unwrap() = progress.clone();
            tokio::spawn(async move {
                shared.emit(Event::UpdateDownloadStarted);
                let updates_dir = shared.layout.root.join("updates");
                match crate::updater::download_and_apply_update(
                    &shared.client,
                    &updates_dir,
                    &info,
                    progress,
                )
                .await
                {
                    Ok(()) => {
                        shared.logger.log(&format!(
                            "update {} applied; restarting launcher",
                            info.latest_version
                        ));
                        shared.emit(Event::UpdateInstallReadyToRestart);
                    }
                    Err(error) => {
                        let message = format!("{error:#}");
                        shared.logger.log(&format!("update install failed: {message}"));
                        shared.emit(Event::UpdateInstallFailed(message));
                    }
                }
            });
        }
        Command::CancelJob => {
            if let Some((_, token)) = shared.job.lock().unwrap().as_ref() {
                token.cancel();
            }
        }
        Command::CancelDownloadTask(task_id) => {
            shared.cancel_download_task(task_id);
        }
        Command::StopGame => {
            if let Some((_, token)) = shared.game.lock().unwrap().as_ref() {
                token.cancel();
            }
        }
    }
}
