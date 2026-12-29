use serde::{Deserialize, Serialize};
use std::path::PathBuf;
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
    /// Home screen instance layout: `list` or `tiles`.
    #[serde(default = "default_home_instance_view")]
    pub home_instance_view: String,
    /// Launcher interface style: `blaze` (default) or `prism`.
    #[serde(default = "default_ui_style")]
    pub ui_style: String,
    /// Optional default Java executable path. Empty means automatic Blaze-managed Java.
    #[serde(default)]
    pub default_java_path: String,
    /// Enable smooth UI transitions and control animations (can be disabled for low-end PCs).
    #[serde(default = "default_animations_enabled")]
    pub animations_enabled: bool,
    /// Saved offline nickname when playing without a Microsoft account.
    #[serde(default)]
    pub offline_username: String,
    /// Optional custom background image path for the launcher UI.
    #[serde(default)]
    pub background_image_path: String,
    /// Gaussian blur sigma applied to the custom background image (0..=24).
    #[serde(default)]
    pub background_blur: f32,
    /// Dark dimming overlay opacity over the custom background image (0.0..=0.9).
    #[serde(default = "default_background_dim")]
    pub background_dim: f32,
    /// Preferred Java distribution for custom downloads (`mojang`, `temurin`, `zulu`, `liberica`).
    #[serde(default = "default_java_distribution")]
    pub java_distribution: String,
    /// Preferred Java major version for custom downloads (`8`, `11`, `17`, `21`).
    #[serde(default = "default_java_version")]
    pub java_version: u8,
    /// Preferred JVM flavor for custom downloads (`hotspot`, `openj9`, `graalvm`).
    #[serde(default = "default_java_vm")]
    pub java_vm: String,
    /// Default garbage collector for new instances (`auto`, `g1gc`, `zgc`, `zgc_gen`, `shenandoah`, `parallel`, `serial`, `cms`).
    #[serde(default = "default_gc")]
    pub default_gc: String,
    /// Default wrapper/runner command prepended to Java (e.g. `gamemoderun`, `mangohud`).
    #[serde(default)]
    pub default_wrapper_command: String,
}

fn default_memory_mb() -> u32 {
    4096
}
fn default_accent_color() -> [u8; 3] {
    [255, 146, 36]
}
fn default_home_instance_view() -> String {
    "list".into()
}
fn default_ui_style() -> String {
    "blaze".into()
}
fn default_animations_enabled() -> bool {
    true
}
fn default_background_dim() -> f32 {
    0.45
}
fn default_java_distribution() -> String {
    "mojang".into()
}
fn default_java_version() -> u8 {
    21
}
fn default_java_vm() -> String {
    "hotspot".into()
}
fn default_gc() -> String {
    "auto".into()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema: SETTINGS_SCHEMA,
            concurrency: 32,
            default_memory_mb: 4096,
            language: "en".into(),
            accent_color: default_accent_color(),
            instances_directory: String::new(),
            home_instance_view: default_home_instance_view(),
            ui_style: default_ui_style(),
            default_java_path: String::new(),
            animations_enabled: default_animations_enabled(),
            offline_username: String::new(),
            background_image_path: String::new(),
            background_blur: 0.0,
            background_dim: default_background_dim(),
            java_distribution: default_java_distribution(),
            java_version: default_java_version(),
            java_vm: default_java_vm(),
            default_gc: default_gc(),
            default_wrapper_command: String::new(),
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

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn missing_home_view_defaults_to_list_for_existing_settings_files() {
        let settings: Settings = serde_json::from_str(
            r#"{"schema":1,"concurrency":32,"default_memory_mb":4096,"language":"en","accent_color":[38,211,123],"instances_directory":""}"#,
        )
        .expect("older settings should still deserialize");

        assert_eq!(settings.home_instance_view, "list");
        assert_eq!(settings.ui_style, "blaze");
    }
}
