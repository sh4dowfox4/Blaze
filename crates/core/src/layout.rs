//! Paths inside the per-user data directory.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub struct Layout {
    pub root: PathBuf,
    instances_dir: Arc<RwLock<PathBuf>>,
}

impl Layout {
    pub fn new(root: PathBuf) -> Self {
        let instances_dir = Arc::new(RwLock::new(root.join("instances")));
        Self { root, instances_dir }
    }

    pub fn meta(&self) -> PathBuf {
        self.root.join("meta")
    }
    pub fn instances(&self) -> PathBuf {
        self.instances_dir.read().map(|p| p.clone()).unwrap_or_else(|_| self.root.join("instances"))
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

    /// Immutable file addressed by its hash.
    pub fn object(&self, sha1: &str, ext: &str) -> PathBuf {
        self.store().join(&sha1[..2]).join(format!("{sha1}.{ext}"))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}
