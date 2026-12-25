use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::UNIX_EPOCH;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::{read_json, write_json};

const SCHEMA: u32 = 1;

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    size: u64,
    mtime: u64,
    sha1: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Data {
    schema: u32,
    files: HashMap<String, Entry>,
}

/// Remembers size, mtime and hash of verified files so they are not rehashed.
pub struct FileIndex {
    root: PathBuf,
    path: PathBuf,
    data: RwLock<Data>,
}

fn stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((meta.len(), mtime.as_nanos() as u64))
}

impl FileIndex {
    /// An empty index for the data directory `root`.
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            path: root.join("index.json"),
            data: RwLock::default(),
        }
    }

    /// Reads `index.json`. A missing or unreadable index is not an error: files
    /// are simply rehashed.
    pub fn load(&self) {
        if let Ok(data) = read_json::<Data>(&self.path)
            && data.schema == SCHEMA
        {
            *self.data.write().unwrap() = data;
        }
    }

    pub fn save(&self) -> Result<()> {
        let mut snapshot = self.data.read().unwrap().clone();
    
        snapshot.schema = SCHEMA;
    
        write_json(&self.path, &snapshot)
    }

    fn key(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    }

    /// Checks a file against the expected hash and size. With `rehash` the
    /// cached entry is not trusted and the content is always read. Without any
    /// expected hash, the hash recorded at download time is used.
    pub fn verify(&self, path: &Path, sha1: Option<&str>, size: Option<u64>, rehash: bool) -> bool {
        let Some((len, mtime)) = stamp(path) else {
            return false;
        };
        if size.is_some_and(|s| s != len) {
            return false;
        }
        let key = self.key(path);
        let cached = self.data.read().unwrap().files.get(&key).cloned();
        let expected = sha1
            .map(str::to_owned)
            .or_else(|| cached.as_ref().map(|e| e.sha1.clone()));
        let Some(expected) = expected else {
            return false;
        };
        if !rehash
            && cached.is_some_and(|e|
                e.size == len &&
                e.mtime == mtime &&
                e.sha1 == expected
            )
        {
            return true;
        }
        
        let ok = crate::sha1_file(path).is_ok_and(|actual| actual == expected);
        if ok {
            self.record(path, expected);
        }
        
        ok
    }

    pub fn record(&self, path: &Path, sha1: String) {
        if let Some((size, mtime)) = stamp(path) {
            let key = self.key(path);
            let entry = Entry { size, mtime, sha1 };
            self.data.write().unwrap().files.insert(key, entry);
        }
    }
}
