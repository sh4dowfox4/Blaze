use std::fs;
use std::path::PathBuf;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use stl_fetch::{is_plain_name, read_json, write_json};

use crate::layout::Layout;

const SCHEMA: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoaderKind {
    #[default]
    Vanilla,
    Fabric,
    Forge,
    NeoForge,
}

impl LoaderKind {
    pub(crate) fn prism_uid(self) -> Option<&'static str> {
        match self {
            Self::Forge => Some("net.minecraftforge"),
            Self::NeoForge => Some("net.neoforged"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Loader {
    #[default]
    Vanilla,
    Fabric { version: String },
    Forge { version: String },
    NeoForge { version: String },
}

impl Loader {
    pub fn kind(&self) -> LoaderKind {
        match self {
            Self::Vanilla => LoaderKind::Vanilla,
            Self::Fabric { .. } => LoaderKind::Fabric,
            Self::Forge { .. } => LoaderKind::Forge,
            Self::NeoForge { .. } => LoaderKind::NeoForge,
        }
    }

    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Vanilla => None,
            Self::Fabric { version }
            | Self::Forge { version }
            | Self::NeoForge { version } => Some(version),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoaderVersion {
    pub version: String,
    pub recommended: bool,
    pub channel: Option<String>,
    pub sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instance {
    pub schema: u32,
    /// Directory name; empty for an instance that was never saved.
    pub id: String,
    pub name: String,
    pub version: String,
    pub loader: Loader,
    pub memory_mb: u32,
    pub java_path: Option<PathBuf>,
    #[serde(default)]
    pub icon_path: Option<PathBuf>,
    #[serde(default)]
    pub jvm_args: String,
    /// Present only for an instance provisioned by a server season manifest.
    #[serde(default)]
    pub season: Option<crate::season::SeasonInstance>,
}

impl Default for Instance {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            id: String::new(),
            name: String::new(),
            version: String::new(),
            loader: Loader::Vanilla,
            memory_mb: 4096,
            java_path: None,
            icon_path: None,
            jvm_args: String::new(),
            season: None,
        }
    }
}

fn slug(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    let slug = slug.trim_matches('-');
    // The prefix avoids reserved Windows names such as "con" or "nul".
    format!("i-{}", if slug.is_empty() { "instance" } else { slug })
}

pub(crate) fn list(layout: &Layout) -> Vec<Instance> {
    let Ok(entries) = fs::read_dir(layout.instances()) else {
        return Vec::new();
    };
    let mut all: Vec<Instance> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let instance: Instance = read_json(&e.path().join("instance.json")).ok()?;
            // The directory name is authoritative.
            (instance.schema == SCHEMA && e.file_name().to_str() == Some(&instance.id))
                .then_some(instance)
        })
        .collect();
    all.sort_by_key(|i| i.name.to_lowercase());
    all
}

pub(crate) fn load(layout: &Layout, id: &str) -> Result<Instance> {
    if !is_plain_name(id) {
        bail!("invalid instance id");
    }
    read_json(&layout.instance(id).join("instance.json"))
}

pub(crate) fn save(layout: &Layout, mut instance: Instance) -> Result<Instance> {
    instance.name = instance.name.trim().to_owned();
    if instance.name.is_empty() {
        bail!("Enter a name for the instance.");
    }
    if !is_plain_name(&instance.version) {
        bail!("Choose a game version.");
    }
    if let Some(version) = instance.loader.version()
        && !is_plain_name(version)
    {
        bail!("Choose a valid mod loader version.");
    }
    if instance.memory_mb < 512 {
        bail!("Memory must be at least 512 MB.");
    }
    crate::args::split(&instance.jvm_args)?;
    instance.schema = SCHEMA;
    if instance.id.is_empty() {
        let base = slug(&instance.name);
        fs::create_dir_all(layout.instances())?;
        for n in 1.. {
            let id = if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            };
            match fs::create_dir(layout.instance(&id)) {
                Ok(()) => {
                    instance.id = id;
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
    } else if !is_plain_name(&instance.id) {
        bail!("invalid instance id");
    }
    write_json(
        &layout.instance(&instance.id).join("instance.json"),
        &instance,
    )?;
    Ok(instance)
}

pub(crate) fn delete(layout: &Layout, id: &str) -> Result<()> {
    if !is_plain_name(id) {
        bail!("invalid instance id");
    }
    fs::remove_dir_all(layout.instance(id))?;
    let _ = fs::remove_file(layout.plan(id));
    Ok(())
}


#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceFile {
    pub category: String,
    pub filename: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
}

const CONTENT_DIRS: [&str; 4] = ["mods", "shaderpacks", "resourcepacks", "texturepacks"];

pub(crate) fn files(layout: &Layout, id: &str) -> Result<Vec<InstanceFile>> {
    if !is_plain_name(id) {
        bail!("invalid instance id");
    }
    let root = layout.instance(id);
    let mut out = Vec::new();
    for category in CONTENT_DIRS {
        let dir = root.join(category);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(filename) = path
                .file_name()
                .and_then(|value| value.to_str())
                .map(str::to_owned)
            else {
                continue;
            };
            let enabled = !filename.ends_with(".disabled");
            let active_name = filename.strip_suffix(".disabled").unwrap_or(&filename);
            let (name, version) = if category == "mods" {
                mod_metadata(&path, active_name)
            } else {
                (active_name.to_owned(), "—".to_owned())
            };
            out.push(InstanceFile {
                category: category.to_owned(),
                filename,
                name,
                version,
                enabled,
            });
        }
    }
    out.sort_by(|left, right| {
        left.category.cmp(&right.category).then_with(|| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
        })
    });
    Ok(out)
}

fn mod_metadata(path: &std::path::Path, fallback: &str) -> (String, String) {
    use std::io::Read;
    let Ok(file) = fs::File::open(path) else {
        return (fallback.to_owned(), "—".into());
    };
    let Ok(mut zip) = zip::ZipArchive::new(file) else {
        return (fallback.to_owned(), "—".into());
    };
    for candidate in [
        "fabric.mod.json",
        "META-INF/mods.toml",
        "META-INF/neoforge.mods.toml",
        "mcmod.info",
    ] {
        let Ok(mut entry) = zip.by_name(candidate) else {
            continue;
        };
        let mut text = String::new();
        if entry.read_to_string(&mut text).is_err() {
            continue;
        }
        if candidate.ends_with(".json") {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                let name = json
                    .get("name")
                    .or_else(|| json.get("id"))
                    .and_then(|value| value.as_str())
                    .unwrap_or(fallback)
                    .to_owned();
                let version = json
                    .get("version")
                    .and_then(|value| value.as_str())
                    .unwrap_or("—")
                    .to_owned();
                return (name, version);
            }
        } else {
            let mut display_name = None;
            let mut mod_id = None;
            let mut version = None;
            for line in text.lines() {
                let line = line.trim();
                if display_name.is_none() && line.starts_with("displayName") {
                    display_name = line
                        .split_once('=')
                        .map(|(_, value)| {
                            value.trim().trim_matches('\"').trim_matches('\'').to_owned()
                        });
                }
                if mod_id.is_none() && line.starts_with("modId") {
                    mod_id = line
                        .split_once('=')
                        .map(|(_, value)| {
                            value.trim().trim_matches('\"').trim_matches('\'').to_owned()
                        });
                }
                if version.is_none() && line.starts_with("version") {
                    version = line
                        .split_once('=')
                        .map(|(_, value)| {
                            value.trim().trim_matches('\"').trim_matches('\'').to_owned()
                        });
                }
            }
            if display_name.is_some() || mod_id.is_some() || version.is_some() {
                return (
                    display_name.or(mod_id).unwrap_or_else(|| fallback.to_owned()),
                    version.unwrap_or_else(|| "—".into()),
                );
            }
        }
    }
    (fallback.to_owned(), "—".into())
}

fn content_file(layout: &Layout, id: &str, filename: &str) -> Result<std::path::PathBuf> {
    if !is_plain_name(id)
        || filename.contains('/')
        || filename.contains('\\')
        || filename == "."
        || filename == ".."
    {
        bail!("invalid file path");
    }
    let root = layout.instance(id);
    for category in CONTENT_DIRS {
        let path = root.join(category).join(filename);
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!("file not found")
}

pub(crate) fn toggle_file(layout: &Layout, id: &str, filename: &str) -> Result<()> {
    let path = content_file(layout, id, filename)?;
    let target = if let Some(base) = filename.strip_suffix(".disabled") {
        path.with_file_name(base)
    } else {
        path.with_file_name(format!("{filename}.disabled"))
    };
    if target.exists() {
        bail!("target file already exists");
    }
    fs::rename(path, target)?;
    Ok(())
}

pub(crate) fn delete_file(layout: &Layout, id: &str, filename: &str) -> Result<()> {
    let path = content_file(layout, id, filename)?;
    fs::remove_file(path)?;
    Ok(())
}
