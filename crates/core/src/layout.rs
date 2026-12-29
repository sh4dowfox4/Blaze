//! Paths inside the per-user data directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result, bail};

#[derive(Clone)]
pub struct Layout {
    pub root: PathBuf,
    instances_dir: Arc<RwLock<PathBuf>>,
}

impl Layout {
    pub fn new(root: PathBuf) -> Self {
        let instances_dir = Arc::new(RwLock::new(root.join("instances")));
        Self {
            root,
            instances_dir,
        }
    }

    pub fn meta(&self) -> PathBuf {
        self.root.join("meta")
    }
    pub fn instances(&self) -> PathBuf {
        self.instances_dir
            .read()
            .map(|p| p.clone())
            .unwrap_or_else(|_| self.root.join("instances"))
    }
    pub fn instance(&self, id: &str) -> PathBuf {
        self.instances().join(id)
    }
    pub fn java(&self) -> PathBuf {
        self.root.join("java")
    }
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }
    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }
    pub fn season_manifest(&self) -> PathBuf {
        self.meta().join("season-manifest.json")
    }
    pub fn plan(&self, id: &str) -> PathBuf {
        self.meta().join("plans").join(format!("{id}.json"))
    }
    pub fn store(&self) -> PathBuf {
        self.root.join("store")
    }
    pub fn assets(&self) -> PathBuf {
        self.store().join("assets")
    }

    /// Use an already configured instances directory without copying data.
    /// This is used during startup because the selected directory already
    /// contains the instances from the previous session.
    pub fn use_instances_directory(&self, requested: &Path) -> Result<PathBuf> {
        if !requested.is_absolute() {
            bail!("The configured instances directory must be an absolute path.");
        }
        fs::create_dir_all(requested)?;
        let path = requested.canonicalize()?;
        *self
            .instances_dir
            .write()
            .map_err(|_| anyhow::anyhow!("instance directory lock is unavailable"))? = path.clone();
        Ok(path)
    }

    /// Change the directory that contains launcher instances. Existing
    /// instance folders are copied first and the old directory is retained as
    /// a backup, so a failed copy never destroys the user's current instances.
    pub fn change_instances_directory(&self, requested: &Path) -> Result<PathBuf> {
        if !requested.is_absolute() {
            bail!("Choose an absolute directory for launcher instances.");
        }
        fs::create_dir_all(requested)
            .with_context(|| format!("cannot create instance directory {}", requested.display()))?;
        let target = requested.canonicalize()?;
        let current = self.instances();
        fs::create_dir_all(&current)?;
        let current = current.canonicalize()?;

        if current == target {
            *self
                .instances_dir
                .write()
                .map_err(|_| anyhow::anyhow!("instance directory lock is unavailable"))? =
                target.clone();
            return Ok(target);
        }
        if target.starts_with(&current) || current.starts_with(&target) {
            bail!(
                "Choose a separate folder for instances, not a parent or child of the current instances folder."
            );
        }

        let entries = fs::read_dir(&current)?.collect::<std::io::Result<Vec<_>>>()?;
        let mut entries_to_copy = Vec::new();
        for entry in &entries {
            let destination = target.join(entry.file_name());
            if destination.exists() {
                // When selecting a directory that already contains Blaze
                // instances, keep the destination copy rather than overwrite it.
                if destination.is_dir() && destination.join("instance.json").is_file() {
                    continue;
                }
                bail!(
                    "Cannot move instances: {} already exists in the selected folder.",
                    destination.display()
                );
            }
            entries_to_copy.push(entry);
        }

        let mut created = Vec::new();
        for entry in entries_to_copy {
            let source = entry.path();
            let destination = target.join(entry.file_name());
            match copy_path_without_symlinks(&source, &destination) {
                Ok(()) => created.push(destination),
                Err(error) => {
                    let _ = fs::remove_dir_all(&destination);
                    let _ = fs::remove_file(&destination);
                    for path in created.iter().rev() {
                        let _ = fs::remove_dir_all(path);
                        let _ = fs::remove_file(path);
                    }
                    bail!("Failed to copy existing instances to the selected folder: {error:#}");
                }
            }
        }

        *self
            .instances_dir
            .write()
            .map_err(|_| anyhow::anyhow!("instance directory lock is unavailable"))? =
            target.clone();
        Ok(target)
    }

    /// Immutable file addressed by its hash.
    pub fn object(&self, sha1: &str, ext: &str) -> PathBuf {
        self.store().join(&sha1[..2]).join(format!("{sha1}.{ext}"))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

fn copy_path_without_symlinks(source: &Path, destination: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if metadata.file_type().is_symlink() {
        bail!(
            "symbolic links cannot be migrated safely: {}",
            source.display()
        );
    }
    if metadata.is_dir() {
        fs::create_dir(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_path_without_symlinks(&entry.path(), &destination.join(entry.file_name()))?;
        }
    } else if metadata.is_file() {
        fs::copy(source, destination)?;
    } else {
        bail!("unsupported filesystem entry: {}", source.display());
    }
    Ok(())
}
