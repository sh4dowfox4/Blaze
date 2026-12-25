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
    #[serde(default = "default_window_width")]
    pub window_width: f32,
    #[serde(default = "default_window_height")]
    pub window_height: f32,
    #[serde(default)]
    pub background_path: Option<String>,
    #[serde(default = "default_blur")]
    pub background_blur: f32,
    #[serde(default = "default_brightness")]
    pub background_brightness: f32,
    #[serde(default = "default_button_opacity")]
    pub button_opacity: f32,
    #[serde(default = "default_font_size")]
    pub font_size: f32,
    #[serde(default = "default_accent_color")]
    pub accent_color: [u8; 4],
    #[serde(default)]
    pub fullscreen: bool,
}

fn default_memory_mb() -> u32 { 4096 }
fn default_window_width() -> f32 { 1220.0 }
fn default_window_height() -> f32 { 780.0 }
fn default_blur() -> f32 { 0.0 }
fn default_brightness() -> f32 { 0.35 }
fn default_button_opacity() -> f32 { 0.88 }
fn default_font_size() -> f32 { 15.0 }
fn default_accent_color() -> [u8; 4] { [38, 211, 123, 255] }

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema: SETTINGS_SCHEMA,
            concurrency: 32,
            default_memory_mb: 4096,
            language: "en".into(),
            window_width: 1220.0,
            window_height: 780.0,
            background_path: None,
            background_blur: 0.0,
            background_brightness: 0.35,
            button_opacity: 0.88,
            font_size: 15.0,
            accent_color: [38, 211, 123, 255],
            fullscreen: false,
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
