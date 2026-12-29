//! What the interface knows, updated from core events.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use stl_core::{
    CatalogAutoInstallRequest, CatalogProject, CatalogProjectDetails, CatalogProvider,
    CatalogVersion, Event, Instance, InstanceFile, InstanceTreeEntry, JobKind, Loader, LoaderKind,
    LoaderVersion, SeasonManifest, Settings, UpdateInfo, VersionEntry, VersionKind,
};

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Screen {
    #[default]
    Instances,
    InstanceDetails,
    Content,
    SignIn,
    Editor,
    Log,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    General,
    Appearance,
    Launcher,
}

#[derive(Default)]
pub enum Account {
    #[default]
    Checking,
    SignedOut,
    Requesting,
    Waiting {
        code: String,
        url: String,
    },
    SignedIn {
        name: String,
        uuid: String,
    },
    Offline {
        name: String,
        uuid: String,
    },
}

impl Account {
    pub fn is_signed_in(&self) -> bool {
        matches!(self, Self::SignedIn { .. } | Self::Offline { .. })
    }
}

pub struct Job {
    pub instance: String,
    pub kind: JobKind,
    pub stage: &'static str,
    pub result: Option<Result<usize, String>>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum EditorTab {
    #[default]
    General,
    Java,
}

#[derive(Default)]
pub struct Editor {
    pub tab: EditorTab,
    pub draft: Instance,
    pub version_input: String,
    pub version_filter: String,
    pub version_picker_open: bool,
    pub memory_input: String,
    pub width_input: String,
    pub height_input: String,
    pub snapshots: bool,
    pub return_screen: Screen,
    pub modpack_path: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CreateModalStage {
    #[default]
    ChooseMethod,
    CustomSetup,
    UploadModpack,
    ImportInstances,
}

#[derive(Clone, Debug)]
pub struct ExternalInstanceCandidate {
    pub source_path: PathBuf,
    pub allowed_root: PathBuf,
    pub name: String,
    pub game_version: String,
    pub loader: Loader,
    pub platform: String,
    pub icon_path: Option<PathBuf>,
}

#[derive(Default)]
pub struct ShareFlow {
    pub instance_id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub tree: Vec<InstanceTreeEntry>,
    pub tree_loading: bool,
    pub tree_error: Option<String>,
    pub current_dir: String,
    pub selected: HashSet<String>,
    pub busy: bool,
    pub request_id: u64,
    pub error: Option<String>,
    /// Version label published with the modpack (or the next version when updating).
    pub version: String,
    /// Release channel: `release`, `beta` or `alpha`.
    pub version_type: String,
    /// When set, the share dialog replaces this already-uploaded modpack.
    pub update_pack_id: Option<String>,
}

#[derive(Default)]
pub struct CreateFlow {
    pub stage: CreateModalStage,
    pub modpack_path: String,
    pub import_search: String,
    pub import_candidates: Vec<ExternalInstanceCandidate>,
    pub import_selected: HashSet<PathBuf>,
    pub import_error: Option<String>,
    pub import_scanned: bool,
    pub importing: bool,
}

pub struct Notice {
    pub id: u64,
    pub text: String,
    pub details: Option<String>,
    pub expanded: bool,
    pub copied: bool,
    pub error: bool,
    pub created_at: Instant,
}

impl Notice {
    pub fn info(text: String) -> Self {
        Self {
            id: 0,
            text,
            details: None,
            expanded: false,
            copied: false,
            error: false,
            created_at: Instant::now(),
        }
    }

    pub fn error(text: String) -> Self {
        Self {
            id: 0,
            text,
            details: None,
            expanded: false,
            copied: false,
            error: true,
            created_at: Instant::now(),
        }
    }

    pub fn error_with_details(text: String, details: String) -> Self {
        Self {
            id: 0,
            text,
            details: Some(details),
            expanded: false,
            copied: false,
            error: true,
            created_at: Instant::now(),
        }
    }
}

#[derive(Default)]
pub struct State {
    pub screen: Screen,
    /// The launch screen remains visible until local bootstrap and initial data loads finish.
    pub startup_ready: bool,
    pub startup_stage: String,
    pub instances_loaded: bool,
    pub account: Account,
    pub sign_in_error: Option<String>,
    pub settings: Settings,
    pub instances: Vec<Instance>,
    pub season_manifest: Option<SeasonManifest>,
    pub season_loading: bool,
    pub season_error: Option<String>,
    pub instance_files: Vec<InstanceFile>,
    pub files_instance: Option<String>,
    pub files_loading: bool,
    pub content_tab: String,
    pub content_search: String,
    pub catalog_provider: String,
    pub catalog_kind: String,
    pub catalog_search: String,
    pub catalog_filter_key: String,
    pub catalog_game_version: String,
    pub catalog_loader: String,
    pub catalog_environment: String,
    pub catalog_results: Vec<CatalogProject>,
    /// Provider-supported game versions for the filter menu (Horizon registry).
    pub catalog_available_versions: Vec<String>,
    pub catalog_total_hits: Option<usize>,
    pub catalog_page: usize,
    pub catalog_page_size: usize,
    pub catalog_sort: String,
    pub catalog_selected_project: Option<CatalogProject>,
    /// Screen to return to after opening a catalog project from an installed file.
    pub catalog_return_screen: Option<Screen>,
    pub catalog_local_icon_path: Option<PathBuf>,
    pub catalog_detail_key: Option<String>,
    pub catalog_detail: Option<CatalogProjectDetails>,
    pub catalog_detail_loading: bool,
    pub catalog_detail_error: Option<String>,
    pub catalog_detail_tab: String,
    pub catalog_loading: bool,
    pub catalog_error: Option<String>,
    pub catalog_search_key: String,
    pub catalog_search_due: Option<Instant>,
    pub catalog_request_id: u64,
    pub catalog_active_request_id: u64,
    pub catalog_versions_for: Option<String>,
    pub catalog_versions: Vec<CatalogVersion>,
    pub catalog_versions_loading: bool,
    pub catalog_versions_error: Option<String>,
    pub catalog_versions_game_filter: String,
    pub catalog_versions_loader_filter: String,
    pub catalog_versions_sort: String,
    pub catalog_versions_page: usize,
    pub catalog_pending_install: Option<CatalogAutoInstallRequest>,
    pub catalog_installing: HashSet<String>,
    pub catalog_install_requests: HashMap<u64, String>,
    pub catalog_next_install_request_id: u64,
    pub catalog_target_instance: Option<String>,
    pub selected_content_files: HashSet<(String, String)>,
    pub versions: Vec<VersionEntry>,
    pub versions_error: Option<String>,
    pub versions_offline: bool,
    pub versions_loading: bool,
    /// Loader versions indexed by loader type and Minecraft version.
    pub loaders: HashMap<(LoaderKind, String), Result<Vec<LoaderVersion>, String>>,
    /// Supported Minecraft version IDs indexed by loader kind.
    pub loader_game_versions: HashMap<LoaderKind, Result<Vec<String>, String>>,
    pub loader_game_versions_loading: HashSet<LoaderKind>,
    pub selected_instance: Option<String>,
    pub editor: Editor,
    pub create_flow: Option<CreateFlow>,
    pub share_flow: Option<ShareFlow>,
    /// Custom modpack the user is about to delete from "My custom modpacks".
    pub confirm_delete_custom_pack: Option<CatalogProject>,
    /// Custom modpack being updated: first pick the source instance.
    pub select_update_instance_for: Option<CatalogProject>,
    /// Instance the user is about to delete from the Content screen.
    pub confirm_delete_content_instance: Option<String>,
    pub settings_open: bool,
    pub settings_tab: SettingsTab,
    pub settings_snapshot: Option<Settings>,
    pub offline_nick_input: String,
    pub sign_in_mode_offline: bool,
    pub job: Option<Job>,
    pub job_logs: VecDeque<String>,
    pub running: Option<String>,
    pub exit_code: Option<Option<i32>>,
    pub notices: Vec<Notice>,
    pub next_notice_id: u64,
    pub home_search_open: bool,
    pub home_search: String,
    pub confirm_delete: Option<String>,
    pub confirm_delete_files: Option<(String, Vec<InstanceFile>)>,
    pub log_instance_id: Option<String>,
    pub log_search: String,
    pub log_level_filter: u8,
    pub log_auto_scroll_disabled: bool,
    pub log_copied: bool,
    pub update_checking: bool,
    pub update_available: Option<UpdateInfo>,
    pub update_modal_open: bool,
    pub update_installing: bool,
    pub update_error: Option<String>,
    pub update_should_exit: bool,
    #[cfg(feature = "test-launch")]
    pub nickname: String,
}

impl State {
    pub fn push_notice(&mut self, mut notice: Notice) {
        let duplicate = self.notices.last().is_some_and(|last| {
            last.text == notice.text && last.created_at.elapsed().as_secs() < 1
        });
        if duplicate {
            return;
        }
        self.next_notice_id = self.next_notice_id.wrapping_add(1).max(1);
        notice.id = self.next_notice_id;
        self.notices.push(notice);
        if self.notices.len() > 5 {
            self.notices.remove(0);
        }
    }

    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.result.is_none())
    }

    pub fn is_catalog_installing(&self, title: &str) -> bool {
        self.catalog_install_requests.values().any(|t| t == title)
    }

    pub fn instance_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.instances
            .iter()
            .find(|i| i.id == id)
            .map_or(id, |i| &i.name)
    }

    pub fn latest_release(&self) -> Option<&str> {
        let release = self
            .versions
            .iter()
            .find(|v| v.kind == VersionKind::Release)?;
        Some(&release.id)
    }

    pub fn apply(&mut self, event: Event) {
        match event {
            Event::StartupProgress(stage) => self.startup_stage = stage,
            Event::StartupReady => self.startup_ready = true,
            Event::Settings(settings) => {
                crate::i18n::set_language(&settings.language);
                self.settings = settings;
            }
            Event::InstanceFiles { instance, files } => {
                if self.files_instance.as_deref() != Some(instance.as_str()) {
                    self.selected_content_files.clear();
                }
                self.files_instance = Some(instance);
                self.instance_files = files;
                self.files_loading = false;
            }
            Event::InstanceFileHashUpdated {
                instance,
                category,
                filename,
                sha1,
            } => {
                if self.files_instance.as_deref() == Some(instance.as_str()) {
                    if let Some(file) = self
                        .instance_files
                        .iter_mut()
                        .find(|file| file.category == category && file.filename == filename)
                    {
                        file.mod_sha1 = Some(sha1);
                    }
                }
            }
            Event::InstanceFileMetadataUpdated {
                instance,
                category,
                filename,
                sha1,
                name,
                version,
                author,
                icon_path,
                project_url,
                provider,
                project_id,
            } => {
                if self.files_instance.as_deref() == Some(instance.as_str()) {
                    let updated = if let Some(file) = self.instance_files.iter_mut().find(|file| {
                        file.category == category
                            && file.filename == filename
                            && file.mod_sha1.as_deref() == Some(sha1.as_str())
                    }) {
                        file.name = name;
                        if let Some(version) = version {
                            file.version = version;
                        }
                        file.author = author;
                        file.icon_path = icon_path;
                        file.project_url = project_url;
                        file.provider = provider;
                        file.project_id = project_id;
                        true
                    } else {
                        false
                    };
                    if updated {
                        self.instance_files.sort_by(|left, right| {
                            left.category.cmp(&right.category).then_with(|| {
                                left.name.to_lowercase().cmp(&right.name.to_lowercase())
                            })
                        });
                    }
                }
            }
            Event::InstanceFileIconUpdated {
                instance,
                category,
                filename,
                sha1,
                icon_path,
            } => {
                if self.files_instance.as_deref() == Some(instance.as_str()) {
                    let project_id = if let Some(file) =
                        self.instance_files.iter_mut().find(|file| {
                            file.category == category
                                && file.filename == filename
                                && file.mod_sha1.as_deref() == Some(sha1.as_str())
                        }) {
                        file.icon_path = Some(icon_path.clone());
                        file.project_id.clone()
                    } else {
                        None
                    };
                    if project_id.is_some()
                        && self
                            .catalog_selected_project
                            .as_ref()
                            .is_some_and(|project| {
                                Some(project.project_id.as_str()) == project_id.as_deref()
                            })
                    {
                        self.catalog_local_icon_path = Some(icon_path);
                    }
                }
            }
            Event::SeasonManifestLoaded { manifest, error } => {
                self.season_manifest = manifest;
                self.season_error = error;
                self.season_loading = false;
            }
            Event::Instances(all) => {
                self.instances_loaded = true;
                let selection_missing = self
                    .selected_instance
                    .as_ref()
                    .is_none_or(|id| !all.iter().any(|instance| &instance.id == id));
                if selection_missing {
                    self.selected_instance = all.first().map(|i| i.id.clone());
                    if self.screen == Screen::InstanceDetails {
                        self.screen = Screen::Instances;
                    }
                }
                self.instances = all;
            }
            Event::InstanceSaved(id) => {
                self.selected_instance = Some(id);
                self.screen = self.editor.return_screen;
                self.create_flow = None;
            }
            Event::InstanceCopied { result } => match result {
                Ok((id, name)) => {
                    self.selected_instance = Some(id);
                    self.push_notice(Notice::info(
                        crate::i18n::tr("state.instance_copied").replace("{name}", &name),
                    ));
                }
                Err(error) => {
                    let details = self.build_error_details(&error);
                    let summary = error.lines().next().unwrap_or(&error).to_owned();
                    self.push_notice(Notice::error_with_details(summary, details));
                }
            },
            Event::InstanceTree { instance, entries } => {
                if let Some(flow) = self.share_flow.as_mut()
                    && flow.instance_id == instance
                {
                    flow.tree_loading = false;
                    match entries {
                        Ok(tree) => {
                            flow.tree = tree;
                            flow.tree_error = None;
                        }
                        Err(error) => {
                            flow.tree.clear();
                            flow.tree_error = Some(error);
                        }
                    }
                }
            }
            Event::DroppedFilesImported {
                instance,
                category,
                imported,
                skipped,
                errors,
            } => {
                let category_label = match category.as_str() {
                    "mods" => crate::i18n::tr("state.category_mods"),
                    "shaderpacks" => crate::i18n::tr("state.category_shaderpacks"),
                    "resourcepacks" => crate::i18n::tr("state.category_resourcepacks"),
                    "texturepacks" => crate::i18n::tr("state.category_texturepacks"),
                    _ => crate::i18n::tr("state.category_content"),
                };
                if imported > 0 {
                    let message = crate::i18n::tr("state.imported_files")
                        .replace("{imported}", &imported.to_string())
                        .replace("{category_label}", &category_label);
                    self.push_notice(Notice::info(message));
                }
                if !skipped.is_empty() {
                    let sample: Vec<&str> = skipped.iter().take(3).map(String::as_str).collect();
                    let message = crate::i18n::tr("state.skipped_files")
                        .replace("{category_label}", &category_label)
                        .replace("{skipped}", &skipped.len().to_string())
                        .replace("{sample}", &sample.join(", "));
                    self.push_notice(Notice::info(message));
                }
                for error in errors {
                    self.push_notice(Notice::error(
                        crate::i18n::tr("state.import_failed")
                            .replace("{category_label}", &category_label)
                            .replace("{error}", &error),
                    ));
                }
                if imported > 0 && self.selected_instance.as_deref() == Some(instance.as_str()) {
                    self.files_loading = true;
                }
            }
            Event::CustomModpackExported { request_id, result } => {
                if let Some(flow) = self.share_flow.as_mut()
                    && (flow.request_id == 0 || flow.request_id == request_id)
                {
                    flow.busy = false;
                }
                match result {
                    Ok(path) => self.push_notice(Notice::info(
                        crate::i18n::tr("state.modpack_saved")
                            .replace("{path}", &path.display().to_string()),
                    )),
                    Err(error) => self.push_notice(Notice::error(
                        crate::i18n::tr("state.modpack_save_failed").replace("{error}", &error),
                    )),
                }
            }
            Event::CustomModpackShared { request_id, result } => {
                let matched = self
                    .share_flow
                    .as_ref()
                    .is_some_and(|flow| flow.request_id == request_id);
                if matched {
                    if let Some(flow) = self.share_flow.as_mut() {
                        flow.busy = false;
                    }
                    match result {
                        Ok(_pack_id) => {
                            let name = self
                                .share_flow
                                .as_ref()
                                .map(|flow| flow.name.clone())
                                .unwrap_or_default();
                            self.share_flow = None;
                            self.catalog_provider = "custom".to_owned();
                            self.catalog_kind = "modpacks".to_owned();
                            self.catalog_target_instance = None;
                            self.catalog_search.clear();
                            self.catalog_game_version.clear();
                            self.catalog_loader.clear();
                            self.catalog_environment.clear();
                            self.catalog_sort = "updated".to_owned();
                            self.catalog_page = 0;
                            self.catalog_selected_project = None;
                            self.catalog_detail_key = None;
                            self.catalog_search_key.clear();
                            self.catalog_search_due = Some(Instant::now());
                            self.push_notice(Notice::info(
                                crate::i18n::tr("state.modpack_shared").replace("{name}", &name),
                            ));
                        }
                        Err(error) => {
                            if let Some(flow) = self.share_flow.as_mut() {
                                flow.error = Some(error.clone());
                            }
                            self.push_notice(Notice::error(
                                crate::i18n::tr("state.modpack_share_failed")
                                    .replace("{error}", &error),
                            ));
                        }
                    }
                }
            }
            Event::CustomModpackUpdated {
                request_id,
                pack_id: _,
                result,
            } => {
                let matched = self.share_flow.as_ref().is_some_and(|flow| {
                    flow.request_id == request_id && flow.update_pack_id.is_some()
                });
                if matched {
                    if let Some(flow) = self.share_flow.as_mut() {
                        flow.busy = false;
                    }
                    match result {
                        Ok(_) => {
                            let name = self
                                .share_flow
                                .as_ref()
                                .map(|flow| flow.name.clone())
                                .unwrap_or_default();
                            self.share_flow = None;
                            self.catalog_provider = "custom-mine".to_owned();
                            self.catalog_kind = "modpacks".to_owned();
                            self.catalog_target_instance = None;
                            self.catalog_game_version.clear();
                            self.catalog_loader.clear();
                            self.catalog_environment.clear();
                            self.catalog_sort = "updated".to_owned();
                            self.catalog_page = 0;
                            self.catalog_selected_project = None;
                            self.catalog_detail_key = None;
                            self.catalog_search_key.clear();
                            self.catalog_search_due = Some(Instant::now());
                            self.push_notice(Notice::info(
                                crate::i18n::tr("state.modpack_updated").replace("{name}", &name),
                            ));
                        }
                        Err(error) => {
                            if let Some(flow) = self.share_flow.as_mut() {
                                flow.error = Some(error.clone());
                            }
                            self.push_notice(Notice::error(
                                crate::i18n::tr("state.modpack_update_failed")
                                    .replace("{error}", &error),
                            ));
                        }
                    }
                }
            }
            Event::CustomModpackDeleted { result, .. } => {
                self.confirm_delete_custom_pack = None;
                match result {
                    Ok(()) => {
                        self.catalog_selected_project = None;
                        self.catalog_search_key.clear();
                        self.catalog_search_due = Some(Instant::now());
                        self.push_notice(Notice::info(crate::i18n::tr("state.modpack_deleted")));
                    }
                    Err(error) => self.push_notice(Notice::error(
                        crate::i18n::tr("state.modpack_delete_failed").replace("{error}", &error),
                    )),
                }
            }
            Event::CustomModpackLiked {
                project_id, result, ..
            } => match result {
                Ok((likes, liked)) => {
                    let apply = |project: &mut CatalogProject| {
                        if matches!(
                            project.provider,
                            CatalogProvider::Custom | CatalogProvider::CustomMine
                        ) && project.project_id == project_id
                        {
                            project.follows = likes;
                            project.liked = liked;
                        }
                    };
                    for project in &mut self.catalog_results {
                        apply(project);
                    }
                    if let Some(project) = self.catalog_selected_project.as_mut() {
                        apply(project);
                    }
                }
                Err(error) => self.push_notice(Notice::error(
                    crate::i18n::tr("state.modpack_like_failed").replace("{error}", &error),
                )),
            },
            Event::InstancesImported(result) => match result {
                Ok(ids) => {
                    self.selected_instance = ids
                        .last()
                        .cloned()
                        .or_else(|| self.selected_instance.clone());
                    self.screen = self.editor.return_screen;
                    self.create_flow = None;
                    self.push_notice(Notice::info(
                        crate::i18n::tr("state.instances_imported")
                            .replace("{count}", &ids.len().to_string()),
                    ));
                }
                Err(message) => {
                    if let Some(flow) = &mut self.create_flow {
                        flow.importing = false;
                    }
                    self.push_notice(Notice::error(message));
                }
            },
            Event::Versions { versions, offline } => {
                self.versions = versions;
                self.versions_offline = offline;
                self.versions_loading = false;
                if self.editor.draft.version.is_empty() {
                    let latest = self.latest_release().unwrap_or("").to_owned();
                    self.editor.draft.version = latest.clone();
                    if self.editor.version_input.trim().is_empty() {
                        self.editor.version_input = latest;
                    }
                }
            }
            Event::VersionsFailed(e) => {
                self.versions_error = Some(e);
                self.versions_loading = false;
            }
            Event::CatalogSearchResults {
                request_id,
                results,
                total_hits,
                available_game_versions,
            } => {
                if request_id == self.catalog_active_request_id {
                    self.catalog_results = results;
                    self.catalog_total_hits = total_hits;
                    self.catalog_available_versions = available_game_versions;
                    self.catalog_loading = false;
                    self.catalog_error = None;
                }
            }
            Event::CatalogSearchFailed { request_id, error } => {
                if request_id == self.catalog_active_request_id {
                    self.catalog_loading = false;
                    self.catalog_error = Some(error);
                }
            }
            Event::CatalogDetailsLoaded {
                request_key,
                details,
            } => {
                if self.catalog_detail_key.as_deref() == Some(request_key.as_str()) {
                    self.catalog_detail = Some(details);
                    self.catalog_detail_loading = false;
                    self.catalog_detail_error = None;
                }
            }
            Event::CatalogDetailsFailed { request_key, error } => {
                if self.catalog_detail_key.as_deref() == Some(request_key.as_str()) {
                    self.catalog_detail_loading = false;
                    self.catalog_detail_error = Some(error);
                }
            }
            Event::CatalogVersionsLoaded {
                request_key,
                versions,
            } => {
                if self.catalog_versions_for.as_deref() == Some(request_key.as_str()) {
                    self.catalog_versions = versions;
                    self.catalog_versions_loading = false;
                    self.catalog_versions_error = None;
                }
            }
            Event::CatalogVersionsFailed { request_key, error } => {
                if self.catalog_versions_for.as_deref() == Some(request_key.as_str()) {
                    self.catalog_versions_loading = false;
                    self.catalog_versions_error = Some(error);
                }
            }
            Event::CatalogInstallStarted {
                request_id,
                project_title,
                ..
            } => {
                self.catalog_installing.insert(project_title.clone());
                self.catalog_install_requests
                    .insert(request_id, project_title);
            }
            Event::CatalogInstallFinished {
                request_id,
                instance,
                project_title,
                result,
            } => {
                let title = self
                    .catalog_install_requests
                    .remove(&request_id)
                    .unwrap_or(project_title);
                if !self.catalog_install_requests.values().any(|t| t == &title) {
                    self.catalog_installing.remove(&title);
                }
                let (text, is_error) = match result {
                    Ok(()) => (
                        crate::i18n::tr("state.catalog_installed")
                            .replace("{title}", &title)
                            .replace("{instance}", self.instance_name(&instance)),
                        false,
                    ),
                    Err(error) => (
                        crate::i18n::tr("state.catalog_install_failed")
                            .replace("{title}", &title)
                            .replace("{error}", &error),
                        true,
                    ),
                };
                self.push_notice(if is_error {
                    Notice::error(text)
                } else {
                    Notice::info(text)
                });
            }
            Event::CatalogModpackUpdated {
                request_id,
                instance,
                project_title,
                result,
            } => {
                let title = self
                    .catalog_install_requests
                    .remove(&request_id)
                    .unwrap_or(project_title);
                if !self.catalog_install_requests.values().any(|t| t == &title) {
                    self.catalog_installing.remove(&title);
                }
                let (text, is_error) = match result {
                    Ok(()) => (
                        crate::i18n::tr("state.catalog_updated")
                            .replace("{title}", &title)
                            .replace("{instance}", self.instance_name(&instance)),
                        false,
                    ),
                    Err(error) => (
                        crate::i18n::tr("state.catalog_update_failed")
                            .replace("{title}", &title)
                            .replace("{error}", &error),
                        true,
                    ),
                };
                self.push_notice(if is_error {
                    Notice::error(text)
                } else {
                    Notice::info(text)
                });
            }
            Event::Loaders {
                game_version,
                loader,
                loaders,
            } => {
                self.loaders.insert((loader, game_version), loaders);
            }
            Event::LoaderGameVersions { loader, versions } => {
                self.loader_game_versions_loading.remove(&loader);
                if self.create_flow.is_some()
                    && self.editor.draft.loader.kind() == loader
                    && self.editor.draft.id.is_empty()
                    && let Ok(list) = &versions
                    && !list.is_empty()
                    && !list.iter().any(|v| v == self.editor.draft.version.trim())
                {
                    let next = list[0].clone();
                    self.editor.draft.version = next.clone();
                    self.editor.version_input = next;
                }
                self.loader_game_versions.insert(loader, versions);
            }
            Event::SignInCode { code, url } => self.account = Account::Waiting { code, url },
            Event::SignedIn { name, uuid } => {
                self.account = Account::SignedIn { name, uuid };
                self.sign_in_error = None;
                if self.screen == Screen::SignIn {
                    self.screen = Screen::Instances;
                }
            }
            Event::SignedInOffline { name, uuid } => {
                self.offline_nick_input = name.clone();
                self.account = Account::Offline { name, uuid };
                self.sign_in_error = None;
                if self.screen == Screen::SignIn {
                    self.screen = Screen::Instances;
                }
            }
            Event::SignedOut => self.account = Account::SignedOut,
            Event::SignInFailed(e) => {
                self.account = Account::SignedOut;
                self.sign_in_error = Some(e);
            }
            Event::JobStarted { instance, kind } => {
                self.job_logs.clear();
                if kind == JobKind::SeasonInstall {
                    self.push_job_log(crate::i18n::tr("state.job_starting_season"));
                }
                self.job = Some(Job {
                    instance,
                    kind,
                    stage: "Starting",
                    result: None,
                });
                self.notices.clear();
                if !matches!(kind, JobKind::SeasonInstall | JobKind::ModpackInstall) {
                    self.screen = Screen::InstanceDetails;
                }
            }
            Event::JobStage(stage) => {
                let is_season_job = if let Some(job) = &mut self.job {
                    job.stage = stage;
                    job.kind == JobKind::SeasonInstall
                } else {
                    false
                };

                if is_season_job {
                    self.push_job_log(stage.to_owned());
                }
            }
            Event::JobLog(message) => self.push_job_log(message),
            Event::JobFinished(result) => {
                let is_season_job = self
                    .job
                    .as_ref()
                    .is_some_and(|job| job.kind == JobKind::SeasonInstall);

                if let Err(message) = &result {
                    if message == "Cancelled." {
                        self.push_notice(Notice::info(crate::i18n::tr("notice.cancelled")));
                    } else {
                        let details = self.build_error_details(message);
                        let summary = message.lines().next().unwrap_or(message).to_owned();
                        self.push_notice(Notice::error_with_details(summary, details));
                    }

                    if is_season_job {
                        let log_message = if message == "Cancelled." {
                            crate::i18n::tr("state.job_season_cancelled")
                        } else {
                            crate::i18n::tr("state.job_season_failed").replace("{error}", message)
                        };
                        self.push_job_log(log_message);
                    }
                }

                if let Some(job) = &mut self.job {
                    job.result = Some(result);
                }
            }
            Event::GameStarted { instance } => {
                self.selected_instance = Some(instance.clone());
                self.log_instance_id = Some(instance.clone());
                self.log_copied = false;
                self.running = Some(instance);
                self.exit_code = None;
                self.screen = Screen::Log;
            }
            Event::GameExited(code) => {
                let exited = self.running.take();
                self.exit_code = Some(code);
                // Return to the launched instance details screen on a clean exit.
                if code == Some(0) && self.screen == Screen::Log {
                    if let Some(id) = exited {
                        self.selected_instance = Some(id);
                    }
                    self.screen = Screen::InstanceDetails;
                }
            }
            Event::Warning(text) => self.push_notice(Notice::info(text)),
            Event::Error(text) => {
                self.files_loading = false;
                let details = self.build_error_details(&text);
                let summary = text.lines().next().unwrap_or(&text).to_owned();
                self.push_notice(Notice::error_with_details(summary, details));
            }
            Event::UpdateCheckStarted => {
                self.update_checking = true;
            }
            Event::UpdateAvailable(info) => {
                self.update_checking = false;
                self.update_available = Some(info);
                self.update_modal_open = true;
                self.update_error = None;
            }
            Event::UpdateUpToDate { manual } => {
                self.update_checking = false;
                if manual {
                    let msg = crate::i18n::tr("state.up_to_date")
                        .replace("{version}", env!("CARGO_PKG_VERSION"));
                    self.push_notice(Notice::info(msg));
                }
            }
            Event::UpdateCheckFailed { manual, error: err } => {
                self.update_checking = false;
                if manual {
                    let msg = crate::i18n::tr("state.update_check_failed").replace("{error}", &err);
                    self.push_notice(Notice::error(msg));
                }
            }
            Event::UpdateDownloadStarted => {
                self.update_installing = true;
                self.update_error = None;
            }
            Event::UpdateInstallReadyToRestart => {
                self.update_installing = false;
                self.update_should_exit = true;
            }
            Event::UpdateInstallFailed(err) => {
                self.update_installing = false;
                self.update_error = Some(err);
            }
        }
    }

    fn build_error_details(&self, message: &str) -> String {
        let mut out = String::with_capacity(256 + message.len());
        let _ = writeln!(
            out,
            "Blaze v{} ({} / {})",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        out.push_str(&crate::i18n::tr("state.error_details_error"));
        out.push('\n');
        out.push_str(message);
        if !self.job_logs.is_empty() {
            out.push_str("\n\n");
            out.push_str(&crate::i18n::tr("state.error_details_recent_logs"));
            out.push('\n');
            let start = self.job_logs.len().saturating_sub(30);
            for line in self.job_logs.iter().skip(start) {
                out.push_str(line);
                out.push('\n');
            }
        }
        out
    }

    fn push_job_log(&mut self, message: String) {
        const MAX_JOB_LOG_LINES: usize = 80;

        if self.job_logs.len() == MAX_JOB_LOG_LINES {
            self.job_logs.pop_front();
        }
        self.job_logs.push_back(message);
    }
}
