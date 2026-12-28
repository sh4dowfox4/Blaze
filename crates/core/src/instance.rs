use std::fs;
use std::path::{Path, PathBuf};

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
    Horizon,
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
    /// Native Rust Minecraft client (no Java runtime required).
    Horizon,
}

impl Loader {
    pub fn kind(&self) -> LoaderKind {
        match self {
            Self::Vanilla => LoaderKind::Vanilla,
            Self::Fabric { .. } => LoaderKind::Fabric,
            Self::Forge { .. } => LoaderKind::Forge,
            Self::NeoForge { .. } => LoaderKind::NeoForge,
            Self::Horizon => LoaderKind::Horizon,
        }
    }

    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Vanilla | Self::Horizon => None,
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
    /// Optional per-instance garbage collector override (`None` inherits launcher default).
    #[serde(default)]
    pub gc: Option<String>,
    /// Optional per-instance JVM flavor override (`None` inherits launcher default).
    #[serde(default)]
    pub java_vm: Option<String>,
    /// Optional per-instance wrapper/runner command override (`None` inherits launcher default).
    #[serde(default)]
    pub wrapper_command: Option<String>,
    /// Optional custom path to a native Horizon (Rust) executable or AppImage.
    #[serde(default)]
    pub horizon_binary_path: Option<PathBuf>,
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
            gc: None,
            java_vm: None,
            wrapper_command: None,
            horizon_binary_path: None,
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

fn transliterate_cyrillic(c: char) -> Option<&'static str> {
    Some(match c.to_lowercase().next()? {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' => "g",
        'д' => "d",
        'е' => "e",
        'ё' => "yo",
        'ж' => "zh",
        'з' => "z",
        'и' => "i",
        'й' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' => "u",
        'ф' => "f",
        'х' => "kh",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "shch",
        'ъ' | 'ь' => "",
        'ы' => "y",
        'э' => "e",
        'ю' => "yu",
        'я' => "ya",
        'є' => "ye",
        'і' => "i",
        'ї' => "yi",
        'ґ' => "g",
        _ => return None,
    })
}

fn is_windows_reserved_name(name: &str) -> bool {
    matches!(
        name,
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

fn slug(name: &str) -> String {
    let mut out = String::with_capacity(name.len().min(48));
    let mut prev_dash = true;
    for c in name.chars() {
        if let Some(latin) = transliterate_cyrillic(c) {
            if !latin.is_empty() {
                out.push_str(latin);
                prev_dash = false;
            }
        } else if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let clean = out.trim_matches('-').to_owned();
    if clean.is_empty() {
        "instance".to_owned()
    } else if is_windows_reserved_name(&clean) {
        format!("{clean}-1")
    } else {
        clean
    }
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
    /// SHA-1 of a local JAR/ZIP content file, used for exact provider lookups.
    pub mod_sha1: Option<String>,
    /// Provider project identifier read from a JAR manifest, when available.
    pub mod_id: Option<String>,
    /// Author/project metadata resolved in the background from a public catalog.
    pub author: Option<String>,
    pub icon_path: Option<PathBuf>,
    pub project_url: Option<String>,
    pub provider: Option<String>,
    pub project_id: Option<String>,
}

const CONTENT_DIRS: [&str; 4] = ["mods", "shaderpacks", "resourcepacks", "texturepacks"];

pub(crate) fn files(layout: &Layout, id: &str) -> Result<Vec<InstanceFile>> {
    use rayon::prelude::*;

    if !is_plain_name(id) {
        bail!("invalid instance id");
    }
    let root = layout.instance(id);
    let mut entries_to_scan = Vec::new();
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
            entries_to_scan.push((category, path, filename));
        }
    }

    let mut out: Vec<InstanceFile> = entries_to_scan
        .into_par_iter()
        .map(|(category, path, filename)| {
            let enabled = !filename.ends_with(".disabled");
            let active_name = filename.strip_suffix(".disabled").unwrap_or(&filename);
            let (name, version, mod_id) = if category == "mods" {
                mod_metadata(&path, active_name)
            } else if category == "shaderpacks" {
                let stem = Path::new(active_name)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .filter(|stem| !stem.trim().is_empty())
                    .unwrap_or(active_name);
                let (display_name, display_version) = shaderpack_name_and_version(stem);
                (display_name, display_version, None)
            } else {
                (active_name.to_owned(), "—".to_owned(), None)
            };
            // Hashing potentially large mod JARs is deferred to the core
            // background worker after the local file list has been emitted.
            InstanceFile {
                category: category.to_owned(),
                filename,
                name,
                version,
                enabled,
                mod_sha1: None,
                mod_id,
                author: None,
                icon_path: None,
                project_url: None,
                provider: None,
                project_id: None,
            }
        })
        .collect();
    out.sort_by(|left, right| {
        left.category.cmp(&right.category).then_with(|| {
            left.name
                .to_lowercase()
                .cmp(&right.name.to_lowercase())
        })
    });
    Ok(out)
}


fn shaderpack_name_and_version(stem: &str) -> (String, String) {
    // Shaderpack archives commonly use names such as
    // `ComplementaryReimagined_r5.5.1.zip`, `BSL_v8.2.02.zip`, or
    // `Sildurs-Vibrant-v1.50.zip`. Keep the version visible when the provider
    // can only identify the project by its name instead of an exact file hash.
    let mut version_start = None;
    for (index, character) in stem.char_indices() {
        if !matches!(character, '-' | '_' | ' ') {
            continue;
        }
        let suffix = &stem[index + character.len_utf8()..];
        let has_version_marker = suffix
            .chars()
            .next()
            .is_some_and(|character| matches!(character, 'v' | 'V' | 'r' | 'R'));
        let numeric = suffix
            .trim_start_matches(|character| matches!(character, 'v' | 'V' | 'r' | 'R'));
        let version_like = (numeric.contains('.') || has_version_marker)
            && numeric.chars().any(|character| character.is_ascii_digit())
            && numeric.chars().all(|character| {
                character.is_ascii_digit() || matches!(character, '.' | '-' | '+' | 'x' | 'X')
            });
        if version_like {
            version_start = Some(index);
        }
    }

    if let Some(index) = version_start {
        let name = stem[..index]
            .trim_end_matches(|character| matches!(character, '-' | '_' | ' '))
            .trim()
            .to_owned();
        let version = stem[index + 1..].trim().to_owned();
        if !name.is_empty() && !version.is_empty() {
            return (name, version);
        }
    }
    (stem.to_owned(), "—".to_owned())
}

fn mod_metadata(path: &std::path::Path, fallback: &str) -> (String, String, Option<String>) {
    use std::io::Read;
    let Ok(file) = fs::File::open(path) else {
        return (fallback.to_owned(), "—".into(), None);
    };
    let Ok(mut zip) = zip::ZipArchive::new(file) else {
        return (fallback.to_owned(), "—".into(), None);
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
        const MAX_METADATA_BYTES: u64 = 512 * 1024;
        let mut text = String::new();
        if (&mut entry)
            .take(MAX_METADATA_BYTES)
            .read_to_string(&mut text)
            .is_err()
        {
            continue;
        }
        if candidate == "mcmod.info" {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                // Legacy Forge metadata is usually an array, while some
                // launchers wrap the entries in a `modList` property.
                let entry = json
                    .as_array()
                    .and_then(|entries| entries.first())
                    .or_else(|| {
                        json.get("modList")
                            .and_then(serde_json::Value::as_array)
                            .and_then(|entries| entries.first())
                    })
                    .unwrap_or(&json);
                let name = entry
                    .get("name")
                    .or_else(|| entry.get("modid"))
                    .or_else(|| entry.get("modId"))
                    .and_then(|value| value.as_str())
                    .unwrap_or(fallback)
                    .to_owned();
                let version = entry
                    .get("version")
                    .and_then(|value| value.as_str())
                    .unwrap_or("—")
                    .to_owned();
                let mod_id = entry
                    .get("modid")
                    .or_else(|| entry.get("modId"))
                    .and_then(|value| value.as_str())
                    .map(str::to_owned);
                return (name, version, mod_id);
            }
        } else if candidate.ends_with(".json") {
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
                let mod_id = json
                    .get("id")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned);
                return (name, version, mod_id);
            }
        } else {
            let mut display_name = None;
            let mut mod_id = None;
            let mut version = None;
            for line in text.lines() {
                let Some((key, raw_value)) = line.trim().split_once('=') else {
                    continue;
                };
                let key = key.trim();
                let value = raw_value
                    .trim()
                    .trim_matches('\"')
                    .trim_matches('\'')
                    .to_owned();
                if key == "displayName" && display_name.is_none() {
                    display_name = Some(value);
                } else if key == "modId" && mod_id.is_none() {
                    mod_id = Some(value);
                } else if key == "version" && version.is_none() {
                    version = Some(value);
                }
            }
            if display_name.is_some() || mod_id.is_some() || version.is_some() {
                return (
                    display_name.unwrap_or_else(|| fallback.to_owned()),
                    version.unwrap_or_else(|| "—".into()),
                    mod_id,
                );
            }
        }
    }
    (fallback.to_owned(), "—".into(), None)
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
    fn installed_mod_file_hash_is_deferred_until_after_list_display() {
        let temp = tempfile::tempdir().expect("temporary directory");
        let layout = Layout::new(temp.path().to_path_buf());
        let instance = test_instance(&layout);
        let mods_dir = layout.instance(&instance.id).join("mods");
        fs::create_dir_all(&mods_dir).expect("mods directory");
        let bytes = b"local mod jar bytes";
        fs::write(mods_dir.join("sample-mod.jar"), bytes).expect("mod file");

        let files = files(&layout, &instance.id).expect("instance files");
        let file = files.iter().find(|file| file.filename == "sample-mod.jar")
            .expect("mod should be listed");
        assert!(file.mod_sha1.is_none(), "hashing is deferred until after the local list is shown");
        assert!(file.project_url.is_none());
        assert!(file.icon_path.is_none());
    }

    #[test]
    fn shaderpack_names_keep_the_version_from_common_archive_suffixes() {
        assert_eq!(
            shaderpack_name_and_version("ComplementaryReimagined_r5.5.1"),
            ("ComplementaryReimagined".into(), "r5.5.1".into()),
        );
        assert_eq!(
            shaderpack_name_and_version("BSL_v8.2.02"),
            ("BSL".into(), "v8.2.02".into()),
        );
        assert_eq!(
            shaderpack_name_and_version("ShaderPack_v5"),
            ("ShaderPack".into(), "v5".into()),
        );
        assert_eq!(
            shaderpack_name_and_version("Sildurs Vibrant Shaders"),
            ("Sildurs Vibrant Shaders".into(), "—".into()),
        );
    }

    #[test]
    fn shaderpack_archives_are_listed_with_clean_names_and_deferred_hashes() {
        let temp = tempfile::tempdir().expect("temporary directory");
        let layout = Layout::new(temp.path().to_path_buf());
        let instance = test_instance(&layout);
        let shaderpacks_dir = layout.instance(&instance.id).join("shaderpacks");
        fs::create_dir_all(&shaderpacks_dir).expect("shaderpacks directory");
        fs::write(
            shaderpacks_dir.join("ComplementaryReimagined_r5.5.1.zip"),
            b"shaderpack archive bytes",
        )
        .expect("shaderpack archive");

        let files = files(&layout, &instance.id).expect("instance files");
        let shaderpack = files
            .iter()
            .find(|file| file.category == "shaderpacks")
            .expect("shaderpack should be listed");
        assert_eq!(shaderpack.name, "ComplementaryReimagined");
        assert_eq!(shaderpack.version, "r5.5.1");
        assert!(shaderpack.mod_sha1.is_none(), "hashing is deferred until after list display");
        assert!(shaderpack.project_url.is_none());
    }

    #[test]
    fn legacy_mcmod_info_provides_mod_name_id_and_version() {
        use std::io::Write;

        let temp = tempfile::tempdir().expect("temporary directory");
        let jar_path = temp.path().join("legacy.jar");
        let mut archive = zip::ZipWriter::new(std::fs::File::create(&jar_path).expect("jar file"));
        archive
            .start_file("mcmod.info", zip::write::SimpleFileOptions::default())
            .expect("mcmod.info entry");
        archive
            .write_all(br#"[{"modid":"examplemod","name":"Example Mod","version":"2.4.1"}]"#)
            .expect("write metadata");
        archive.finish().expect("finish jar");

        assert_eq!(
            mod_metadata(&jar_path, "legacy.jar"),
            (
                "Example Mod".to_owned(),
                "2.4.1".to_owned(),
                Some("examplemod".to_owned()),
            ),
        );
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
                mod_sha1: None,
                mod_id: None,
                author: None,
                icon_path: None,
                project_url: None,
                provider: None,
                project_id: None,
            },
            InstanceFile {
                category: "resourcepacks".into(),
                filename: "example.jar.disabled".into(),
                name: "Example pack".into(),
                version: "—".into(),
                enabled: false,
                mod_sha1: None,
                mod_id: None,
                author: None,
                icon_path: None,
                project_url: None,
                provider: None,
                project_id: None,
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

    #[test]
    fn slug_uses_clean_name_with_cyrillic_transliteration() {
        assert_eq!(slug("My Modpack 1.21"), "my-modpack-1-21");
        assert_eq!(slug("Моя Сборка!!!"), "moya-sborka");
        assert_eq!(slug("Щука & Ёжик"), "shchuka-yozhik");
        assert_eq!(slug("con"), "con-1");
        assert_eq!(slug("   "), "instance");
    }
}
