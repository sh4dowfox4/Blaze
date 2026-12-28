use std::collections::VecDeque;
use std::path::PathBuf;

use stl_meta::VersionEntry;

use crate::config::Settings;
use crate::instance::{ExternalInstanceImport, Instance, InstanceFile, LoaderKind, LoaderVersion};
use crate::season::SeasonManifest;
use crate::updater::UpdateInfo;
use crate::catalog::{
    CatalogAutoInstallRequest, CatalogDetailsRequest, CatalogInstallRequest,
    CatalogProject, CatalogProjectDetails, CatalogSearchRequest, CatalogVersion,
    CatalogVersionsRequest,
};

#[derive(Clone, Debug)]
pub enum Command {
    SignIn,
    SignInOffline(String),
    CancelSignIn,
    SignOut,
    LoadVersions,
    SearchCatalog { request_id: u64, request: CatalogSearchRequest },
    LoadCatalogDetails(CatalogDetailsRequest),
    LoadCatalogVersions(CatalogVersionsRequest),
    InstallCatalogAuto {
        request_id: u64,
        instance: String,
        request: CatalogAutoInstallRequest,
    },
    InstallCatalogVersion {
        request_id: u64,
        instance: String,
        request: CatalogInstallRequest,
    },
    InstallCatalogModpack {
        request_id: u64,
        request: CatalogAutoInstallRequest,
    },
    InstallCatalogModpackVersion {
        request_id: u64,
        request: CatalogInstallRequest,
        icon_url: Option<String>,
    },
    /// Available versions for a mod loader and Minecraft version.
    LoadLoaders { game_version: String, loader: LoaderKind },
    /// Supported Minecraft game versions for a given loader.
    LoadLoaderGameVersions(LoaderKind),
    SaveSettings(Settings),
    RefreshInstanceFiles(String),
    ToggleInstanceFile { instance: String, file: String },
    DeleteInstanceFile { instance: String, file: String },
    SetInstanceFilesEnabled {
        instance: String,
        files: Vec<InstanceFile>,
        enabled: bool,
    },
    DeleteInstanceFiles {
        instance: String,
        files: Vec<InstanceFile>,
    },
    AddPlaytime { instance: String, seconds: u64 },
    SaveInstance(Instance),
    ImportExternalInstances(Vec<ExternalInstanceImport>),
    InstallMrpack { archive: PathBuf, instance: Instance },
    DeleteInstance(String),
    LoadSeasonManifest(String),
    InstallSeason(SeasonManifest),
    Play(String),
    /// Developer test: the demo under a nickname, without an account.
    #[cfg(feature = "test-launch")]
    PlayDemo {
        instance: String,
        nickname: String,
    },
    Repair(String),
    InstallDefaultJava,
    InstallCustomJava {
        distribution: String,
        version: u8,
        vm: String,
    },
    CheckForUpdate { manual: bool },
    InstallUpdate(UpdateInfo),
    CancelJob,
    CancelDownloadTask(u64),
    StopGame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    Play,
    #[cfg(feature = "test-launch")]
    PlayDemo,
    Repair,
    SeasonInstall,
    ModpackInstall,
}

#[derive(Debug)]
pub enum Event {
    /// Startup preparation updates shown on the launch screen.
    StartupProgress(String),
    /// Local bootstrap and the initial account-restore grace period have completed.
    StartupReady,
    Settings(Settings),
    InstanceFiles { instance: String, files: Vec<InstanceFile> },
    InstanceFileHashUpdated {
        instance: String,
        category: String,
        filename: String,
        sha1: String,
    },
    InstanceFileMetadataUpdated {
        instance: String,
        category: String,
        filename: String,
        sha1: String,
        name: String,
        version: Option<String>,
        author: Option<String>,
        icon_path: Option<PathBuf>,
        project_url: Option<String>,
        provider: Option<String>,
        project_id: Option<String>,
    },
    InstanceFileIconUpdated {
        instance: String,
        category: String,
        filename: String,
        sha1: String,
        icon_path: PathBuf,
    },
    Instances(Vec<Instance>),
    InstanceSaved(String),
    InstancesImported(Result<Vec<String>, String>),
    SeasonManifestLoaded {
        manifest: Option<SeasonManifest>,
        error: Option<String>,
    },
    Versions {
        versions: Vec<VersionEntry>,
        offline: bool,
    },
    VersionsFailed(String),
    CatalogSearchResults {
        request_id: u64,
        results: Vec<CatalogProject>,
        total_hits: Option<usize>,
    },
    CatalogSearchFailed { request_id: u64, error: String },
    CatalogDetailsLoaded { request_key: String, details: CatalogProjectDetails },
    CatalogDetailsFailed { request_key: String, error: String },
    CatalogVersionsLoaded { request_key: String, versions: Vec<CatalogVersion> },
    CatalogVersionsFailed { request_key: String, error: String },
    CatalogInstallStarted { request_id: u64, instance: String, project_title: String },
    CatalogInstallFinished {
        request_id: u64,
        instance: String,
        project_title: String,
        result: Result<(), String>,
    },
    Loaders {
        game_version: String,
        loader: LoaderKind,
        loaders: Result<Vec<LoaderVersion>, String>,
    },
    LoaderGameVersions {
        loader: LoaderKind,
        versions: Result<Vec<String>, String>,
    },
    SignInCode {
        code: String,
        url: String,
    },
    SignedIn {
        name: String,
        uuid: String,
    },
    SignedInOffline {
        name: String,
        uuid: String,
    },
    SignedOut,
    SignInFailed(String),
    JobStarted {
        instance: String,
        kind: JobKind,
    },
    JobStage(&'static str),
    JobLog(String),
    /// On success: how many files had to be downloaded.
    JobFinished(Result<usize, String>),
    GameStarted {
        instance: String,
    },
    GameExited(Option<i32>),
    Warning(String),
    Error(String),
    UpdateCheckStarted,
    UpdateAvailable(UpdateInfo),
    UpdateUpToDate { manual: bool },
    UpdateCheckFailed { manual: bool, error: String },
    UpdateDownloadStarted,
    UpdateInstallReadyToRestart,
    UpdateInstallFailed(String),
}

const MAX_LINES: usize = 20_000;

/// The game log, shared with the interface.
#[derive(Default)]
pub struct LogBuffer {
    pub lines: VecDeque<String>,
}

impl LogBuffer {
    pub fn push(&mut self, line: String) {
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }
}
