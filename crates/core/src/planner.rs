//! Turns an instance into a [`LaunchPlan`].

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use stl_fetch::{Item, is_plain_name, is_sha1, read_json, safe_join, sha1_bytes, write_json};
use stl_meta::version::Artifact;
use stl_meta::{
    AssetIndex, ComponentIndex, ComponentProfile, Coordinate, Endpoints, FabricProfile,
    Library, MetaCache, Platform, VersionEntry, VersionInfo, VersionManifest, allowed, merge,
};

use crate::instance::{Instance, Loader, LoaderKind, LoaderVersion};
use crate::layout::Layout;
use crate::plan::{LaunchPlan, Native};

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
    entry_sha1: &str,
    platform: Platform,
    root: &Path,
) -> Result<String> {
    Ok(sha1_bytes(&serde_json::to_vec(&(
        &instance.id,
        &instance.version,
        &instance.loader,
        instance.memory_mb,
        effective_java,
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
        "component-libraries-maven-layout-v2-java-major-v4-default-java",
    ))?))
}

impl Planner {
    /// The version list and whether it came from the offline cache.
    pub async fn versions(&self) -> Result<(Vec<VersionEntry>, bool)> {
        let url = &self.endpoints.version_manifest;
        let (manifest, offline): (VersionManifest, _) = self.cache.latest(url, MANIFEST).await?;
        let versions = manifest
            .versions
            .into_iter()
            .filter(|v| v.supported())
            .collect();
        Ok((versions, offline))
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
                let versions = index
                    .versions
                    .into_iter()
                    .filter(|item| {
                        item.requires.iter().any(|requirement| {
                            requirement.uid == "net.minecraft"
                                && requirement.equals.as_deref() == Some(game_version)
                        })
                    })
                    .map(|item| LoaderVersion {
                        version: item.version,
                        recommended: item.recommended,
                        channel: item.kind,
                        sha256: Some(item.sha256),
                    })
                    .collect();
                Ok(versions)
            }
            LoaderKind::Vanilla => Ok(Vec::new()),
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
        let entry = index
            .versions
            .into_iter()
            .find(|item| {
                item.version == loader_version
                    && item.requires.iter().any(|requirement| {
                        requirement.uid == "net.minecraft"
                            && requirement.equals.as_deref() == Some(game_version)
                    })
            })
            .with_context(|| {
                format!("{uid} {loader_version} is not available for Minecraft {game_version}")
            })?;
        let profile_url = format!("{base_url}/{uid}/{loader_version}.json");
        let name = format!("components/{uid}/{loader_version}.json");
        self.cache.pinned_sha256(&profile_url, &name, &entry.sha256).await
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
        let key = plan_cache_key(
            instance,
            effective_java,
            &entry.sha1,
            self.platform,
            self.layout.root(),
        )?;
        let cache_path = self.layout.plan(&instance.id);
        if !refresh
            && let Ok(plan) = read_json::<LaunchPlan>(&cache_path)
            && plan.key == key
            && plan
                .files
                .iter()
                .all(|f| f.dest.starts_with(self.layout.root()))
        {
            return Ok(plan);
        }
        let plan = self.build(instance, effective_java, &entry, key, refresh).await?;
        write_json(&cache_path, &plan)?;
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
            self.endpoints.fabric,
            entry.id,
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
        Ok(Item {
            url: artifact.url.clone(),
            dest,
            sha1: artifact.sha1.clone(),
            size: artifact.size,
            executable: false,
        })
    }

    /// Forge/NeoForge libraries must keep their Maven coordinates on disk.
    /// ForgeWrapper scans `forgewrapper.librariesDir` and puts modular jars
    /// (notably bootstraplauncher) on the module path. If the same component
    /// library is also put in the hash-object store, Java sees two different
    /// paths to the same module: one on the module path and another on the
    /// class path, which aborts BootstrapLauncher. Keeping one canonical
    /// Maven path makes both paths resolve to the exact same file.
    fn component_library_item(&self, artifact: &Artifact, fallback: &str) -> Result<Item> {
        let path = artifact.path.as_deref().unwrap_or(fallback);
        let dest = safe_join(&self.layout.store().join("maven"), path)?;
        Ok(Item {
            url: artifact.url.clone(),
            dest,
            sha1: artifact.sha1.clone(),
            size: artifact.size,
            executable: false,
        })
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
            // Loader libraries only name a repository.
            let repo = library
                .url
                .as_deref()
                .unwrap_or(&self.endpoints.fabric_maven);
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
        let repo = library
            .url
            .as_deref()
            .unwrap_or(&self.endpoints.fabric_maven);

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
                let native_fallback = format!(
                    "natives/{classifier}-{}",
                    fallback.replace('/', "-")
                );
                let item = self.component_library_item(artifact, &native_fallback)?;
                natives.push(Native {
                    jar: item.dest.clone(),
                    exclude: library.extract.exclude.clone(),
                });
                files.push(item);
            }
        } else {
            let url = format!("{}/{fallback}", repo.trim_end_matches('/'));
            let item = Item {
                url,
                dest: safe_join(&self.layout.store().join("maven"), &fallback)?,
                sha1: library.sha1.clone(),
                size: library.size,
                executable: false,
            };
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
        entry: &VersionEntry,
        key: String,
        refresh: bool,
    ) -> Result<LaunchPlan> {
        let info = self.version_info(instance, entry).await?;
        let component = match &instance.loader {
            Loader::Forge { version } => {
                Some(self.component_profile(LoaderKind::Forge, &entry.id, version).await?)
            }
            Loader::NeoForge { version } => {
                Some(self.component_profile(LoaderKind::NeoForge, &entry.id, version).await?)
            }
            _ => None,
        };
        let component_keys: HashSet<String> = if let Some(profile) = &component {
            let mut keys = HashSet::new();
            for library in &profile.libraries {
                if allowed(&library.rules, self.platform) {
                    keys.insert(Coordinate::parse(&library.name)?.key());
                }
            }
            keys
        } else {
            HashSet::new()
        };
        let (mut files, mut classpath, mut natives) = (Vec::new(), Vec::new(), Vec::new());
        for library in &info.libraries {
            if !component_keys.is_empty()
                && component_keys.contains(&Coordinate::parse(&library.name)?.key())
            {
                continue;
            }
            self.add_library(library, &mut files, &mut classpath, &mut natives)?;
        }
        if let Some(profile) = &component {
            for library in &profile.libraries {
                self.add_component_library(library, &mut files, &mut classpath, &mut natives)?;
            }
        }

        let client =
            self.library_item(&info.downloads.client, &format!("client/{}.jar", info.id))?;
        classpath.push(client.dest.clone());
        files.push(client.clone());

        let mut installer_jar: Option<PathBuf> = None;
        if let Some(profile) = &component {
            for library in &profile.maven_files {
                let coordinate = Coordinate::parse(&library.name)?;
                let downloads = library
                    .downloads
                    .as_ref()
                    .context("component maven file has no downloads")?;
                let artifact = downloads
                    .artifact
                    .as_ref()
                    .context("component maven file has no artifact")?;
                // ForgeWrapper installs into a Maven-layout directory. These
                // metadata files must therefore keep their coordinate paths
                // even when Prism provides a SHA-1 checksum.
                let fallback = coordinate.path();
                let maven_path = artifact.path.as_deref().unwrap_or(&fallback);
                let dest = safe_join(&self.layout.store().join("maven"), maven_path)?;
                let item = Item {
                    url: artifact.url.clone(),
                    dest,
                    sha1: artifact.sha1.clone(),
                    size: artifact.size,
                    executable: false,
                };
                if library.name.ends_with(":installer")
                    || artifact.url.ends_with("-installer.jar")
                {
                    installer_jar = Some(item.dest.clone());
                }
                files.push(item);
            }
            if installer_jar.is_none() {
                bail!(
                    "{} component profile does not include an installer artifact",
                    instance.loader.kind().prism_uid().unwrap_or("mod loader")
                );
            }
        }

        // Assets keep the layout the game expects, which is hash addressed.
        let index = &info.asset_index;
        if !is_plain_name(&index.id) {
            bail!("invalid asset index id");
        }
        let name = format!("assets/{}.json", index.id);
        let assets: AssetIndex = self.cache.pinned(&index.url, &name, &index.sha1).await?;
        files.push(Item {
            url: index.url.clone(),
            dest: self
                .layout
                .assets()
                .join("indexes")
                .join(format!("{}.json", index.id)),
            sha1: Some(index.sha1.clone()),
            size: Some(index.size),
            executable: false,
        });
        for object in assets.objects.into_values() {
            let hash = object.hash;
            if !is_sha1(&hash) {
                bail!("invalid asset hash");
            }
            files.push(Item {
                url: format!("{}/{}/{hash}", self.endpoints.resources, &hash[..2]),
                dest: self
                    .layout
                    .assets()
                    .join("objects")
                    .join(&hash[..2])
                    .join(&hash),
                size: Some(object.size),
                sha1: Some(hash),
                executable: false,
            });
        }

        let mut jvm_args = vec![format!("-Xmx{}M", instance.memory_mb)];
        jvm_args.extend(crate::args::select(&info.arguments.jvm, self.platform));
        let (main_class, mut game_args) = if let Some(profile) = &component {
            let installer = installer_jar.as_ref().expect("validated installer path");
            jvm_args.push(format!(
                "-Dforgewrapper.librariesDir={}",
                self.layout.store().join("maven").display()
            ));
            jvm_args.push(format!("-Dforgewrapper.installer={}", installer.display()));
            jvm_args.push(format!("-Dforgewrapper.minecraft={}", client.dest.display()));
            let arguments = profile
                .minecraft_arguments
                .as_deref()
                .context("component profile has no Minecraft arguments")?;
            let args = crate::args::split(arguments)?;
            (profile.main_class.clone(), args)
        } else {
            (info.main_class.clone(), crate::args::select(&info.arguments.game, self.platform))
        };
        replace_game_argument(&mut game_args, "--width", Some(instance.window_width.to_string()));
        replace_game_argument(&mut game_args, "--height", Some(instance.window_height.to_string()));
        replace_game_argument(&mut game_args, "--fullscreen", instance.fullscreen.then(String::new));
        if let Some(log) = &info.logging.client {
            if !is_sha1(&log.file.sha1) {
                bail!("invalid log configuration hash");
            }
            let dest = self.layout.object(&log.file.sha1, "xml");
            jvm_args.push(log.argument.replace("${path}", &dest.to_string_lossy()));
            files.push(Item {
                url: log.file.url.clone(),
                dest,
                sha1: Some(log.file.sha1.clone()),
                size: Some(log.file.size),
                executable: false,
            });
        }
        jvm_args.extend(crate::args::split(&instance.jvm_args)?);

        let (mut dirs, mut links) = (Vec::new(), Vec::new());
        let java = match effective_java {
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
            classpath,
            java,
            java_major: info.java_version.major_version,
            main_class,
            jvm_args,
            game_args,
            version_type: info.kind,
            asset_index: info.asset_index.id,
        })
    }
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

#[cfg(test)]
mod tests {
    use super::plan_cache_key;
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

        let ka = plan_cache_key(&a, None, "abc", Platform::LINUX, Path::new("/data")).unwrap();
        let kb = plan_cache_key(&b, None, "abc", Platform::LINUX, Path::new("/data")).unwrap();
        assert_eq!(ka, kb);
    }

    #[test]
    fn plan_cache_key_changes_when_launch_settings_change() {
        let mut base = Instance::default();
        base.id = "i-test".into();
        base.version = "1.21.1".into();
        let k0 = plan_cache_key(&base, None, "abc", Platform::LINUX, Path::new("/data")).unwrap();

        let mut mem = base.clone();
        mem.memory_mb = 8192;
        assert_ne!(k0, plan_cache_key(&mem, None, "abc", Platform::LINUX, Path::new("/data")).unwrap());

        let mut ver = base.clone();
        ver.version = "1.20.4".into();
        assert_ne!(k0, plan_cache_key(&ver, None, "abc", Platform::LINUX, Path::new("/data")).unwrap());

        let mut loader = base.clone();
        loader.loader = Loader::Fabric { version: "0.16.0".into() };
        assert_ne!(k0, plan_cache_key(&loader, None, "abc", Platform::LINUX, Path::new("/data")).unwrap());

        let mut jvm = base.clone();
        jvm.jvm_args = "-XX:+UseG1GC".into();
        assert_ne!(k0, plan_cache_key(&jvm, None, "abc", Platform::LINUX, Path::new("/data")).unwrap());

        assert_ne!(
            k0,
            plan_cache_key(&base, None, "abc", Platform::LINUX_ARM64, Path::new("/data")).unwrap()
        );
        assert_ne!(
            k0,
            plan_cache_key(
                &base,
                Some(Path::new("/usr/bin/java")),
                "abc",
                Platform::LINUX,
                Path::new("/data")
            )
            .unwrap()
        );
    }
}
