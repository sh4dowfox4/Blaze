use std::collections::VecDeque;

use stl_meta::VersionEntry;

use crate::config::Settings;
use crate::instance::{Instance, InstanceFile, LoaderKind, LoaderVersion};
use crate::season::SeasonManifest;

#[derive(Clone, Debug)]
pub enum Command {
    SignIn,
    CancelSignIn,
    SignOut,
    LoadVersions,
    /// Available versions for a mod loader and Minecraft version.
    LoadLoaders { game_version: String, loader: LoaderKind },
    SaveSettings(Settings),
    RefreshInstanceFiles(String),
    ToggleInstanceFile { instance: String, file: String },
    DeleteInstanceFile { instance: String, file: String },
    SaveInstance(Instance),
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
    CancelJob,
    StopGame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    Play,
    #[cfg(feature = "test-launch")]
    PlayDemo,
    Repair,
    SeasonInstall,
}

#[derive(Debug)]
pub enum Event {
    Settings(Settings),
    InstanceFiles { instance: String, files: Vec<InstanceFile> },
    Instances(Vec<Instance>),
    InstanceSaved(String),
    SeasonManifestLoaded {
        manifest: Option<SeasonManifest>,
        error: Option<String>,
    },
    Versions {
        versions: Vec<VersionEntry>,
        offline: bool,
    },
    VersionsFailed(String),
    Loaders {
        game_version: String,
        loader: LoaderKind,
        loaders: Result<Vec<LoaderVersion>, String>,
    },
    SignInCode {
        code: String,
        url: String,
    },
    SignedIn {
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
