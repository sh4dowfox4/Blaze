use std::path::PathBuf;
use serde::{Deserialize, Serialize};
use stl_auth::{AuthEndpoints, TokenStore};
use stl_meta::{Endpoints, Platform};

pub(crate) const SETTINGS_SCHEMA: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema: u32,
    pub concurrency: usize,
    #[serde(default = "default_memory_mb")]
    pub default_memory_mb: u32,
    #[serde(default)]
    pub language: String,
    /// RGB accent color chosen in launcher settings.
    #[serde(default = "default_accent_color")]
    pub accent_color: [u8; 3],
    /// Directory containing all launcher instances. Empty means `<data_dir>/instances`.
    #[serde(default)]
    pub instances_directory: String,
}

fn default_memory_mb() -> u32 { 4096 }
fn default_accent_color() -> [u8; 3] { [38, 211, 123] }

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema: SETTINGS_SCHEMA,
            concurrency: 32,
            default_memory_mb: 4096,
            language: "en".into(),
            accent_color: default_accent_color(),
            instances_directory: String::new(),
        }
    }
}

/// Start-up configuration. Everything except `data_dir` has a production
/// default; tests replace endpoints with a mock server.
pub struct Config {
    pub data_dir: PathBuf,
    pub endpoints: Endpoints,
    pub auth: AuthEndpoints,
    pub tokens: TokenStore,
    pub platform: Platform,
    pub allow_http: bool,
}

impl Config {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            endpoints: Endpoints::default(),
            auth: AuthEndpoints::default(),
            tokens: TokenStore::Keyring,
            platform: Platform::current(),
            allow_http: false,
        }
    }
}
