/// Upstream base URLs. Replaceable so tests can run against a mock server.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub version_manifest: String,
    pub resources: String,
    /// Mojang library repository, also the default repo for legacy version JSONs.
    pub libraries: String,
    pub fabric: String,
    pub fabric_maven: String,
    pub java_runtimes: String,
    pub loader_meta: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            version_manifest: "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json".into(),
            resources: "https://resources.download.minecraft.net".into(),
            libraries: "https://libraries.minecraft.net/".into(),
            fabric: "https://meta.fabricmc.net/v2".into(),
            fabric_maven: "https://maven.fabricmc.net/".into(),
            java_runtimes: "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json".into(),
            loader_meta: "https://meta.prismlauncher.org/v1".into(),
        }
    }
}
