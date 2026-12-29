use serde::{Deserialize, Serialize};

use crate::Library;

/// Prism Launcher component metadata index for Forge and NeoForge.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentIndex {
    pub versions: Vec<ComponentVersion>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentVersion {
    pub version: String,
    pub sha256: String,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub requires: Vec<Requirement>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Requirement {
    pub uid: String,
    #[serde(default)]
    pub equals: Option<String>,
}

/// Processed Forge/NeoForge launch component. ForgeWrapper performs the
/// installer-specific transformations on first launch; the component profile
/// supplies its runtime classpath, installer artifacts and Mojang arguments.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentProfile {
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default)]
    pub maven_files: Vec<Library>,
    pub main_class: String,
    #[serde(default)]
    pub minecraft_arguments: Option<String>,
    /// Prism metadata lists legacy LaunchWrapper tweak classes under `+tweakers`.
    #[serde(default, rename = "+tweakers")]
    pub tweakers: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prism_component_index_with_optional_requirement_versions() {
        let index: ComponentIndex = serde_json::from_str(
            r#"{
                "formatVersion": 1,
                "versions": [{
                    "version": "1.20.4-49.0.19",
                    "sha256": "0123456789abcdef",
                    "recommended": true,
                    "type": "release",
                    "requires": [
                        {"uid": "net.minecraft", "equals": "1.20.4"},
                        {"uid": "org.example.optional"}
                    ]
                }]
            }"#,
        )
        .unwrap();

        assert_eq!(
            index.versions[0].requires[0].equals.as_deref(),
            Some("1.20.4")
        );
        assert_eq!(index.versions[0].requires[1].equals.as_deref(), None);
    }

    #[test]
    fn parses_forgewrapper_profile_fields() {
        let profile: ComponentProfile = serde_json::from_str(
            r#"{
                "mainClass": "io.github.zekerzhayard.forgewrapper.installer.Main",
                "libraries": [],
                "mavenFiles": [{"name": "net.minecraftforge:forge:1.20.4-49.0.19:installer",
                    "downloads": {"artifact": {"url": "https://example.invalid/installer.jar"}}}],
                "minecraftArguments": "--username ${auth_player_name} --launchTarget forge_client"
            }"#,
        )
        .unwrap();

        assert_eq!(
            profile.main_class,
            "io.github.zekerzhayard.forgewrapper.installer.Main"
        );
        assert_eq!(profile.maven_files.len(), 1);
        assert!(profile.tweakers.is_empty());
        assert!(
            profile
                .minecraft_arguments
                .as_deref()
                .unwrap()
                .contains("--launchTarget")
        );
    }

    #[test]
    fn parses_legacy_forge_tweakers() {
        let profile: ComponentProfile = serde_json::from_str(
            r#"{
                "mainClass": "net.minecraft.launchwrapper.Launch",
                "+tweakers": ["cpw.mods.fml.common.launcher.FMLTweaker"]
            }"#,
        )
        .unwrap();

        assert_eq!(profile.main_class, "net.minecraft.launchwrapper.Launch");
        assert_eq!(
            profile.tweakers,
            vec!["cpw.mods.fml.common.launcher.FMLTweaker"]
        );
    }
}
