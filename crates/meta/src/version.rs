use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::Rule;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Artifact {
    pub path: Option<String>,
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LibraryDownloads {
    pub artifact: Option<Artifact>,
    #[serde(default)]
    pub classifiers: HashMap<String, Artifact>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Extract {
    #[serde(default)]
    pub exclude: Vec<String>,
}

/// Covers both Mojang libraries (`downloads`) and Fabric ones (`url`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Library {
    pub name: String,
    pub downloads: Option<LibraryDownloads>,
    pub url: Option<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub natives: HashMap<String, String>,
    #[serde(default)]
    pub extract: Extract,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ArgumentValue {
    One(String),
    Many(Vec<String>),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Argument {
    Plain(String),
    Conditional {
        rules: Vec<Rule>,
        value: ArgumentValue,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<Argument>,
    #[serde(default)]
    pub jvm: Vec<Argument>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AssetIndexRef {
    pub id: String,
    pub url: String,
    pub sha1: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersion {
    pub component: String,
    pub major_version: u32,
}

impl Default for JavaVersion {
    /// Versions before 1.17 do not have a `javaVersion` field in their
    /// Mojang JSON. They run on Mojang's Java 8 runtime (`jre-legacy`).
    fn default() -> Self {
        Self {
            component: "jre-legacy".into(),
            major_version: 8,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LogFile {
    pub id: String,
    pub url: String,
    pub sha1: String,
    pub size: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LogConfig {
    pub argument: String,
    pub file: LogFile,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Logging {
    pub client: Option<LogConfig>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Downloads {
    #[serde(default)]
    pub client: Option<Artifact>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfo {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub main_class: String,
    #[serde(default)]
    pub asset_index: Option<AssetIndexRef>,
    /// Legacy asset index name used by pre-1.6 versions (`"pre-1.6"`, `"legacy"`).
    #[serde(default)]
    pub assets: Option<String>,
    #[serde(default)]
    pub downloads: Downloads,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default)]
    pub arguments: Arguments,
    /// Pre-1.13 versions describe launch arguments as one shell-like string.
    #[serde(default, rename = "minecraftArguments")]
    pub minecraft_arguments: Option<String>,
    #[serde(default)]
    pub java_version: JavaVersion,
    #[serde(default)]
    pub logging: Logging,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_legacy_version_json_without_modern_fields() {
        let info: VersionInfo = serde_json::from_str(
            r#"{
                "id":"1.12.2","type":"release",
                "mainClass":"net.minecraft.client.main.Main",
                "minecraftArguments":"--username ${auth_player_name} --gameDir ${game_directory}",
                "downloads":{"client":{"url":"https://example.invalid/client.jar"}},
                "libraries":[{"name":"org.lwjgl.lwjgl:lwjgl:2.9.4"}]
            }"#,
        )
        .unwrap();

        assert_eq!(info.java_version.component, "jre-legacy");
        assert_eq!(info.java_version.major_version, 8);
        assert!(info.asset_index.is_none());
        assert!(info.arguments.game.is_empty());
        assert!(info.arguments.jvm.is_empty());
        assert!(
            info.minecraft_arguments
                .as_deref()
                .is_some_and(|args| args.contains("--username"))
        );
        assert!(info.downloads.client.is_some());
    }
}
