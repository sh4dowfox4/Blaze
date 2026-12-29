//! Turns an instance into a [`LaunchPlan`].

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use stl_fetch::{
    Item, is_plain_name, is_sha1, read_json, read_json_async, safe_join, sha1_bytes,
    write_json_async,
};
use stl_meta::version::Artifact;
use stl_meta::{
    AssetIndex, ComponentIndex, ComponentProfile, Coordinate, Endpoints, FabricProfile, Library,
    MetaCache, Platform, VersionEntry, VersionInfo, VersionManifest, allowed, merge,
};

use crate::instance::{Instance, Loader, LoaderKind, LoaderVersion};
use crate::layout::Layout;
use crate::plan::{AssetCopy, LaunchPlan, Native};

#[derive(Clone)]
pub(crate) struct Planner {
    pub layout: Layout,
    pub cache: MetaCache,
    pub endpoints: Endpoints,
    pub platform: Platform,
}

const MANIFEST: &str = "version_manifest.json";

fn plan_cache_key(
    instance: &Instance,
    effective_java: Option<&Path>,
    effective_gc: &str,
    effective_vm: &str,
    entry_sha1: &str,
    platform: Platform,
    root: &Path,
) -> Result<String> {
    Ok(sha1_bytes(&serde_json::to_vec(&serde_json::json!([
        &instance.id,
        &instance.version,
        &instance.loader,
        instance.memory_mb,
        effective_java,
        effective_gc,
        effective_vm,
        &instance.jvm_args,
        instance.window_width,
        instance.window_height,
        instance.fullscreen,
        entry_sha1,
        platform.os,
        platform.arch,
        root,
        env!("CARGO_PKG_VERSION"),
        // Invalidate plans made before component libraries were kept in
        // the Maven tree and deduplicated against base libraries.
        "component-libraries-maven-layout-v2-java-major-v5-gc-vm-legacy-v4-net-timeouts-v1",
    ]))?))
}

impl Planner {
    /// The version list and whether it came from the offline cache.
    pub async fn versions(&self) -> Result<(Vec<VersionEntry>, bool)> {
        let url = &self.endpoints.version_manifest;
        let (mut manifest, offline): (VersionManifest, _) =
            self.cache.latest(url, MANIFEST).await?;
        // Filter in place: avoids allocating a second vector for every entry.
        manifest.versions.retain(|version| version.supported());
        Ok((manifest.versions, offline))
    }

    /// Supported Minecraft version IDs for a given loader (empty for `Vanilla`, which supports all).
    pub async fn loader_game_versions(&self, kind: LoaderKind) -> Result<Vec<String>> {
        match kind {
            LoaderKind::Vanilla => Ok(Vec::new()),
            LoaderKind::Fabric => {
                #[derive(serde::Deserialize)]
                struct FabricGame {
                    version: String,
                }
                let url = format!("{}/versions/game", self.endpoints.fabric);
                let (list, _): (Vec<FabricGame>, _) =
                    self.cache.latest(&url, "fabric/games.json").await?;
                Ok(list.into_iter().map(|g| g.version).collect())
            }
            LoaderKind::Forge | LoaderKind::NeoForge => {
                let uid = kind
                    .prism_uid()
                    .expect("Forge and NeoForge have Prism metadata UIDs");
                let base_url = self.endpoints.loader_meta.trim_end_matches('/');
                let url = format!("{base_url}/{uid}/index.json");
                let name = format!("components/{uid}/index.json");
                let (index, _): (ComponentIndex, _) = self.cache.latest(&url, &name).await?;
                let mut seen = HashSet::with_capacity(index.versions.len());
                let mut out = Vec::with_capacity(index.versions.len());
                for item in index.versions {
                    for req in item.requires {
                        if req.uid == "net.minecraft"
                            && let Some(mc) = req.equals
                            && seen.insert(mc.clone())
                        {
                            out.push(mc);
                        }
                    }
                }
                Ok(out)
            }
            LoaderKind::Horizon => {
                let cache_path = self.layout.meta().join("horizon/games.json");
                let mut seen = HashSet::with_capacity(8);
                let mut versions: Vec<String> = Vec::with_capacity(8);
                let push = |value: String, seen: &mut HashSet<String>, out: &mut Vec<String>| {
                    let value = value.trim().to_owned();
                    if is_plain_name(&value)
                        && crate::horizon::game_version_offered(&value)
                        && seen.insert(value.clone())
                    {
                        out.push(value);
                    }
                };
                let client = self.cache.client.inner();

                // Rolling Nightly pinned Minecraft version.
                if let Some(version) = fetch_horizon_lock_version(
                    client,
                    "https://raw.githubusercontent.com/horizon-rust/horizon/main/research-lock.json",
                )
                .await
                {
                    push(version, &mut seen, &mut versions);
                }

                // Latest stable release pins the previous supported version (26.3).
                if let Some(tag) = fetch_latest_horizon_stable_tag(client).await {
                    let url = format!(
                        "https://raw.githubusercontent.com/horizon-rust/horizon/{tag}/research-lock.json"
                    );
                    if let Some(version) = fetch_horizon_lock_version(client, &url).await {
                        push(version, &mut seen, &mut versions);
                    }
                }

                // Locally installed builds, including version-specific builds.
                // Directory walking and JSON reads are blocking, so keep them off
                // the async worker threads.
                let horizon_dir = self.layout.root().join("horizon");
                let (_, mut versions) = tokio::task::spawn_blocking(move || {
                    collect_local_horizon_versions(&horizon_dir, 0, &mut seen, &mut versions);
                    (seen, versions)
                })
                .await?;
                versions.retain(|version| crate::horizon::game_version_offered(version));

                if !versions.is_empty() {
                    versions.sort_by(|a, b| parse_mc_version_key(b).cmp(&parse_mc_version_key(a)));
                    let _ = write_json_async(&cache_path, &versions).await;
                    return Ok(versions);
                }

                if let Ok(mut cached) = read_json_async::<Vec<String>>(&cache_path).await {
                    cached.retain(|version| crate::horizon::game_version_offered(version));
                    if !cached.is_empty() {
                        return Ok(cached);
                    }
                }

                // Last resort: scan release names for Minecraft versions.
                let api = "https://api.github.com/repos/horizon-rust/horizon/releases?per_page=30";
                let response = self
                    .cache
                    .client
                    .inner()
                    .get(api)
                    .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .timeout(std::time::Duration::from_secs(15))
                    .send()
                    .await
                    .context("failed to query Horizon GitHub releases")?
                    .error_for_status()
                    .context("Horizon GitHub API returned an error")?;
                let releases: serde_json::Value = response
                    .json()
                    .await
                    .context("invalid JSON from Horizon GitHub API")?;
                let versions = extract_horizon_mc_versions(&releases);
                if versions.is_empty() {
                    bail!("no supported Minecraft versions found in Horizon GitHub releases");
                }
                let _ = write_json_async(&cache_path, &versions).await;
                Ok(versions)
            }
        }
    }

    /// Available loader builds for the selected Minecraft version.
    pub async fn loader_versions(
        &self,
        kind: LoaderKind,
        game_version: &str,
    ) -> Result<Vec<LoaderVersion>> {
        if !is_plain_name(game_version) {
            bail!("invalid Minecraft version");
        }
        match kind {
            LoaderKind::Fabric => {
                let url = format!("{}/versions/loader/{game_version}", self.endpoints.fabric);
                let name = format!("fabric/loaders-{game_version}.json");
                let (list, _): (Vec<stl_meta::FabricLoader>, _) =
                    self.cache.latest(&url, &name).await?;
                let versions = list
                    .into_iter()
                    .map(|item| LoaderVersion {
                        version: item.loader.version,
                        recommended: item.loader.stable,
                        channel: Some(
                            if item.loader.stable {
                                "stable"
                            } else {
                                "preview"
                            }
                            .into(),
                        ),
                        sha256: None,
                    })
                    .collect();
                Ok(versions)
            }
            LoaderKind::Forge | LoaderKind::NeoForge => {
                let uid = kind
                    .prism_uid()
                    .expect("Forge and NeoForge have Prism metadata UIDs");
                let base_url = self.endpoints.loader_meta.trim_end_matches('/');
                let url = format!("{base_url}/{uid}/index.json");
                let name = format!("components/{uid}/index.json");
                let (index, _): (ComponentIndex, _) = self.cache.latest(&url, &name).await?;
                let mut versions = Vec::with_capacity(index.versions.len());
                for item in index.versions {
                    if item.requires.iter().any(|requirement| {
                        requirement.uid == "net.minecraft"
                            && requirement.equals.as_deref() == Some(game_version)
                    }) {
                        versions.push(LoaderVersion {
                            version: item.version,
                            recommended: item.recommended,
                            channel: item.kind,
                            sha256: Some(item.sha256),
                        });
                    }
                }
                Ok(versions)
            }
            LoaderKind::Vanilla | LoaderKind::Horizon => Ok(Vec::new()),
        }
    }

    async fn component_profile(
        &self,
        kind: LoaderKind,
        game_version: &str,
        loader_version: &str,
    ) -> Result<ComponentProfile> {
        let uid = kind
            .prism_uid()
            .context("component profile requested for a non-component loader")?;
        if !is_plain_name(loader_version) {
            bail!("invalid loader version");
        }
        let base_url = self.endpoints.loader_meta.trim_end_matches('/');
        let index_url = format!("{base_url}/{uid}/index.json");
        let index_name = format!("components/{uid}/index.json");
        let (index, _): (ComponentIndex, _) = self.cache.latest(&index_url, &index_name).await?;
        // Precompute once instead of allocating a formatted string for every
        // candidate profile in the index.
        let full_version = format!("{game_version}-{loader_version}");
        let entry = index
            .versions
            .into_iter()
            .find(|item| {
                (item.version == loader_version || item.version == full_version)
                    && item.requires.iter().any(|requirement| {
                        requirement.uid == "net.minecraft"
                            && requirement.equals.as_deref() == Some(game_version)
                    })
            })
            .with_context(|| {
                format!("{uid} {loader_version} is not available for Minecraft {game_version}")
            })?;
        let profile_version = entry.version.clone();
        let profile_url = format!("{base_url}/{uid}/{profile_version}.json");
        let name = format!("components/{uid}/{profile_version}.json");
        self.cache
            .pinned_sha256(&profile_url, &name, &entry.sha256)
            .await
    }

    /// Looks in the cached list first so that launching needs no network.
    async fn entry(&self, id: &str, refresh: bool) -> Result<VersionEntry> {
        let url = &self.endpoints.version_manifest;
        if !refresh {
            let manifest: VersionManifest = self.cache.cached(url, MANIFEST).await?;
            if let Some(v) = manifest.versions.into_iter().find(|v| v.id == id) {
                return Ok(v);
            }
        }
        let (versions, _) = self.versions().await?;
        versions
            .into_iter()
            .find(|v| v.id == id)
            .with_context(|| format!("unknown version {id}"))
    }

    pub async fn plan(
        &self,
        instance: &Instance,
        default_java: Option<&Path>,
        default_gc: &str,
        default_vm: &str,
        refresh: bool,
    ) -> Result<LaunchPlan> {
        let entry = self.entry(&instance.version, refresh).await?;
        if !entry.supported() || !is_plain_name(&entry.id) {
            bail!("version {} is not supported", entry.id);
        }
        let effective_java = instance
            .java_path
            .as_deref()
            .or_else(|| default_java.filter(|p| p.is_file()));
        let effective_gc = instance
            .gc
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_gc);
        let effective_vm = instance
            .java_vm
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_vm);
        let key = plan_cache_key(
            instance,
            effective_java,
            effective_gc,
            effective_vm,
            &entry.sha1,
            self.platform,
            self.layout.root(),
        )?;
        let cache_path = self.layout.plan(&instance.id);
        if !refresh
            && let Ok(plan) = read_json_async::<LaunchPlan>(&cache_path).await
            && plan.key == key
            && plan
                .files
                .iter()
                .all(|f| f.dest.starts_with(self.layout.root()))
        {
            return Ok(plan);
        }
        let plan = self
            .build(
                instance,
                effective_java,
                effective_gc,
                effective_vm,
                &entry,
                key,
                refresh,
            )
            .await?;
        write_json_async(&cache_path, &plan).await?;
        Ok(plan)
    }

    async fn version_info(&self, instance: &Instance, entry: &VersionEntry) -> Result<VersionInfo> {
        let name = format!("versions/{}.json", entry.id);
        let base: VersionInfo = self.cache.pinned(&entry.url, &name, &entry.sha1).await?;
        let Loader::Fabric { version } = &instance.loader else {
            return Ok(base);
        };
        if !is_plain_name(version) {
            bail!("invalid loader version");
        }
        let url = format!(
            "{}/versions/loader/{}/{version}/profile/json",
            self.endpoints.fabric, entry.id,
        );
        let name = format!("fabric/{}-{version}.json", entry.id);
        let profile: FabricProfile = self.cache.cached(&url, &name).await?;
        merge(base, profile)
    }

    /// A vanilla library may be stored by hash because Mojang's classpath
    /// points directly at the resulting object file.
    fn library_item(&self, artifact: &Artifact, fallback: &str) -> Result<Item> {
        let dest = match &artifact.sha1 {
            Some(sha1) if is_sha1(sha1) => self.layout.object(sha1, "jar"),
            Some(_) => bail!("invalid SHA-1 in metadata"),
            None => {
                let path = artifact.path.as_deref().unwrap_or(fallback);
                safe_join(&self.layout.store().join("maven"), path)?
            }
        };
        Ok(Item::new(
            artifact.url.clone(),
            dest,
            artifact.sha1.clone(),
            artifact.size,
            false,
        ))
    }

    /// Forge/NeoForge libraries must keep their Maven coordinates on disk.
    /// ForgeWrapper scans `forgewrapper.librariesDir` and puts modular jars
    /// (notably bootstraplauncher) on the module path. If the same component
    /// library is also put in the hash-object store, Java sees two different
    /// paths to the same module: one on the module path and another on the
    /// class path, which aborts BootstrapLauncher. Keeping one canonical
    /// Maven path makes both paths resolve to the exact same file.
    fn component_library_item(&self, artifact: &Artifact, fallback: &str) -> Result<Item> {
        let path = artifact
            .path
            .as_deref()
            .unwrap_or(fallback)
            .trim_start_matches('/');
        let dest = safe_join(&self.layout.store().join("maven"), path)?;
        Ok(Item::new(
            artifact.url.clone(),
            dest,
            artifact.sha1.clone(),
            artifact.size,
            false,
        ))
    }

    fn add_library(
        &self,
        library: &Library,
        files: &mut Vec<Item>,
        classpath: &mut Vec<PathBuf>,
        natives: &mut Vec<Native>,
    ) -> Result<()> {
        if !allowed(&library.rules, self.platform) {
            return Ok(());
        }
        let coordinate = Coordinate::parse(&library.name)?;
        let Some(downloads) = &library.downloads else {
            // Legacy (pre-1.9) version JSONs describe libraries as Maven
            // coordinates without `downloads`. Old LWJGL 2 entries use the
            // `natives` map to select a classifier-only native artifact.
            let repo = library.url.as_deref().unwrap_or(&self.endpoints.libraries);
            if !library.natives.is_empty() {
                if let Some(classifier) = library.natives.get(self.platform.os) {
                    let classifier = classifier.replace("${arch}", "64");
                    let artifact_name = match library.name.split_once('@') {
                        Some((base, ext)) => format!("{base}:{classifier}@{ext}"),
                        None => format!("{}:{classifier}", library.name),
                    };
                    let native_coordinate = Coordinate::parse(&artifact_name)?;
                    let path = native_coordinate.path();
                    let artifact = Artifact {
                        url: format!("{}/{path}", repo.trim_end_matches('/')),
                        path: Some(path.clone()),
                        sha1: library.sha1.clone(),
                        size: library.size,
                    };
                    let item = self.library_item(&artifact, &path)?;
                    natives.push(Native {
                        jar: item.dest.clone(),
                        exclude: library.extract.exclude.clone(),
                    });
                    files.push(item);
                }
                return Ok(());
            }
            let path = coordinate.path();
            let artifact = Artifact {
                url: format!("{}/{path}", repo.trim_end_matches('/')),
                path: Some(path.clone()),
                sha1: library.sha1.clone(),
                size: library.size,
            };
            let item = self.library_item(&artifact, &path)?;
            classpath.push(item.dest.clone());
            files.push(item);
            return Ok(());
        };
        if let Some(artifact) = &downloads.artifact {
            let item = self.library_item(artifact, &coordinate.path())?;
            classpath.push(item.dest.clone());
            files.push(item);
        }
        if let Some(classifier) = library.natives.get(self.platform.os) {
            let classifier = classifier.replace("${arch}", "64");
            let artifact = downloads
                .classifiers
                .get(&classifier)
                .with_context(|| format!("{} has no {classifier}", library.name))?;
            let fallback = format!(
                "natives/{classifier}-{}",
                coordinate.path().replace('/', "-")
            );
            let item = self.library_item(artifact, &fallback)?;
            natives.push(Native {
                jar: item.dest.clone(),
                exclude: library.extract.exclude.clone(),
            });
            files.push(item);
        }
        Ok(())
    }

    fn add_component_library(
        &self,
        library: &Library,
        files: &mut Vec<Item>,
        classpath: &mut Vec<PathBuf>,
        natives: &mut Vec<Native>,
    ) -> Result<()> {
        if !allowed(&library.rules, self.platform) {
            return Ok(());
        }

        let coordinate = Coordinate::parse(&library.name)?;
        let fallback = coordinate.path();
        let repo = library.url.as_deref().unwrap_or(&self.endpoints.libraries);

        if let Some(downloads) = &library.downloads {
            if let Some(artifact) = &downloads.artifact {
                let item = self.component_library_item(artifact, &fallback)?;
                if !classpath.contains(&item.dest) {
                    classpath.push(item.dest.clone());
                }
                files.push(item);
            }

            if let Some(classifier) = library.natives.get(self.platform.os) {
                let classifier = classifier.replace("${arch}", "64");
                let artifact = downloads
                    .classifiers
                    .get(&classifier)
                    .with_context(|| format!("{} has no {classifier}", library.name))?;
                let native_fallback =
                    format!("natives/{classifier}-{}", fallback.replace('/', "-"));
                let item = self.component_library_item(artifact, &native_fallback)?;
                natives.push(Native {
                    jar: item.dest.clone(),
                    exclude: library.extract.exclude.clone(),
                });
                files.push(item);
            }
        } else if !library.natives.is_empty() {
            if let Some(classifier) = library.natives.get(self.platform.os) {
                let classifier = classifier.replace("${arch}", "64");
                let artifact_name = match library.name.split_once('@') {
                    Some((base, ext)) => format!("{base}:{classifier}@{ext}"),
                    None => format!("{}:{classifier}", library.name),
                };
                let native_coordinate = Coordinate::parse(&artifact_name)?;
                let path = native_coordinate.path();
                let item = Item::new(
                    format!("{}/{path}", repo.trim_end_matches('/')),
                    safe_join(&self.layout.store().join("maven"), &path)?,
                    library.sha1.clone(),
                    library.size,
                    false,
                );
                natives.push(Native {
                    jar: item.dest.clone(),
                    exclude: library.extract.exclude.clone(),
                });
                files.push(item);
            }
        } else {
            let url = format!("{}/{fallback}", repo.trim_end_matches('/'));
            let item = Item::new(
                url,
                safe_join(&self.layout.store().join("maven"), &fallback)?,
                library.sha1.clone(),
                library.size,
                false,
            );
            if !classpath.contains(&item.dest) {
                classpath.push(item.dest.clone());
            }
            files.push(item);
        }
        Ok(())
    }

    async fn build(
        &self,
        instance: &Instance,
        effective_java: Option<&Path>,
        effective_gc: &str,
        effective_vm: &str,
        entry: &VersionEntry,
        key: String,
        refresh: bool,
    ) -> Result<LaunchPlan> {
        let info = self.version_info(instance, entry).await?;
        let component = match &instance.loader {
            Loader::Forge { version } => Some(
                self.component_profile(LoaderKind::Forge, &entry.id, version)
                    .await?,
            ),
            Loader::NeoForge { version } => Some(
                self.component_profile(LoaderKind::NeoForge, &entry.id, version)
                    .await?,
            ),
            _ => None,
        };
        let component_keys: HashSet<String> = if let Some(profile) = &component {
            let mut keys = HashSet::with_capacity(profile.libraries.len());
            for library in &profile.libraries {
                if allowed(&library.rules, self.platform) {
                    keys.insert(Coordinate::parse(&library.name)?.key());
                }
            }
            keys
        } else {
            HashSet::new()
        };
        let library_slots = info.libraries.len()
            + component
                .as_ref()
                .map_or(0, |profile| profile.libraries.len());
        let mut files = Vec::with_capacity(library_slots + 8);
        let mut classpath = Vec::with_capacity(library_slots + 1);
        let mut natives = Vec::with_capacity(library_slots.min(16));
        for library in &info.libraries {
            if !component_keys.is_empty()
                && component_keys.contains(&Coordinate::parse(&library.name)?.key())
            {
                continue;
            }
            if component.is_some() {
                // Keep vanilla libraries in the canonical Maven layout too so
                // ForgeWrapper / BootstrapLauncher finds every dependency on Windows.
                self.add_component_library(library, &mut files, &mut classpath, &mut natives)?;
            } else {
                self.add_library(library, &mut files, &mut classpath, &mut natives)?;
            }
        }
        if let Some(profile) = &component {
            for library in &profile.libraries {
                self.add_component_library(library, &mut files, &mut classpath, &mut natives)?;
            }
        }

        let client_artifact = info
            .downloads
            .client
            .as_ref()
            .context("version metadata has no client download")?;
        let client = self.library_item(client_artifact, &format!("client/{}.jar", info.id))?;
        classpath.push(client.dest.clone());
        files.push(client.clone());

        let mut installer_jar: Option<PathBuf> = None;
        if let Some(profile) = &component {
            for library in &profile.maven_files {
                let coordinate = Coordinate::parse(&library.name)?;
                let Some(artifact) = library
                    .downloads
                    .as_ref()
                    .and_then(|downloads| downloads.artifact.as_ref())
                else {
                    continue;
                };
                // ForgeWrapper installs into a Maven-layout directory. These
                // metadata files must therefore keep their coordinate paths
                // even when Prism provides a SHA-1 checksum.
                let fallback = coordinate.path();
                let maven_path = artifact.path.as_deref().unwrap_or(&fallback);
                let dest = safe_join(&self.layout.store().join("maven"), maven_path)?;
                let item = Item::new(
                    artifact.url.clone(),
                    dest,
                    artifact.sha1.clone(),
                    artifact.size,
                    false,
                );
                if library.name.ends_with(":installer") || artifact.url.ends_with("-installer.jar")
                {
                    installer_jar = Some(item.dest.clone());
                }
                files.push(item);
            }
            if profile
                .main_class
                .to_ascii_lowercase()
                .contains("forgewrapper")
                && installer_jar.is_none()
            {
                bail!(
                    "{} component profile does not include an installer artifact",
                    instance.loader.kind().prism_uid().unwrap_or("mod loader")
                );
            }
        }

        // Assets keep the layout the game expects, which is hash addressed.
        // Legacy indexes additionally need named copies without hashes.
        let mut asset_index_name = info.assets.clone().unwrap_or_default();
        let mut asset_copies = Vec::new();
        let mut game_assets: Option<PathBuf> = None;
        if let Some(index) = &info.asset_index {
            if !is_plain_name(&index.id) {
                bail!("invalid asset index id");
            }
            let name = format!("assets/{}.json", index.id);
            let assets: AssetIndex = self.cache.pinned(&index.url, &name, &index.sha1).await?;
            if assets.is_virtual || assets.map_to_resources {
                asset_copies.reserve(assets.objects.len());
            }
            files.push(Item::new(
                index.url.clone(),
                self.layout
                    .assets()
                    .join("indexes")
                    .join(format!("{}.json", index.id)),
                Some(index.sha1.clone()),
                Some(index.size),
                false,
            ));
            let resources_dir = self.layout.instance(&instance.id).join("resources");
            let virtual_dir = self.layout.assets().join("virtual").join(&index.id);
            if assets.is_virtual {
                game_assets = Some(virtual_dir.clone());
            }
            for (asset_name, object) in assets.objects {
                let hash = object.hash;
                if !is_sha1(&hash) {
                    bail!("invalid asset hash");
                }
                let object_path = self
                    .layout
                    .assets()
                    .join("objects")
                    .join(&hash[..2])
                    .join(&hash);
                files.push(Item::new(
                    format!("{}/{}/{hash}", self.endpoints.resources, &hash[..2]),
                    object_path.clone(),
                    Some(hash),
                    Some(object.size),
                    false,
                ));
                if assets.is_virtual {
                    asset_copies.push(AssetCopy {
                        source: object_path.clone(),
                        dest: safe_join(&virtual_dir, &asset_name)?,
                    });
                }
                if assets.map_to_resources {
                    asset_copies.push(AssetCopy {
                        source: object_path.clone(),
                        dest: safe_join(&resources_dir, &asset_name)?,
                    });
                }
            }
            asset_index_name = index.id.clone();
        } else if asset_index_name.is_empty() {
            asset_index_name = "legacy".to_owned();
        }

        let mut jvm_args = Vec::with_capacity(16);
        jvm_args.push(format!("-Xmx{}M", instance.memory_mb));
        // Some mods issue blocking HttpURLConnection requests during startup
        // without their own timeouts. If the remote host is unreachable, the
        // OS TCP timeout can stall mod loading behind the loading screen for
        // minutes, so cap the defaults for every instance.
        jvm_args.push("-Dsun.net.client.defaultConnectTimeout=5000".to_owned());
        jvm_args.push("-Dsun.net.client.defaultReadTimeout=15000".to_owned());
        let selected_jvm = crate::args::select(&info.arguments.jvm, self.platform);
        if selected_jvm.is_empty() {
            // Pre-1.13 version JSONs do not publish JVM arguments.
            jvm_args.extend(legacy_jvm_args());
        } else {
            jvm_args.extend(selected_jvm);
        }
        let (main_class, mut game_args) = if let Some(profile) = &component {
            if let Some(installer) = installer_jar.as_ref() {
                jvm_args.push(format!(
                    "-Dforgewrapper.librariesDir={}",
                    self.layout.store().join("maven").display()
                ));
                jvm_args.push(format!("-Dforgewrapper.installer={}", installer.display()));
                jvm_args.push(format!(
                    "-Dforgewrapper.minecraft={}",
                    client.dest.display()
                ));
            }
            let arguments = match profile.minecraft_arguments.as_deref() {
                Some(arguments) => arguments,
                None => info
                    .minecraft_arguments
                    .as_deref()
                    .context("component profile has no Minecraft arguments")?,
            };
            let args = crate::args::split(arguments)?;
            (profile.main_class.clone(), args)
        } else if !info.arguments.game.is_empty() {
            (
                info.main_class.clone(),
                crate::args::select(&info.arguments.game, self.platform),
            )
        } else if let Some(arguments) = info.minecraft_arguments.as_deref() {
            (info.main_class.clone(), crate::args::split(arguments)?)
        } else {
            bail!("version {} has no launch arguments", info.id);
        };
        replace_game_argument(
            &mut game_args,
            "--width",
            Some(instance.window_width.to_string()),
        );
        replace_game_argument(
            &mut game_args,
            "--height",
            Some(instance.window_height.to_string()),
        );
        replace_game_argument(
            &mut game_args,
            "--fullscreen",
            instance.fullscreen.then(String::new),
        );
        if let Some(profile) = &component {
            // Legacy Forge/NeoForge profiles run LaunchWrapper directly and
            // declare their tweak classes separately from minecraftArguments.
            for tweaker in &profile.tweakers {
                let tweaker = tweaker.trim();
                if !tweaker.is_empty() && !game_args.iter().any(|arg| arg == tweaker) {
                    game_args.push("--tweakClass".to_owned());
                    game_args.push(tweaker.to_owned());
                }
            }
        }
        if let Some(log) = &info.logging.client {
            if !is_sha1(&log.file.sha1) {
                bail!("invalid log configuration hash");
            }
            let dest = self.layout.object(&log.file.sha1, "xml");
            jvm_args.push(log.argument.replace("${path}", &dest.to_string_lossy()));
            files.push(Item::new(
                log.file.url.clone(),
                dest,
                Some(log.file.sha1.clone()),
                Some(log.file.size),
                false,
            ));
        }
        let required_java_major = info.java_version.major_version.min(u8::MAX as u32) as u8;
        // If using the global Default Java (no per-instance override) and its major
        // version does not match what this Minecraft version requires, fall back to
        // Mojang's managed runtime (e.g. Java 17 for MC 1.20.1 Forge JarSplitter).
        let chosen_java = effective_java.filter(|path| {
            if instance.java_path.is_some() {
                return true;
            }
            match crate::gc::infer_java_major_from_path(path) {
                Some(found) => found == required_java_major,
                None => true,
            }
        });
        let inferred_java_major = chosen_java
            .and_then(crate::gc::infer_java_major_from_path)
            .unwrap_or(required_java_major);
        jvm_args.extend(crate::gc::gc_jvm_args(
            effective_gc,
            inferred_java_major,
            effective_vm,
        ));
        jvm_args.extend(crate::args::split(&instance.jvm_args)?);

        let (mut dirs, mut links) = (Vec::new(), Vec::new());
        let java = match chosen_java {
            Some(path) => path.to_path_buf(),
            None => {
                let component = &info.java_version.component;
                let java_dir = self.layout.java();
                let runtime = stl_java::runtime_files(
                    &self.cache,
                    &self.endpoints,
                    self.platform,
                    component,
                    &java_dir,
                    refresh,
                )
                .await
                .with_context(|| format!("Java {}", info.java_version.major_version))?;
                files.extend(runtime.items);
                dirs = runtime.dirs;
                links = runtime.links;
                stl_java::java_executable(&java_dir, component, self.platform)
            }
        };

        Ok(LaunchPlan {
            natives_dir: self.layout.store().join("natives").join(&key),
            key,
            files,
            dirs,
            links,
            natives,
            asset_copies,
            classpath,
            java,
            java_major: info.java_version.major_version,
            main_class,
            jvm_args,
            game_args,
            version_type: info.kind,
            asset_index: asset_index_name,
            game_assets,
        })
    }
}

/// Baseline JVM arguments for version JSONs published before 1.13, which
/// omit the modern `arguments.jvm` list. Without these the JVM has neither
/// LWJGL natives on `java.library.path` nor the Minecraft classpath.
fn legacy_jvm_args() -> Vec<String> {
    vec![
        "-Djava.library.path=${natives_directory}".to_owned(),
        "-Dminecraft.launcher.brand=${launcher_name}".to_owned(),
        "-Dminecraft.launcher.version=${launcher_version}".to_owned(),
        "-cp".to_owned(),
        "${classpath}".to_owned(),
    ]
}

/// Replace a launch argument and its optional value while preserving all other
/// game arguments. Minecraft uses these client arguments for per-instance
/// window sizing and fullscreen mode.
fn replace_game_argument(args: &mut Vec<String>, flag: &str, value: Option<String>) {
    let mut index = 0;
    while index < args.len() {
        if args[index] == flag {
            args.remove(index);
            if index < args.len() && !args[index].starts_with("--") {
                args.remove(index);
            }
        } else {
            index += 1;
        }
    }
    if let Some(value) = value {
        args.push(flag.to_owned());
        if !value.is_empty() {
            args.push(value);
        }
    }
}

fn is_likely_minecraft_version(token: &str) -> bool {
    let mut parts = token.split('.');
    let Some(first) = parts.next() else {
        return false;
    };
    let Some(second) = parts.next() else {
        return false;
    };
    let third = parts.next();
    if parts.next().is_some() {
        return false;
    }
    if !first.chars().all(|c| c.is_ascii_digit())
        || !second.chars().all(|c| c.is_ascii_digit())
        || third.is_some_and(|t| t.is_empty() || !t.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    let Ok(maj) = first.parse::<u32>() else {
        return false;
    };
    let Ok(min) = second.parse::<u32>() else {
        return false;
    };
    // Minecraft Java versions are either 1.x(.y) (all legacy 1.0–1.21+ releases)
    // or year-based 25.x(.y)+.
    (maj == 1 && min <= 99) || (maj >= 25 && min <= 99)
}

fn scan_mc_versions(text: &str, seen: &mut HashSet<String>, out: &mut Vec<String>) {
    for raw in text.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let trimmed = raw.trim_matches('.');
        if is_likely_minecraft_version(trimmed) && seen.insert(trimmed.to_owned()) {
            out.push(trimmed.to_owned());
        }
    }
}

fn parse_mc_version_key(version: &str) -> (u32, u32, u32) {
    let mut parts = version.split('.');
    let maj = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let min = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let pat = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (maj, min, pat)
}

/// Extracts supported Minecraft version IDs from Horizon's GitHub Releases JSON,
/// sorted from newest to oldest.
fn extract_horizon_mc_versions(releases: &serde_json::Value) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(16);
    let Some(arr) = releases.as_array() else {
        return out;
    };
    for rel in arr {
        if rel.get("draft").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let tag = rel.get("tag_name").and_then(|v| v.as_str()).unwrap_or("");
        if tag.starts_with("launcher@") || tag.starts_with("sdk-") || tag.starts_with("mod-index-")
        {
            continue;
        }
        let before = out.len();
        if !tag.is_empty() {
            scan_mc_versions(tag, &mut seen, &mut out);
        }
        if let Some(name) = rel.get("name").and_then(|v| v.as_str()) {
            scan_mc_versions(name, &mut seen, &mut out);
        }
        if let Some(assets) = rel.get("assets").and_then(|v| v.as_array()) {
            for asset in assets {
                if let Some(asset_name) = asset.get("name").and_then(|v| v.as_str()) {
                    scan_mc_versions(asset_name, &mut seen, &mut out);
                }
            }
        }
        if out.len() == before
            && let Some(body) = rel.get("body").and_then(|v| v.as_str())
        {
            scan_mc_versions(body, &mut seen, &mut out);
        }
    }
    out.retain(|version| crate::horizon::game_version_offered(version));
    out.sort_by(|a, b| parse_mc_version_key(b).cmp(&parse_mc_version_key(a)));
    out
}

async fn fetch_horizon_lock_version(client: &reqwest::Client, url: &str) -> Option<String> {
    let response = client
        .get(url)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let lock: serde_json::Value = response.json().await.ok()?;
    lock.get("minecraft")?
        .get("version")?
        .as_str()
        .map(str::trim)
        .filter(|value| is_plain_name(value))
        .map(str::to_owned)
}

async fn fetch_latest_horizon_stable_tag(client: &reqwest::Client) -> Option<String> {
    let response = client
        .get("https://api.github.com/repos/horizon-rust/horizon/releases/latest")
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    let release: serde_json::Value = response.json().await.ok()?;
    release
        .get("tag_name")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
}

fn collect_local_horizon_versions(
    directory: &Path,
    depth: usize,
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    if depth > 3 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if name == "mc" || name == ".local" || name.starts_with(".extract-") {
            continue;
        }
        if path.is_file() && name == "research-lock.json" {
            if let Ok(lock) = read_json::<serde_json::Value>(&path)
                && let Some(version) = lock
                    .get("minecraft")
                    .and_then(|value| value.get("version"))
                    .and_then(|value| value.as_str())
                    .map(str::trim)
                    .filter(|value| is_plain_name(value))
            {
                let version = version.to_owned();
                if seen.insert(version.clone()) {
                    out.push(version);
                }
            }
            continue;
        }
        if path.is_dir() {
            collect_local_horizon_versions(&path, depth + 1, seen, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_horizon_mc_versions, plan_cache_key};
    use crate::instance::{Instance, Loader};
    use std::path::Path;
    use stl_meta::Platform;

    #[test]
    fn plan_cache_key_ignores_non_launch_metadata() {
        let mut a = Instance::default();
        a.id = "i-test".into();
        a.name = "First Name".into();
        a.version = "1.21.1".into();
        a.playtime_seconds = 0;

        let mut b = a.clone();
        b.name = "Renamed".into();
        b.playtime_seconds = 3600;
        b.icon_path = Some("/tmp/icon.png".into());

        let ka = plan_cache_key(
            &a,
            None,
            "auto",
            "hotspot",
            "abc",
            Platform::LINUX,
            Path::new("/data"),
        )
        .unwrap();
        let kb = plan_cache_key(
            &b,
            None,
            "auto",
            "hotspot",
            "abc",
            Platform::LINUX,
            Path::new("/data"),
        )
        .unwrap();
        assert_eq!(ka, kb);
    }

    #[test]
    fn plan_cache_key_changes_when_launch_settings_change() {
        let mut base = Instance::default();
        base.id = "i-test".into();
        base.version = "1.21.1".into();
        let k0 = plan_cache_key(
            &base,
            None,
            "auto",
            "hotspot",
            "abc",
            Platform::LINUX,
            Path::new("/data"),
        )
        .unwrap();

        let mut mem = base.clone();
        mem.memory_mb = 8192;
        assert_ne!(
            k0,
            plan_cache_key(
                &mem,
                None,
                "auto",
                "hotspot",
                "abc",
                Platform::LINUX,
                Path::new("/data")
            )
            .unwrap()
        );

        let mut ver = base.clone();
        ver.version = "1.20.4".into();
        assert_ne!(
            k0,
            plan_cache_key(
                &ver,
                None,
                "auto",
                "hotspot",
                "abc",
                Platform::LINUX,
                Path::new("/data")
            )
            .unwrap()
        );

        let mut loader = base.clone();
        loader.loader = Loader::Fabric {
            version: "0.16.0".into(),
        };
        assert_ne!(
            k0,
            plan_cache_key(
                &loader,
                None,
                "auto",
                "hotspot",
                "abc",
                Platform::LINUX,
                Path::new("/data")
            )
            .unwrap()
        );

        let mut jvm = base.clone();
        jvm.jvm_args = "-XX:+UseG1GC".into();
        assert_ne!(
            k0,
            plan_cache_key(
                &jvm,
                None,
                "auto",
                "hotspot",
                "abc",
                Platform::LINUX,
                Path::new("/data")
            )
            .unwrap()
        );

        assert_ne!(
            k0,
            plan_cache_key(
                &base,
                None,
                "g1gc",
                "hotspot",
                "abc",
                Platform::LINUX,
                Path::new("/data")
            )
            .unwrap()
        );
        assert_ne!(
            k0,
            plan_cache_key(
                &base,
                None,
                "auto",
                "graalvm",
                "abc",
                Platform::LINUX,
                Path::new("/data")
            )
            .unwrap()
        );

        assert_ne!(
            k0,
            plan_cache_key(
                &base,
                None,
                "auto",
                "hotspot",
                "abc",
                Platform::LINUX_ARM64,
                Path::new("/data")
            )
            .unwrap()
        );
        assert_ne!(
            k0,
            plan_cache_key(
                &base,
                Some(Path::new("/usr/bin/java")),
                "auto",
                "hotspot",
                "abc",
                Platform::LINUX,
                Path::new("/data")
            )
            .unwrap()
        );
    }
    #[test]
    fn extracts_supported_minecraft_versions_from_horizon_releases() {
        let sample = serde_json::json!([
            {
                "draft": true,
                "tag_name": "v27.0.0",
                "name": "Draft 27.0",
                "body": "Targets Minecraft 27.0"
            },
            {
                "draft": false,
                "tag_name": "v0.2.0",
                "name": "Horizon 0.2.0",
                "assets": [],
                "body": "Supports Minecraft 26.3."
            },
            {
                "draft": false,
                "tag_name": "launcher@0.2.140",
                "name": "Horizon launcher 0.2.140",
                "assets": [],
                "body": "Fixes Java 1.21.4 and 26.4.1 detection."
            },
            {
                "draft": false,
                "tag_name": "sdk-abc123",
                "name": "Mod SDK abc123",
                "assets": [],
                "body": "SDK for 1.20.6."
            },
            {
                "draft": false,
                "tag_name": "mod-index-nightly",
                "name": "Mod index",
                "assets": [],
                "body": "Index for 1.21.1."
            },
            {
                "draft": false,
                "tag_name": "v0.3.2",
                "name": "Horizon 0.3.2 — Minecraft 26.4.1",
                "assets": [
                    { "name": "horizon-26.4.1-x86_64.AppImage" }
                ],
                "body": "Full support for Java Edition 26.4.1 and world upgrades from 1.21.4."
            }
        ]);
        let versions = extract_horizon_mc_versions(&sample);
        assert_eq!(versions, vec!["26.4.1"]);
    }
}
