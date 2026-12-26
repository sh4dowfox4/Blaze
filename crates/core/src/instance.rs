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
    #[serde(default = "default_window_width")]
    pub window_width: u32,
    #[serde(default = "default_window_height")]
    pub window_height: u32,
    #[serde(default)]
    pub fullscreen: bool,
    /// Present only for an instance provisioned by a server season manifest.
    #[serde(default)]
    pub season: Option<crate::season::SeasonInstance>,
    /// Total time the game process spent running for this instance.
    #[serde(default)]
    pub playtime_seconds: u64,
}

fn default_window_width() -> u32 { 1280 }
fn default_window_height() -> u32 { 720 }

#[derive(Clone, Debug)]
pub struct ExternalInstanceImport {
    pub source_path: PathBuf,
    /// The source instance must be inside this canonical launcher data root.
    /// Modrinth's shared `caches/icons` path is separately checked before an icon is copied.
    pub allowed_root: PathBuf,
    pub icon_path: Option<PathBuf>,
    pub name: String,
    pub version: String,
    pub loader: Loader,
    pub memory_mb: u32,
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
            window_width: default_window_width(),
            window_height: default_window_height(),
            fullscreen: false,
            season: None,
            playtime_seconds: 0,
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
    if !(640..=7680).contains(&instance.window_width)
        || !(480..=4320).contains(&instance.window_height)
    {
        bail!("Window resolution must be between 640x480 and 7680x4320.");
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
    if !instance.id.is_empty()
        && let Ok(existing) = load(layout, &instance.id)
    {
        // Editing an instance must not reset playtime accumulated since the
        // editor draft was opened.
        instance.playtime_seconds = existing.playtime_seconds;
    }

    write_json(
        &layout.instance(&instance.id).join("instance.json"),
        &instance,
    )?;
    Ok(instance)
}

pub(crate) fn import_external(layout: &Layout, import: ExternalInstanceImport) -> Result<String> {
    let source = import.source_path.canonicalize()?;
    let allowed_root = import.allowed_root.canonicalize()?;
    if !source.is_dir() || !allowed_root.is_dir() || !source.starts_with(&allowed_root) {
        bail!("Selected external instance folder is outside the detected launcher data directory.");
    }
    let mut instance = Instance::default();
    instance.name = import.name;
    instance.version = import.version;
    instance.loader = import.loader;
    instance.memory_mb = import.memory_mb.clamp(1024, 1_048_576);
    let mut saved = save(layout, instance)?;
    let destination = layout.instance(&saved.id);

    if let Some(icon_path) = import.icon_path {
        let icon = match icon_path.canonicalize() {
            Ok(path) => path,
            Err(error) => {
                let _ = delete(layout, &saved.id);
                return Err(error.into());
            }
        };
        // Modrinth App's cache sits inside its selected app-data root. The
        // editor canonicalizes the root and resolves icon_path before passing
        // it here; require the copied file to remain inside that root.
        let inside_launcher_root = icon.starts_with(&allowed_root);
        if !icon.is_file() || !inside_launcher_root {
            let _ = delete(layout, &saved.id);
            bail!("Imported instance icon is outside the selected launcher profile.");
        }
        let metadata = match fs::metadata(&icon) {
            Ok(metadata) => metadata,
            Err(error) => {
                let _ = delete(layout, &saved.id);
                return Err(error.into());
            }
        };
        if metadata.len() > 16 * 1024 * 1024 {
            let _ = delete(layout, &saved.id);
            bail!("Imported instance icon is larger than 16 MB.");
        }
        let icon_bytes = match fs::read(&icon) {
            Ok(bytes) => bytes,
            Err(error) => {
                let _ = delete(layout, &saved.id);
                return Err(error.into());
            }
        };
        let extension = if icon_bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "png"
        } else if icon_bytes.starts_with(b"GIF87a") || icon_bytes.starts_with(b"GIF89a") {
            "gif"
        } else if icon_bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            "jpg"
        } else if icon_bytes.len() >= 12
            && &icon_bytes[0..4] == b"RIFF"
            && &icon_bytes[8..12] == b"WEBP"
        {
            "webp"
        } else {
            let _ = delete(layout, &saved.id);
            bail!("Imported instance icon has an unsupported image format.");
        };
        let imported_icon = destination.join(format!("icon.{extension}"));
        if let Err(error) = fs::write(&imported_icon, &icon_bytes) {
            let _ = delete(layout, &saved.id);
            return Err(error.into());
        }
        saved.icon_path = Some(imported_icon);
        if let Err(error) = write_json(&destination.join("instance.json"), &saved) {
            let _ = delete(layout, &saved.id);
            return Err(error);
        }
    }

    // Import user content and settings, but never copy launcher metadata,
    // version caches or binaries from another launcher's installation.
    const DIRECTORIES: &[&str] = &[
        "mods", "config", "resourcepacks", "shaderpacks", "saves",
        "screenshots", "defaultconfigs", "kubejs", "scripts", "datapacks",
    ];
    const FILES: &[&str] = &[
        "options.txt", "servers.dat", "optionsof.txt", "optionsshaders.txt",
    ];
    let copy_result = (|| -> Result<()> {
        for name in DIRECTORIES {
            let from = source.join(name);
            if from.is_dir() {
                copy_directory_contents(&from, &destination.join(name), 0, &allowed_root)?;
            }
        }
        for name in FILES {
            let from = source.join(name);
            if from.is_file() {
                fs::copy(&from, destination.join(name))?;
            }
        }
        Ok(())
    })();
    if let Err(error) = copy_result {
        let _ = delete(layout, &saved.id);
        return Err(error);
    }
    Ok(saved.id)
}

fn copy_directory_contents(
    source: &std::path::Path,
    destination: &std::path::Path,
    depth: usize,
    allowed_root: &std::path::Path,
) -> Result<()> {
    if depth > 32 {
        bail!("External instance folder nesting is too deep.");
    }
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        if file_type.is_symlink() {
            // Modrinth App may link managed files into its shared content store.
            // Follow only targets contained by the detected launcher's data root.
            let target = match from.canonicalize() {
                Ok(target) if target.starts_with(allowed_root) => target,
                _ => continue,
            };
            let metadata = fs::metadata(&target)?;
            if metadata.is_dir() {
                copy_directory_contents(&target, &to, depth + 1, allowed_root)?;
            } else if metadata.is_file() {
                fs::copy(target, to)?;
            }
        } else if file_type.is_dir() {
            copy_directory_contents(&from, &to, depth + 1, allowed_root)?;
        } else if file_type.is_file() {
            fs::copy(from, to)?;
        }
    }
    Ok(())
}

pub(crate) fn delete(layout: &Layout, id: &str) -> Result<()> {
    if !is_plain_name(id) {
        bail!("invalid instance id");
    }
    fs::remove_dir_all(layout.instance(id))?;
    let _ = fs::remove_file(layout.plan(id));
    Ok(())
}

/// Add completed game time to an instance's persisted metadata.
pub(crate) fn add_playtime(layout: &Layout, id: &str, seconds: u64) -> Result<()> {
    if seconds == 0 {
        return Ok(());
    }

    let mut instance = load(layout, id)?;
    instance.playtime_seconds = instance.playtime_seconds.saturating_add(seconds);
    write_json(
        &layout.instance(id).join("instance.json"),
        &instance,
    )?;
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

fn category_file(
    layout: &Layout,
    id: &str,
    category: &str,
    filename: &str,
) -> Result<std::path::PathBuf> {
    if !is_plain_name(id)
        || !CONTENT_DIRS.contains(&category)
        || filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename == "."
        || filename == ".."
    {
        bail!("invalid file path");
    }

    let path = layout.instance(id).join(category).join(filename);
    if !path.is_file() {
        bail!("file not found: {category}/{filename}");
    }
    Ok(path)
}

/// Set the enabled state of a group of content files.
pub(crate) fn set_files_enabled(
    layout: &Layout,
    id: &str,
    files: &[InstanceFile],
    enabled: bool,
) -> Result<()> {
    for file in files {
        if file.enabled == enabled {
            continue;
        }

        let path = category_file(layout, id, &file.category, &file.filename)?;
        let target_name = if enabled {
            file.filename
                .strip_suffix(".disabled")
                .unwrap_or(&file.filename)
                .to_owned()
        } else {
            format!("{}.disabled", file.filename)
        };
        let target = path.with_file_name(target_name);
        if target.exists() {
            bail!("target file already exists: {}", target.display());
        }
        fs::rename(path, target)?;
    }

    Ok(())
}

/// Delete a group of content files from an instance.
pub(crate) fn delete_files(
    layout: &Layout,
    id: &str,
    files: &[InstanceFile],
) -> Result<()> {
    for file in files {
        let path = category_file(layout, id, &file.category, &file.filename)?;
        fs::remove_file(path)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_instance(layout: &Layout) -> Instance {
        save(
            layout,
            Instance {
                name: "Test instance".into(),
                version: "1.21.1".into(),
                ..Instance::default()
            },
        )
        .expect("instance should be saved")
    }

    #[test]
    fn playtime_is_persisted_in_instance_metadata() {
        let temp = tempfile::tempdir().expect("temporary directory");
        let layout = Layout::new(temp.path().to_path_buf());
        let instance = test_instance(&layout);

        add_playtime(&layout, &instance.id, 3_661).expect("playtime should be saved");

        let mut stale_draft = instance.clone();
        stale_draft.name = "Renamed instance".into();
        save(&layout, stale_draft).expect("edited instance should be saved");

        let saved = load(&layout, &instance.id).expect("instance should be readable");
        assert_eq!(saved.playtime_seconds, 3_661);
    }

    #[test]
    fn bulk_content_actions_respect_category_and_enabled_state() {
        let temp = tempfile::tempdir().expect("temporary directory");
        let layout = Layout::new(temp.path().to_path_buf());
        let instance = test_instance(&layout);
        let mods_dir = layout.instance(&instance.id).join("mods");
        let packs_dir = layout.instance(&instance.id).join("resourcepacks");
        fs::create_dir_all(&mods_dir).expect("mods directory");
        fs::create_dir_all(&packs_dir).expect("resourcepacks directory");
        fs::write(mods_dir.join("example.jar"), b"mod").expect("mod file");
        fs::write(packs_dir.join("example.jar.disabled"), b"pack")
            .expect("resource pack file");

        let files = vec![
            InstanceFile {
                category: "mods".into(),
                filename: "example.jar".into(),
                name: "Example mod".into(),
                version: "1.0".into(),
                enabled: true,
            },
            InstanceFile {
                category: "resourcepacks".into(),
                filename: "example.jar.disabled".into(),
                name: "Example pack".into(),
                version: "—".into(),
                enabled: false,
            },
        ];

        set_files_enabled(&layout, &instance.id, &files, false)
            .expect("selected files should be disabled");
        assert!(mods_dir.join("example.jar.disabled").is_file());
        assert!(packs_dir.join("example.jar.disabled").is_file());

        let disabled_files = files
            .into_iter()
            .map(|mut file| {
                if file.category == "mods" {
                    file.filename = "example.jar.disabled".into();
                    file.enabled = false;
                }
                file
            })
            .collect::<Vec<_>>();
        delete_files(&layout, &instance.id, &disabled_files)
            .expect("selected files should be deleted");
        assert!(!mods_dir.join("example.jar.disabled").exists());
        assert!(!packs_dir.join("example.jar.disabled").exists());
    }
}
