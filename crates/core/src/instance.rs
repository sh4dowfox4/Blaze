use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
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
    Fabric {
        version: String,
    },
    Forge {
        version: String,
    },
    NeoForge {
        version: String,
    },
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
            Self::Fabric { version } | Self::Forge { version } | Self::NeoForge { version } => {
                Some(version)
            }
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

/// Which catalog project an instance was installed from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModpackOrigin {
    /// Catalog provider key: modrinth, curseforge, custom, horizon.
    pub provider: String,
    pub project_id: String,
    #[serde(default)]
    pub title: String,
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
    /// Catalog modpack this instance was installed from, when applicable.
    #[serde(default)]
    pub modpack: Option<ModpackOrigin>,
    /// Total time the game process spent running for this instance.
    #[serde(default)]
    pub playtime_seconds: u64,
}

fn default_window_width() -> u32 {
    1280
}
fn default_window_height() -> u32 {
    720
}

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
            modpack: None,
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
    // Trim dashes in place to avoid a second allocation for every instance.
    let start = out.len() - out.trim_start_matches('-').len();
    out.drain(..start);
    out.truncate(out.trim_end_matches('-').len());
    if out.is_empty() {
        "instance".to_owned()
    } else if is_windows_reserved_name(&out) {
        format!("{out}-1")
    } else {
        out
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
    // Cached key avoids allocating a lowercase copy on every comparison.
    all.sort_by_cached_key(|i| i.name.to_lowercase());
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
        let Some(extension) = crate::detect_image_extension(&icon_bytes) else {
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
        "mods",
        "config",
        "resourcepacks",
        "shaderpacks",
        "saves",
        "screenshots",
        "defaultconfigs",
        "kubejs",
        "scripts",
        "datapacks",
    ];
    const FILES: &[&str] = &[
        "options.txt",
        "servers.dat",
        "optionsof.txt",
        "optionsshaders.txt",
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

fn next_copy_name(base: &str, existing: &[String]) -> String {
    let base = base.trim();
    let stem = if let Some(index) = base.rfind(" (") {
        let suffix = &base[index + 2..];
        match suffix.strip_suffix(')') {
            Some(number) if !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) => {
                &base[..index]
            }
            _ => base,
        }
    } else {
        base
    };
    for n in 1u32.. {
        let candidate = format!("{stem} ({n})");
        if !existing
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
    }
    unreachable!()
}

fn copy_instance_files(source: &Path, destination: &Path, depth: usize) -> Result<()> {
    if depth > 64 {
        bail!("Instance folder nesting is too deep.");
    }
    fs::create_dir_all(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            // Never follow links out of the instance being copied.
            continue;
        }
        let name = entry.file_name();
        if depth == 0 && name == "instance.json" {
            continue;
        }
        let from = entry.path();
        let to = destination.join(&name);
        if file_type.is_dir() {
            copy_instance_files(&from, &to, depth + 1)?;
        } else if file_type.is_file() {
            fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

pub(crate) fn copy(layout: &Layout, id: &str) -> Result<Instance> {
    if !is_plain_name(id) {
        bail!("invalid instance id");
    }
    let source = load(layout, id)?;
    let source_dir = layout.instance(id);
    let existing_names: Vec<String> = list(layout).into_iter().map(|item| item.name).collect();
    let new_name = next_copy_name(&source.name, &existing_names);

    let mut copy = source.clone();
    copy.id.clear();
    copy.name = new_name;
    copy.playtime_seconds = 0;
    copy.season = None;
    copy.icon_path = None;
    let mut saved = save(layout, copy)?;
    let destination_dir = layout.instance(&saved.id);

    let copy_result = copy_instance_files(&source_dir, &destination_dir, 0);
    if let Err(error) = copy_result {
        let _ = delete(layout, &saved.id);
        return Err(error);
    }

    if let Some(icon) = source.icon_path.as_ref() {
        if let Ok(relative) = icon.strip_prefix(&source_dir) {
            let mapped = destination_dir.join(relative);
            if mapped.is_file() {
                saved.icon_path = Some(mapped);
            }
        } else if icon.is_file() {
            let filename = icon
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.is_empty())
                .unwrap_or("icon.png");
            let target = destination_dir.join(filename);
            if fs::copy(icon, &target).is_ok() {
                saved.icon_path = Some(target);
            }
        }
    }

    if let Err(error) = write_json(&destination_dir.join("instance.json"), &saved) {
        let _ = delete(layout, &saved.id);
        return Err(error);
    }
    Ok(saved)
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
    write_json(&layout.instance(id).join("instance.json"), &instance)?;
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

/// One entry in the instance directory browser used by the share dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceTreeEntry {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
}

/// Summary of dragging external files into an instance content tab.
#[derive(Clone, Debug, Default)]
pub struct DroppedImportSummary {
    pub imported: usize,
    pub skipped: Vec<String>,
    pub errors: Vec<String>,
}

const CONTENT_DIRS: [&str; 4] = ["mods", "shaderpacks", "resourcepacks", "texturepacks"];

fn is_horizon_instance(layout: &Layout, id: &str) -> bool {
    load(layout, id)
        .map(|instance| matches!(instance.loader, Loader::Horizon))
        .unwrap_or(false)
}

fn category_dir_name(horizon_instance: bool, category: &str) -> &str {
    if horizon_instance && category == "mods" {
        "horizon-mods"
    } else {
        category
    }
}

/// Resolves a content file path using the instance's real directory layout
/// (Horizon instances store mods in `horizon-mods/`, not `mods/`).
pub(crate) fn content_file_path(
    layout: &Layout,
    id: &str,
    category: &str,
    filename: &str,
) -> Result<PathBuf> {
    if !is_plain_name(id)
        || !is_plain_name(filename)
        || filename.contains(['/', '\\'])
        || !CONTENT_DIRS.contains(&category)
    {
        bail!("invalid content file path");
    }
    let horizon = is_horizon_instance(layout, id);
    let root = layout.instance(id);
    let preferred = root
        .join(category_dir_name(horizon, category))
        .join(filename);
    if preferred.is_file() {
        return Ok(preferred);
    }
    // Instances migrated between loader types (or edited outside Blaze) may
    // still keep Horizon mods in `mods/` or regular jars in `horizon-mods/`.
    if category == "mods" {
        let alternate = if horizon { "mods" } else { "horizon-mods" };
        let candidate = root.join(alternate).join(filename);
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Ok(preferred)
}

pub(crate) fn files(layout: &Layout, id: &str) -> Result<Vec<InstanceFile>> {
    use rayon::prelude::*;

    if !is_plain_name(id) {
        bail!("invalid instance id");
    }
    let root = layout.instance(id);
    let horizon_instance = is_horizon_instance(layout, id);
    if horizon_instance {
        migrate_horizon_instance(&root);
    }
    let horizon_enabled = if horizon_instance {
        horizon_enabled_mod_ids(&root)
    } else {
        std::collections::HashSet::new()
    };
    let mut entries_to_scan = Vec::new();
    for category in CONTENT_DIRS {
        let directory = category_dir_name(horizon_instance, category);
        let dir = root.join(directory);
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
            let active_name = filename.strip_suffix(".disabled").unwrap_or(&filename);
            let (name, version, mod_id, author) = if category == "mods" {
                mod_metadata(&path, active_name)
            } else if category == "shaderpacks" {
                let stem = Path::new(active_name)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .filter(|stem| !stem.trim().is_empty())
                    .unwrap_or(active_name);
                let (display_name, display_version) = shaderpack_name_and_version(stem);
                (display_name, display_version, None, None)
            } else {
                (active_name.to_owned(), "—".to_owned(), None, None)
            };
            let horizon_mod = horizon_instance && category == "mods";
            let active_stem = Path::new(active_name)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(active_name);
            let horizon_mod_id = mod_id.as_deref().unwrap_or(active_stem);
            let enabled = if horizon_mod {
                !filename.ends_with(".disabled") && horizon_enabled.contains(horizon_mod_id)
            } else {
                !filename.ends_with(".disabled")
            };
            let horizon_project_id = horizon_mod
                .then(|| horizon_project_id_for(horizon_mod_id))
                .flatten();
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
                author: if horizon_mod {
                    author.or_else(|| Some("Horizon community".to_owned()))
                } else {
                    author
                },
                icon_path: None,
                project_url: None,
                provider: horizon_mod.then(|| "Horizon".to_owned()),
                project_id: horizon_project_id,
            }
        })
        .collect();
    out.sort_by_cached_key(|file| (file.category.clone(), file.name.to_lowercase()));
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
        let numeric =
            suffix.trim_start_matches(|character| matches!(character, 'v' | 'V' | 'r' | 'R'));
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

fn mod_metadata(
    path: &std::path::Path,
    fallback: &str,
) -> (String, String, Option<String>, Option<String>) {
    use std::io::Read;
    let Ok(file) = fs::File::open(path) else {
        return (fallback.to_owned(), "—".into(), None, None);
    };
    let Ok(mut zip) = zip::ZipArchive::new(file) else {
        return (fallback.to_owned(), "—".into(), None, None);
    };
    for candidate in [
        "fabric.mod.json",
        "META-INF/mods.toml",
        "META-INF/neoforge.mods.toml",
        "mcmod.info",
        "horizon-mod.toml",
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
        if candidate == "horizon-mod.toml" {
            let value_for = |key: &str| -> Option<String> {
                text.lines().find_map(|line| {
                    let line = line.trim();
                    let rest = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
                    let value = rest.trim().trim_matches('"').trim_matches('\'');
                    (!value.is_empty()).then(|| value.to_owned())
                })
            };
            let name = value_for("name")
                .or_else(|| value_for("id"))
                .unwrap_or_else(|| fallback.to_owned());
            let version = value_for("version").unwrap_or_else(|| "—".into());
            let mod_id = value_for("id");
            let authors = text.lines().find_map(|line| {
                let rest = line
                    .trim()
                    .strip_prefix("authors")?
                    .trim_start()
                    .strip_prefix('=')?
                    .trim();
                let inner = rest.strip_prefix('[')?.strip_suffix(']')?;
                let list: Vec<String> = inner
                    .split(',')
                    .map(|item| item.trim().trim_matches('"').trim_matches('\'').to_owned())
                    .filter(|item| !item.is_empty())
                    .collect();
                (!list.is_empty()).then(|| list.join(", "))
            });
            return (name, version, mod_id, authors);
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
                let author = entry
                    .get("authorList")
                    .and_then(serde_json::Value::as_array)
                    .map(|authors| {
                        let mut joined = String::with_capacity(authors.len() * 12);
                        for author in authors.iter().filter_map(|value| value.as_str()) {
                            if !joined.is_empty() {
                                joined.push_str(", ");
                            }
                            joined.push_str(author);
                        }
                        joined
                    })
                    .filter(|value| !value.is_empty());
                return (name, version, mod_id, author);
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
                let author = json
                    .get("authors")
                    .and_then(serde_json::Value::as_array)
                    .map(|authors| {
                        let mut joined = String::with_capacity(authors.len() * 12);
                        for author in authors.iter().filter_map(|value| {
                            value
                                .as_str()
                                .or_else(|| value.get("name").and_then(|v| v.as_str()))
                        }) {
                            if !joined.is_empty() {
                                joined.push_str(", ");
                            }
                            joined.push_str(author);
                        }
                        joined
                    })
                    .filter(|value| !value.is_empty());
                return (name, version, mod_id, author);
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
                    None,
                );
            }
        }
    }
    (fallback.to_owned(), "—".into(), None, None)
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
    let horizon_instance = is_horizon_instance(layout, id);
    for category in CONTENT_DIRS {
        let path = root
            .join(category_dir_name(horizon_instance, category))
            .join(filename);
        if path.is_file() {
            return Ok(path);
        }
    }
    bail!("file not found")
}

fn is_horizon_mod_path(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == "horizon-mods" || name == "horizon-mods.disabled")
}

fn horizon_mod_id_for(path: &Path, filename: &str, known: Option<&str>) -> String {
    if let Some(id) = known {
        return id.to_owned();
    }
    let active = filename.strip_suffix(".disabled").unwrap_or(filename);
    mod_metadata(path, active)
        .2
        .unwrap_or_else(|| active.strip_suffix(".hmod").unwrap_or(active).to_owned())
}

pub(crate) fn toggle_file(layout: &Layout, id: &str, filename: &str) -> Result<()> {
    let path = content_file(layout, id, filename)?;
    let horizon_mod = is_horizon_instance(layout, id) && is_horizon_mod_path(&path);
    let mod_id = horizon_mod.then(|| horizon_mod_id_for(&path, filename, None));
    let target = if let Some(base) = filename.strip_suffix(".disabled") {
        path.with_file_name(base)
    } else {
        path.with_file_name(format!("{filename}.disabled"))
    };
    if target.exists() {
        bail!("target file already exists");
    }
    let enabling = filename.ends_with(".disabled");
    fs::rename(path, target)?;
    if let Some(mod_id) = mod_id {
        set_horizon_mod_enabled(&layout.instance(id), &mod_id, enabling)?;
    }
    Ok(())
}

pub(crate) fn delete_file(layout: &Layout, id: &str, filename: &str) -> Result<()> {
    let path = content_file(layout, id, filename)?;
    let horizon_mod = is_horizon_instance(layout, id) && is_horizon_mod_path(&path);
    let mod_id = horizon_mod.then(|| horizon_mod_id_for(&path, filename, None));
    fs::remove_file(&path)?;
    if let Some(mod_id) = mod_id {
        remove_horizon_instance_mod(&layout.instance(id), &mod_id)?;
    }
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

    let path = content_file_path(layout, id, category, filename)?;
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
    let horizon_instance = is_horizon_instance(layout, id);
    for file in files {
        if file.enabled == enabled {
            continue;
        }

        let path = category_file(layout, id, &file.category, &file.filename)?;
        let horizon_mod = horizon_instance && file.category == "mods" && is_horizon_mod_path(&path);
        let mod_id =
            horizon_mod.then(|| horizon_mod_id_for(&path, &file.filename, file.mod_id.as_deref()));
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
        if let Some(mod_id) = mod_id {
            set_horizon_mod_enabled(&layout.instance(id), &mod_id, enabled)?;
        }
    }

    Ok(())
}

/// Delete a group of content files from an instance.
pub(crate) fn delete_files(layout: &Layout, id: &str, files: &[InstanceFile]) -> Result<()> {
    let horizon_instance = is_horizon_instance(layout, id);
    for file in files {
        let path = category_file(layout, id, &file.category, &file.filename)?;
        let horizon_mod = horizon_instance && file.category == "mods" && is_horizon_mod_path(&path);
        let mod_id =
            horizon_mod.then(|| horizon_mod_id_for(&path, &file.filename, file.mod_id.as_deref()));
        fs::remove_file(&path)?;
        if let Some(mod_id) = mod_id {
            remove_horizon_instance_mod(&layout.instance(id), &mod_id)?;
        }
    }

    Ok(())
}

fn hidden_from_tree(relative: &str) -> bool {
    let first = relative.split('/').next().unwrap_or(relative);
    let lower = first.to_ascii_lowercase();
    first.starts_with('.')
        || lower == "instance.json"
        || lower == "logs"
        || lower == "crash-reports"
        || lower == "screenshots"
        || lower == "missing-mods.txt"
        || lower.starts_with("season-icon")
        || matches!(
            lower.as_str(),
            "icon.png" | "icon.jpg" | "icon.jpeg" | "icon.webp" | "icon.gif"
        )
}

/// Lists the instance's user content as a flat tree of relative paths.
pub(crate) fn tree(layout: &Layout, id: &str) -> Result<Vec<InstanceTreeEntry>> {
    if !is_plain_name(id) {
        bail!("invalid instance id");
    }
    let root = layout.instance(id);
    if !root.is_dir() {
        bail!("instance folder not found");
    }
    const MAX_TREE_ENTRIES: usize = 20_000;
    const MAX_TREE_DEPTH: usize = 24;

    fn walk(
        dir: &Path,
        prefix: &str,
        depth: usize,
        out: &mut Vec<InstanceTreeEntry>,
    ) -> Result<()> {
        if depth > MAX_TREE_DEPTH {
            bail!("Instance folder nesting is too deep.");
        }
        let entries = fs::read_dir(dir)?;
        let mut children = Vec::new();
        for entry in entries {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let relative = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            if hidden_from_tree(&relative) {
                continue;
            }
            if !file_type.is_dir() && !file_type.is_file() {
                continue;
            }
            let size = if file_type.is_file() {
                entry.metadata().map(|metadata| metadata.len()).unwrap_or(0)
            } else {
                0
            };
            children.push((name.to_owned(), relative, file_type.is_dir(), size));
        }
        children.sort_by(|left, right| {
            right
                .2
                .cmp(&left.2)
                .then_with(|| left.0.to_lowercase().cmp(&right.0.to_lowercase()))
        });
        for (name, relative, is_dir, size) in children {
            if out.len() >= MAX_TREE_ENTRIES {
                bail!("Instance contains too many files to list for sharing.");
            }
            out.push(InstanceTreeEntry {
                path: relative.clone(),
                is_dir,
                size,
            });
            if is_dir {
                walk(&dir.join(&name), &relative, depth + 1, out)?;
            }
        }
        Ok(())
    }

    let mut out = Vec::new();
    walk(&root, "", 0, &mut out)?;
    Ok(out)
}

fn write_zip_folder(source: &Path, destination: &Path) -> Result<()> {
    use std::io::{Read as _, Write as _};
    const MAX_FOLDER_BYTES: u64 = 512 * 1024 * 1024;
    const MAX_FOLDER_FILES: usize = 20_000;
    const MAX_FOLDER_DEPTH: usize = 24;

    fn walk(
        root: &Path,
        dir: &Path,
        prefix: &str,
        depth: usize,
        zip: &mut zip::ZipWriter<fs::File>,
        options: zip::write::SimpleFileOptions,
        files: &mut usize,
        total_bytes: &mut u64,
    ) -> Result<()> {
        if depth > MAX_FOLDER_DEPTH {
            bail!("Dropped folder nesting is too deep.");
        }
        let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let file_type = entry.file_type()?;
            if file_type.is_symlink() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let relative = if prefix.is_empty() {
                name.to_owned()
            } else {
                format!("{prefix}/{name}")
            };
            if file_type.is_dir() {
                walk(
                    root,
                    &entry.path(),
                    &relative,
                    depth + 1,
                    zip,
                    options,
                    files,
                    total_bytes,
                )?;
            } else if file_type.is_file() {
                *files += 1;
                if *files > MAX_FOLDER_FILES {
                    bail!("Dropped folder contains too many files.");
                }
                let size = entry.metadata()?.len();
                *total_bytes = total_bytes.saturating_add(size);
                if *total_bytes > MAX_FOLDER_BYTES {
                    bail!("Dropped folder exceeds the 512 MiB limit.");
                }
                zip.start_file(relative, options)?;
                let mut input = fs::File::open(entry.path())?;
                let mut buffer = [0_u8; 64 * 1024];
                loop {
                    let read = input.read(&mut buffer)?;
                    if read == 0 {
                        break;
                    }
                    zip.write_all(&buffer[..read])?;
                }
            }
        }
        let _ = root;
        Ok(())
    }

    let file_name = destination
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("pack.zip");
    let temp = destination.with_file_name(format!(".{file_name}.part"));
    let result = (|| -> Result<()> {
        let file = fs::File::create(&temp)?;
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let mut files = 0usize;
        let mut total_bytes = 0u64;
        walk(
            source,
            source,
            "",
            0,
            &mut zip,
            options,
            &mut files,
            &mut total_bytes,
        )?;
        if files == 0 {
            bail!("The dropped folder is empty.");
        }
        zip.finish()?;
        fs::rename(&temp, destination)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn read_horizon_manifest_text(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let file = fs::File::open(path).ok()?;
    let mut archive = zip::ZipArchive::new(file).ok()?;
    let mut entry = archive.by_name("horizon-mod.toml").ok()?;
    let mut text = String::new();
    (&mut entry)
        .take(512 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

pub(crate) fn horizon_package_is_native(path: &Path) -> bool {
    read_horizon_manifest_text(path)
        .is_some_and(|text| text.lines().any(|line| line.trim() == "[native]"))
}

pub(crate) fn horizon_mod_id_from_package(path: &Path, fallback: &str) -> String {
    let extracted = read_horizon_manifest_text(path).and_then(|text| {
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("id") {
                let rest = rest.trim_start();
                if let Some(rest) = rest.strip_prefix('=') {
                    let value = rest.trim().trim_matches('"').trim_matches('\'');
                    if is_plain_name(value) {
                        return Some(value.to_owned());
                    }
                }
            }
        }
        None
    });
    extracted.unwrap_or_else(|| fallback.to_owned())
}

const HORIZON_MODS_FILE: &str = "horizon-mods.txt";

fn migrate_native_horizon_mods(instance_dir: &Path) {
    let mods_dir = instance_dir.join("horizon-mods");
    let Ok(entries) = fs::read_dir(&mods_dir) else {
        return;
    };
    let native_dir = instance_dir.join("horizon-native-mods");
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() || !horizon_package_is_native(&path) {
            continue;
        }
        let Some(name) = path.file_name() else {
            continue;
        };
        if fs::create_dir_all(&native_dir).is_err() {
            continue;
        }
        let destination = native_dir.join(name);
        if destination.exists() {
            continue;
        }
        let _ = fs::rename(&path, &destination);
    }
}

pub(crate) fn migrate_horizon_instance(instance_dir: &Path) {
    let _ = migrate_horizon_mod_list(instance_dir);
    migrate_native_horizon_mods(instance_dir);
}

fn horizon_project_id_for(mod_id: &str) -> Option<String> {
    let valid = !mod_id.is_empty()
        && mod_id.len() <= 128
        && mod_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    valid.then(|| mod_id.to_owned())
}

fn horizon_enabled_mod_ids(instance_dir: &Path) -> std::collections::HashSet<String> {
    fs::read_to_string(instance_dir.join(HORIZON_MODS_FILE))
        .map(|text| {
            text.lines()
                .filter_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    if value.trim() != "true" {
                        return None;
                    }
                    let id = key.trim().strip_prefix("mod.")?;
                    (!id.is_empty()).then(|| id.to_owned())
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Converts bare mod-id lines written by earlier Blaze builds into Horizon's
/// `mod.<id>:true` format.
pub(crate) fn migrate_horizon_mod_list(instance_dir: &Path) -> Result<bool> {
    let path = instance_dir.join(HORIZON_MODS_FILE);
    let Ok(existing) = fs::read_to_string(&path) else {
        return Ok(false);
    };
    let mut proper_keys: std::collections::HashSet<String> = existing
        .lines()
        .filter_map(|line| {
            line.trim()
                .split_once(':')
                .map(|(key, _)| key.trim().to_owned())
        })
        .filter(|key| key.starts_with("mod."))
        .collect();
    let mut lines = Vec::new();
    let mut changed = false;
    for raw in existing.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !trimmed.contains(':') && is_plain_name(trimmed) && !trimmed.contains('.') {
            let key = format!("mod.{trimmed}");
            changed = true;
            if proper_keys.insert(key.clone()) {
                lines.push(format!("{key}:true"));
            }
            continue;
        }
        lines.push(trimmed.to_owned());
    }
    if changed {
        let mut content = lines.join("\n");
        if !content.is_empty() {
            content.push('\n');
        }
        fs::write(&path, content).with_context(|| format!("cannot update {}", path.display()))?;
    }
    Ok(changed)
}

pub(crate) fn set_horizon_mod_enabled(
    instance_dir: &Path,
    mod_id: &str,
    enabled: bool,
) -> Result<()> {
    if mod_id.is_empty() || mod_id.contains(['.', ':', '/', '\\']) || !is_plain_name(mod_id) {
        bail!("invalid Horizon mod id");
    }
    let path = instance_dir.join(HORIZON_MODS_FILE);
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let key = format!("mod.{mod_id}");
    let mut lines: Vec<String> = existing
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| {
            let ours = match line.split_once(':') {
                Some((key_part, _)) => key_part.trim() == key.as_str(),
                None => *line == mod_id || *line == key.as_str(),
            };
            !ours
        })
        .map(str::to_owned)
        .collect();
    lines.push(format!("{key}:{}", if enabled { "true" } else { "false" }));
    let mut content = lines.join("\n");
    content.push('\n');
    fs::write(&path, content).with_context(|| format!("cannot update {}", path.display()))?;
    Ok(())
}

fn remove_horizon_instance_mod(instance_dir: &Path, mod_id: &str) -> Result<()> {
    let path = instance_dir.join(HORIZON_MODS_FILE);
    let Ok(existing) = fs::read_to_string(&path) else {
        return Ok(());
    };
    let key = format!("mod.{mod_id}");
    let lines: Vec<&str> = existing
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| {
            let ours = match line.split_once(':') {
                Some((key_part, _)) => key_part.trim() == key.as_str(),
                None => *line == mod_id || *line == key.as_str(),
            };
            !ours
        })
        .collect();
    let mut content = lines.join("\n");
    if !content.is_empty() {
        content.push('\n');
    }
    fs::write(&path, content).with_context(|| format!("cannot update {}", path.display()))?;
    Ok(())
}

/// Copies or zips dropped files/folders into the selected instance tab.
pub(crate) fn import_dropped_files(
    layout: &Layout,
    id: &str,
    category: &str,
    paths: &[PathBuf],
) -> Result<DroppedImportSummary> {
    if !is_plain_name(id) {
        bail!("invalid instance id");
    }
    let directory = match category {
        "mods" => "mods",
        "shaderpacks" => "shaderpacks",
        "resourcepacks" => "resourcepacks",
        "texturepacks" => "texturepacks",
        _ => bail!("unsupported content category: {category}"),
    };
    let instance_dir = layout.instance(id);
    let instance = load(layout, id)?;
    let horizon = matches!(instance.loader, Loader::Horizon);
    let destination_dir = instance_dir.join(if horizon && directory == "mods" {
        "horizon-mods"
    } else {
        directory
    });
    let mut summary = DroppedImportSummary::default();
    if paths.is_empty() {
        return Ok(summary);
    }
    fs::create_dir_all(&destination_dir)?;

    for source in paths {
        let file_name = source
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_owned();
        let metadata = match fs::symlink_metadata(source) {
            Ok(metadata) => metadata,
            Err(error) => {
                summary
                    .errors
                    .push(format!("{}: {error}", source.display()));
                continue;
            }
        };
        if metadata.file_type().is_symlink() {
            summary.skipped.push(file_name);
            continue;
        }
        if metadata.is_file() {
            if !is_plain_name(&file_name) {
                summary.skipped.push(file_name);
                continue;
            }
            let lower = file_name.to_ascii_lowercase();
            let allowed = if category == "mods" {
                if horizon {
                    lower.ends_with(".hmod")
                } else {
                    lower.ends_with(".jar")
                }
            } else if horizon && category == "shaderpacks" {
                lower.ends_with(".zip") || lower.ends_with(".hshader")
            } else {
                lower.ends_with(".zip")
            };
            if !allowed {
                summary.skipped.push(file_name);
                continue;
            }
            if horizon && category == "mods" && horizon_package_is_native(source) {
                summary.errors.push(format!(
                    "{file_name}: native Horizon mods require a native Horizon build"
                ));
                continue;
            }
            let destination = destination_dir.join(&file_name);
            if let Err(error) = fs::copy(source, &destination) {
                summary.errors.push(format!("{file_name}: {error}"));
                continue;
            }
            if horizon && category == "mods" {
                let stem = destination
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .unwrap_or(&file_name);
                let mod_id = horizon_mod_id_from_package(&destination, stem);
                if let Err(error) = set_horizon_mod_enabled(&instance_dir, &mod_id, true) {
                    summary.errors.push(format!("horizon-mods.txt: {error}"));
                }
            }
            summary.imported += 1;
        } else if metadata.is_dir() {
            if category == "mods" || !is_plain_name(&file_name) {
                summary.skipped.push(file_name);
                continue;
            }
            let destination = destination_dir.join(format!("{file_name}.zip"));
            match write_zip_folder(source, &destination) {
                Ok(()) => summary.imported += 1,
                Err(error) => {
                    summary.errors.push(format!("{file_name}: {error:#}"));
                }
            }
        } else {
            summary.skipped.push(file_name);
        }
    }
    Ok(summary)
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
        let file = files
            .iter()
            .find(|file| file.filename == "sample-mod.jar")
            .expect("mod should be listed");
        assert!(
            file.mod_sha1.is_none(),
            "hashing is deferred until after the local list is shown"
        );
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
        assert!(
            shaderpack.mod_sha1.is_none(),
            "hashing is deferred until after list display"
        );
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
                None,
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
        fs::write(packs_dir.join("example.jar.disabled"), b"pack").expect("resource pack file");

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

#[cfg(test)]
mod feature_tests {
    use super::*;

    #[test]
    fn instance_tree_lists_user_content_only() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(tmp.path().to_path_buf());
        let saved = save(
            &layout,
            Instance {
                name: "Tree".into(),
                version: "1.21.1".into(),
                ..Instance::default()
            },
        )
        .expect("save");
        let root = layout.instance(&saved.id);
        fs::create_dir_all(root.join("mods/nested")).unwrap();
        fs::create_dir_all(root.join("config")).unwrap();
        fs::create_dir_all(root.join("logs")).unwrap();
        fs::write(root.join("options.txt"), b"opt").unwrap();
        fs::write(root.join("instance.json.placeholder"), b"x").unwrap();
        fs::write(root.join("icon.png"), b"icon").unwrap();
        fs::write(root.join("mods/a.jar"), b"jar").unwrap();
        fs::write(root.join("mods/nested/b.jar"), b"jar2").unwrap();
        fs::write(root.join("config/game.toml"), b"cfg").unwrap();
        fs::write(root.join("logs/latest.log"), b"log").unwrap();
        let entries = tree(&layout, &saved.id).expect("tree");
        let paths: Vec<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        assert!(paths.contains(&"mods"));
        assert!(paths.contains(&"mods/a.jar"));
        assert!(paths.contains(&"mods/nested/b.jar"));
        assert!(paths.contains(&"config/game.toml"));
        assert!(paths.contains(&"options.txt"));
        assert!(!paths.iter().any(|path| *path == "instance.json"));
        assert!(!paths.iter().any(|path| *path == "icon.png"));
        assert!(!paths.iter().any(|path| path.starts_with("logs")));
        assert!(
            entries
                .iter()
                .find(|entry| entry.path == "mods")
                .is_some_and(|entry| entry.is_dir)
        );
    }

    #[test]
    fn dropped_files_are_filtered_and_folders_zipped() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(tmp.path().to_path_buf());
        let saved = save(
            &layout,
            Instance {
                name: "Drops".into(),
                version: "1.21.1".into(),
                loader: Loader::Fabric {
                    version: "0.16.9".into(),
                },
                ..Instance::default()
            },
        )
        .expect("save");
        let source_dir = tmp.path().join("incoming");
        fs::create_dir_all(&source_dir).unwrap();
        let good_jar = source_dir.join("good.jar");
        let bad_txt = source_dir.join("readme.txt");
        fs::write(&good_jar, b"jar").unwrap();
        fs::write(&bad_txt, b"text").unwrap();
        let summary = import_dropped_files(
            &layout,
            &saved.id,
            "mods",
            &[good_jar.clone(), bad_txt.clone()],
        )
        .expect("import mods");
        assert_eq!(summary.imported, 1);
        assert_eq!(summary.skipped, vec!["readme.txt".to_owned()]);
        assert!(layout.instance(&saved.id).join("mods/good.jar").is_file());

        let shader_folder = source_dir.join("CoolShader");
        fs::create_dir_all(shader_folder.join("shaders")).unwrap();
        fs::write(shader_folder.join("shaders/core.glsl"), b"shader").unwrap();
        let summary = import_dropped_files(&layout, &saved.id, "shaderpacks", &[shader_folder])
            .expect("import shader folder");
        assert_eq!(summary.imported, 1);
        let zip_path = layout
            .instance(&saved.id)
            .join("shaderpacks/CoolShader.zip");
        assert!(zip_path.is_file());
        let mut archive = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
        assert!(archive.by_name("shaders/core.glsl").is_ok());
    }

    #[test]
    fn horizon_content_paths_use_the_horizon_mods_directory() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(tmp.path().to_path_buf());
        let saved = save(
            &layout,
            Instance {
                name: "Horizon".into(),
                version: "26.4.1".into(),
                loader: Loader::Horizon,
                ..Instance::default()
            },
        )
        .expect("save");
        let path = content_file_path(&layout, &saved.id, "mods", "zoom.hmod").unwrap();
        assert!(path.ends_with("horizon-mods/zoom.hmod"));
        let normal = save(
            &layout,
            Instance {
                name: "Fabric".into(),
                version: "26.4.1".into(),
                loader: Loader::Fabric {
                    version: "0.19.0".into(),
                },
                ..Instance::default()
            },
        )
        .expect("save");
        let path = content_file_path(&layout, &normal.id, "mods", "sodium.jar").unwrap();
        assert!(path.ends_with("mods/sodium.jar"));
    }

    #[test]
    fn horizon_drop_reads_mod_id_and_enables_it() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(tmp.path().to_path_buf());
        let saved = save(
            &layout,
            Instance {
                name: "Horizon".into(),
                version: "26.4.1".into(),
                loader: Loader::Horizon,
                ..Instance::default()
            },
        )
        .expect("save");
        let source = tmp.path().join("Kotost First Person-0.3.0.hmod");
        let file = fs::File::create(&source).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("horizon-mod.toml", zip::write::SimpleFileOptions::default())
            .unwrap();
        use std::io::Write as _;
        zip.write_all(b"id = \"kotost_firstperson\"\nname = \"Kotost\"\nversion = \"0.3.0\"\n")
            .unwrap();
        zip.finish().unwrap();
        let summary =
            import_dropped_files(&layout, &saved.id, "mods", &[source]).expect("import hmod");
        assert_eq!(summary.imported, 1);
        assert!(
            layout
                .instance(&saved.id)
                .join("horizon-mods/Kotost First Person-0.3.0.hmod")
                .is_file()
        );
        let list = fs::read_to_string(layout.instance(&saved.id).join("horizon-mods.txt")).unwrap();
        assert!(
            list.lines()
                .any(|line| line == "mod.kotost_firstperson:true")
        );
        let listed = files(&layout, &saved.id).expect("files");
        assert!(listed.iter().any(|file| {
            file.category == "mods"
                && file.name == "Kotost"
                && file.enabled
                && file.provider.as_deref() == Some("Horizon")
                && file.project_id.as_deref() == Some("kotost_firstperson")
        }));
    }

    #[test]
    fn horizon_manifest_authors_are_surfaced_on_installed_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(tmp.path().to_path_buf());
        let saved = save(
            &layout,
            Instance {
                name: "Horizon".into(),
                version: "26.4.1".into(),
                loader: Loader::Horizon,
                ..Instance::default()
            },
        )
        .expect("save");
        let source = tmp.path().join("zoom.hmod");
        let file = fs::File::create(&source).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("horizon-mod.toml", zip::write::SimpleFileOptions::default())
            .unwrap();
        use std::io::Write as _;
        zip.write_all(
            b"id = \"zoom\"\nname = \"Zoom\"\nversion = \"3.1.0\"\nauthors = [\"Horizon\", \"Alice\"]\n",
        )
        .unwrap();
        zip.finish().unwrap();
        let summary = import_dropped_files(&layout, &saved.id, "mods", &[source]).expect("import");
        assert_eq!(summary.imported, 1);
        let listed = files(&layout, &saved.id).expect("files");
        let zoom = listed
            .iter()
            .find(|file| file.category == "mods" && file.name == "Zoom")
            .expect("zoom listed");
        assert_eq!(zoom.version, "3.1.0");
        assert_eq!(zoom.author.as_deref(), Some("Horizon, Alice"));
        assert_eq!(zoom.provider.as_deref(), Some("Horizon"));
        assert_eq!(zoom.project_id.as_deref(), Some("zoom"));
    }

    #[test]
    fn horizon_content_actions_toggle_and_delete_mods() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(tmp.path().to_path_buf());
        let saved = save(
            &layout,
            Instance {
                name: "Horizon".into(),
                version: "26.4.1".into(),
                loader: Loader::Horizon,
                ..Instance::default()
            },
        )
        .expect("save");
        let root = layout.instance(&saved.id);
        fs::create_dir_all(root.join("horizon-mods")).unwrap();
        let package = root.join("horizon-mods/kotost_firstperson.hmod");
        let file = fs::File::create(&package).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("horizon-mod.toml", zip::write::SimpleFileOptions::default())
            .unwrap();
        use std::io::Write as _;
        zip.write_all(b"id = \"kotost_firstperson\"\nname = \"Kotost\"\nversion = \"0.3.0\"\n")
            .unwrap();
        zip.finish().unwrap();
        fs::write(root.join("horizon-mods.txt"), "kotost_firstperson\n").unwrap();

        let listed = files(&layout, &saved.id).expect("files");
        let list = fs::read_to_string(root.join("horizon-mods.txt")).unwrap();
        assert!(
            list.lines()
                .any(|line| line == "mod.kotost_firstperson:true")
        );
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].category, "mods");
        assert_eq!(listed[0].mod_id.as_deref(), Some("kotost_firstperson"));
        assert!(listed[0].enabled);

        set_files_enabled(&layout, &saved.id, &listed, false).expect("disable");
        assert!(
            root.join("horizon-mods/kotost_firstperson.hmod.disabled")
                .is_file()
        );
        assert!(!package.exists());
        let list = fs::read_to_string(root.join("horizon-mods.txt")).unwrap();
        assert!(
            list.lines()
                .any(|line| line == "mod.kotost_firstperson:false")
        );
        assert!(
            !list
                .lines()
                .any(|line| line == "mod.kotost_firstperson:true")
        );

        let disabled = files(&layout, &saved.id).expect("files after disable");
        assert_eq!(disabled.len(), 1);
        assert!(!disabled[0].enabled);
        set_files_enabled(&layout, &saved.id, &disabled, true).expect("enable");
        assert!(package.is_file());
        let list = fs::read_to_string(root.join("horizon-mods.txt")).unwrap();
        assert!(
            list.lines()
                .any(|line| line == "mod.kotost_firstperson:true")
        );

        let enabled = files(&layout, &saved.id).expect("files after enable");
        assert!(enabled[0].enabled);
        delete_files(&layout, &saved.id, &enabled).expect("delete");
        assert!(!package.exists());
        let list = fs::read_to_string(root.join("horizon-mods.txt")).unwrap();
        assert!(
            !list
                .lines()
                .any(|line| line.starts_with("mod.kotost_firstperson:"))
        );
    }

    #[test]
    fn native_horizon_packages_move_out_of_content_mods() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let layout = Layout::new(tmp.path().to_path_buf());
        let saved = save(
            &layout,
            Instance {
                name: "Horizon".into(),
                version: "26.4.1".into(),
                loader: Loader::Horizon,
                ..Instance::default()
            },
        )
        .expect("save");
        let root = layout.instance(&saved.id);
        fs::create_dir_all(root.join("horizon-mods")).unwrap();
        let package = root.join("horizon-mods/native_demo.hmod");
        let file = fs::File::create(&package).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("horizon-mod.toml", zip::write::SimpleFileOptions::default())
            .unwrap();
        use std::io::Write as _;
        zip.write_all(
            b"id = \"native_demo\"\nname = \"Native\"\nversion = \"0.1.0\"\n\n[native]\ngame = \"26.4.1\"\n",
        )
        .unwrap();
        zip.finish().unwrap();
        fs::write(root.join("horizon-mods.txt"), "native_demo\n").unwrap();

        let listed = files(&layout, &saved.id).expect("files");
        assert!(listed.is_empty());
        assert!(!package.exists());
        assert!(root.join("horizon-native-mods/native_demo.hmod").is_file());
    }
}
