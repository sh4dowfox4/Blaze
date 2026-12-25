//! What the interface knows, updated from core events.

use std::collections::HashMap;

use stl_core::{
    Event, Instance, InstanceFile, LoaderKind, LoaderVersion, Settings, VersionEntry,
    VersionKind,
};

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Screen {
    #[default]
    Instances,
    InstanceDetails,
    SignIn,
    Editor,
    Log,
    Settings,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    Launcher,
    Customization,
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
    SignedIn { name: String, uuid: String },
}

pub struct Job {
    pub stage: &'static str,
    pub result: Option<Result<usize, String>>,
}

#[derive(Default)]
pub struct Editor {
    pub draft: Instance,
    pub filter: String,
    pub snapshots: bool,
}

pub struct Notice {
    pub text: String,
    pub error: bool,
}

#[derive(Default)]
pub struct State {
    pub screen: Screen,
    pub account: Account,
    pub sign_in_error: Option<String>,
    pub settings: Settings,
    pub settings_tab: SettingsTab,
    pub instances: Vec<Instance>,
    pub instance_files: Vec<InstanceFile>,
    pub files_instance: Option<String>,
    pub files_loading: bool,
    pub content_tab: String,
    pub content_search: String,
    pub versions: Vec<VersionEntry>,
    pub versions_error: Option<String>,
    pub versions_offline: bool,
    pub versions_loading: bool,
    /// Loader versions indexed by loader type and Minecraft version.
    pub loaders: HashMap<(LoaderKind, String), Result<Vec<LoaderVersion>, String>>,
    pub selected_instance: Option<String>,
    pub editor: Editor,
    pub job: Option<Job>,
    pub running: Option<String>,
    pub exit_code: Option<Option<i32>>,
    pub notice: Option<Notice>,
    pub confirm_delete: Option<String>,
    pub log_instance_id: Option<String>,
    #[cfg(feature = "test-launch")]
    pub nickname: String,
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.result.is_none())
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
        let error = |text| Some(Notice { text, error: true });
        match event {
            Event::Settings(settings) => self.settings = settings,
            Event::InstanceFiles { instance, files } => {
                self.files_instance = Some(instance);
                self.instance_files = files;
                self.files_loading = false;
            }
            Event::Instances(all) => {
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
                self.screen = Screen::Instances;
            }
            Event::Versions { versions, offline } => {
                self.versions = versions;
                self.versions_offline = offline;
                self.versions_loading = false;
                if self.editor.draft.version.is_empty() {
                    self.editor.draft.version = self.latest_release().unwrap_or("").into();
                }
            }
            Event::VersionsFailed(e) => {
                self.versions_error = Some(e);
                self.versions_loading = false;
            }
            Event::Loaders { game_version, loader, loaders } => {
                self.loaders.insert((loader, game_version), loaders);
            }
            Event::SignInCode { code, url } => self.account = Account::Waiting { code, url },
            Event::SignedIn { name, uuid } => {
                self.account = Account::SignedIn { name, uuid };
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
            Event::JobStarted { .. } => {
                self.job = Some(Job {
                    stage: "Starting",
                    result: None,
                });
                self.notice = None;
                self.screen = Screen::InstanceDetails;
            }
            Event::JobStage(stage) => {
                if let Some(job) = &mut self.job {
                    job.stage = stage;
                }
            }
            Event::JobFinished(result) => {
                if let Some(job) = &mut self.job {
                    job.result = Some(result);
                }
            }
            Event::GameStarted { instance } => {
                self.selected_instance = Some(instance.clone());
                self.log_instance_id = Some(instance.clone());
                self.running = Some(instance);
                self.exit_code = None;
                self.screen = Screen::Log;
            }
            Event::GameExited(code) => {
                self.running = None;
                self.exit_code = Some(code);
            }
            Event::Warning(text) => self.notice = Some(Notice { text, error: false }),
            Event::Error(text) => self.notice = error(text),
        }
    }
}
