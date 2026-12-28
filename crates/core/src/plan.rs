//! The cached result of resolving an instance: every file and argument needed
//! to start it, with no further metadata lookups.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use stl_fetch::Item;
use stl_java::Link;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Native {
    pub jar: PathBuf,
    pub exclude: Vec<String>,
}

/// A named copy of a hashed asset object for legacy version layouts
/// (`assets/virtual/<index>` and `<game_dir>/resources`).
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct AssetCopy {
    pub source: PathBuf,
    pub dest: PathBuf,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct LaunchPlan {
    /// Changes whenever the instance, its version or the launcher changes.
    pub key: String,
    pub files: Vec<Item>,
    pub dirs: Vec<PathBuf>,
    pub links: Vec<Link>,
    pub natives: Vec<Native>,
    #[serde(default)]
    pub asset_copies: Vec<AssetCopy>,
    pub natives_dir: PathBuf,
    pub classpath: Vec<PathBuf>,
    pub java: PathBuf,
    #[serde(default)]
    pub java_major: u32,
    pub main_class: String,
    /// Templates that may contain `${placeholders}`.
    pub jvm_args: Vec<String>,
    pub game_args: Vec<String>,
    pub version_type: String,
    pub asset_index: String,
    /// Directory exposed as `${game_assets}` for legacy virtual asset indexes.
    #[serde(default)]
    pub game_assets: Option<PathBuf>,
}
