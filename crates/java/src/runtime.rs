use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use stl_fetch::{Item, is_plain_name, safe_join};
use stl_meta::{Endpoints, MetaCache, Platform};

#[derive(Deserialize)]
struct Release {
    manifest: Remote,
}

#[derive(Deserialize)]
struct Remote {
    url: String,
    sha1: String,
    size: Option<u64>,
}

#[derive(Deserialize)]
struct Manifest {
    files: HashMap<String, Entry>,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    executable: bool,
    downloads: Option<Downloads>,
    target: Option<String>,
}

#[derive(Deserialize)]
struct Downloads {
    raw: Remote,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Link {
    pub path: PathBuf,
    pub target: String,
}

/// Everything needed to materialise one runtime under `java/<component>/`.
pub struct RuntimeFiles {
    pub items: Vec<Item>,
    pub dirs: Vec<PathBuf>,
    pub links: Vec<Link>,
}

pub fn java_executable(java_dir: &Path, component: &str, platform: Platform) -> PathBuf {
    let root = java_dir.join(component);
    if platform.os == "windows" {
        return root.join("bin").join("javaw.exe");
    }
    if platform.os == "osx" {
        let bundle = root.join("jre.bundle/Contents/Home/bin/java");
        let direct = root.join("bin").join("java");
        if direct.exists() && !bundle.exists() {
            return direct;
        }
        return bundle;
    }
    root.join("bin").join("java")
}

/// Resolves a runtime component (named by the version metadata) to its files.
pub async fn runtime_files(
    cache: &MetaCache,
    endpoints: &Endpoints,
    platform: Platform,
    component: &str,
    java_dir: &Path,
    refresh: bool,
) -> Result<RuntimeFiles> {
    if !is_plain_name(component) {
        bail!("invalid runtime name: {component:?}");
    }
    
    type All = HashMap<String, HashMap<String, Vec<Release>>>;
    
    let url = &endpoints.java_runtimes;
    let all: All = if refresh {
        cache.latest(url, "java/all.json").await?.0
    } else {
        cache.cached(url, "java/all.json").await?
    };
    
    let (key, release) = platform
        .runtime_keys()
        .iter()
        .copied()
        .find_map(|candidate| {
            all.get(candidate)
                .and_then(|c| c.get(component))
                .and_then(|r| r.first())
                .map(|release| (candidate, release))
        })
        .with_context(|| format!("no Java runtime {component} for {}", platform.runtime_key()))?;
    
    let name = format!("java/{component}-{key}.json");
    let remote = &release.manifest;
    let manifest: Manifest = cache.pinned(&remote.url, &name, &remote.sha1).await?;

    let root = java_dir.join(component);

    let (item_count, dir_count, link_count) =
        manifest.files.values().fold(
            (0usize, 0usize, 0usize),
            |(items, dirs, links), entry| {
                match entry.kind.as_str() {
                    "file" => (items + 1, dirs, links),
                    "directory" => (items, dirs + 1, links),
                    "link" => (items, dirs, links + 1),
                    _ => (items, dirs, links),
                }
            },
        );
    
    let mut out = RuntimeFiles {
        items: Vec::with_capacity(item_count),
        dirs: Vec::with_capacity(dir_count),
        links: Vec::with_capacity(link_count),
    };
    
    for (rel, entry) in manifest.files {
        let path = safe_join(&root, &rel)?;
        match entry.kind.as_str() {
            "directory" => out.dirs.push(path),
            "file" => {
                let raw = entry
                    .downloads
                    .context("runtime file without download")?
                    .raw;
                out.items.push(Item {
                    url: raw.url,
                    dest: path,
                    sha1: Some(raw.sha1),
                    size: raw.size,
                    executable: entry.executable,
                });
            }
            "link" => {
                let target = entry.target.context("link without target")?;
                check_link(&rel, &target)?;
                out.links.push(Link { path, target });
            }
            other => bail!("unknown runtime entry type {other}"),
        }
    }
    Ok(out)
}

/// A relative link target must resolve to a location inside the runtime.
fn check_link(rel: &str, target: &str) -> Result<()> {
    let mut depth = Path::new(rel).components().count() as i64 - 1;
    for part in Path::new(target).components() {
        match part {
            Component::Normal(_) => depth += 1,
            Component::ParentDir => depth -= 1,
            Component::CurDir => {}
            _ => bail!("unsafe link target: {target}"),
        }
        if depth < 0 {
            bail!("unsafe link target: {target}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{check_link, java_executable};
    use std::path::Path;
    use stl_meta::Platform;

    #[test]
    fn link_targets_stay_inside() {
        assert!(check_link("legal/b/LICENSE", "../a/LICENSE").is_ok());
        assert!(check_link("a", "../x").is_err());
        assert!(check_link("a/b", "/etc/passwd").is_err());
    }

    #[test]
    fn resolves_java_executable_per_platform() {
        let root = Path::new("/data/java");
        assert_eq!(
            java_executable(root, "java-runtime-delta", Platform::WINDOWS),
            root.join("java-runtime-delta/bin/javaw.exe")
        );
        assert_eq!(
            java_executable(root, "java-runtime-delta", Platform::LINUX),
            root.join("java-runtime-delta/bin/java")
        );
        assert_eq!(
            java_executable(root, "java-runtime-delta", Platform::MACOS_ARM64),
            root.join("java-runtime-delta/jre.bundle/Contents/Home/bin/java")
        );
    }
}
