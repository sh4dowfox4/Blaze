use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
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
    dirty: AtomicBool,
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
            dirty: AtomicBool::new(false),
        }
    }

    /// Reads `index.json`. A missing or unreadable index is not an error: files
    /// are simply rehashed.
    pub fn load(&self) {
        if let Ok(data) = read_json::<Data>(&self.path)
            && data.schema == SCHEMA
        {
            *self.data.write().unwrap() = data;
            self.dirty.store(false, Ordering::Release);
        }
    }

    pub fn save(&self) -> Result<()> {
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        let mut snapshot = self.data.read().unwrap().clone();
        snapshot.schema = SCHEMA;
        if let Err(err) = write_json(&self.path, &snapshot) {
            self.dirty.store(true, Ordering::Release);
            return Err(err);
        }
        Ok(())
    }

    fn key(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    }

    /// Checks a file against the expected hash and size without acquiring a
    /// write lock. Returns `(ok, newly_verified_sha1)` where the second element
    /// is `Some(sha1)` only when the file passed a fresh hash check and should
    /// be recorded via [`Self::record_batch`].
    pub fn verify_without_recording(
        &self,
        path: &Path,
        sha1: Option<&str>,
        size: Option<u64>,
        rehash: bool,
    ) -> (bool, Option<String>) {
        let Some((len, mtime)) = stamp(path) else {
            return (false, None);
        };
        if size.is_some_and(|s| s != len) {
            return (false, None);
        }
        let key = self.key(path);
        let cached = self.data.read().unwrap().files.get(&key).cloned();
        let expected = sha1
            .map(str::to_ascii_lowercase)
            .or_else(|| cached.as_ref().map(|e| e.sha1.to_ascii_lowercase()));
        let Some(expected) = expected else {
            return (false, None);
        };
        if !rehash
            && cached.is_some_and(|e| {
                e.size == len && e.mtime == mtime && e.sha1.eq_ignore_ascii_case(&expected)
            })
        {
            return (true, None);
        }

        let ok = crate::sha1_file(path).is_ok_and(|actual| actual.eq_ignore_ascii_case(&expected));
        if ok {
            (true, Some(expected))
        } else {
            (false, None)
        }
    }

    /// Checks a file against the expected hash and size. With `rehash` the
    /// cached entry is not trusted and the content is always read. Without any
    /// expected hash, the hash recorded at download time is used.
    pub fn verify(&self, path: &Path, sha1: Option<&str>, size: Option<u64>, rehash: bool) -> bool {
        let (ok, newly_verified) = self.verify_without_recording(path, sha1, size, rehash);
        if let Some(hash) = newly_verified {
            self.record(path, hash);
        }
        ok
    }

    pub fn record(&self, path: &Path, sha1: String) {
        if let Some((size, mtime)) = stamp(path) {
            let key = self.key(path);
            let entry = Entry {
                size,
                mtime,
                sha1: sha1.to_ascii_lowercase(),
            };
            self.data.write().unwrap().files.insert(key, entry);
            self.dirty.store(true, Ordering::Release);
        }
    }

    /// Inserts multiple verified entries under a single write lock.
    pub fn record_batch(&self, entries: Vec<(PathBuf, String)>) {
        if entries.is_empty() {
            return;
        }
        let stamped: Vec<(String, Entry)> = entries
            .into_iter()
            .filter_map(|(path, sha1)| {
                let (size, mtime) = stamp(&path)?;
                Some((
                    self.key(&path),
                    Entry {
                        size,
                        mtime,
                        sha1: sha1.to_ascii_lowercase(),
                    },
                ))
            })
            .collect();
        if stamped.is_empty() {
            return;
        }
        let mut data = self.data.write().unwrap();
        for (key, entry) in stamped {
            data.files.insert(key, entry);
        }
        drop(data);
        self.dirty.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_skips_disk_write_when_clean() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let index = FileIndex::new(tmp.path());
        index.save().expect("clean save succeeds");
        assert!(!tmp.path().join("index.json").exists());
    }

    #[test]
    fn verify_without_recording_and_record_batch_persist() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let file = tmp.path().join("a.jar");
        fs::write(&file, b"hello world").expect("write");
        let hash = crate::sha1_bytes(b"hello world");

        let index = FileIndex::new(tmp.path());
        let (ok, new_hash) = index.verify_without_recording(&file, Some(&hash), Some(11), false);
        assert!(ok);
        assert_eq!(new_hash.as_deref(), Some(hash.as_str()));
        assert!(!index.dirty.load(Ordering::Acquire));

        index.record_batch(vec![(file.clone(), hash.clone())]);
        assert!(index.dirty.load(Ordering::Acquire));

        // Second check hits cache without needing to re-record, including uppercase SHA-1.
        let (ok2, new_hash2) = index.verify_without_recording(
            &file,
            Some(&hash.to_ascii_uppercase()),
            Some(11),
            false,
        );
        assert!(ok2);
        assert!(new_hash2.is_none());

        // Forced rehash with uppercase SHA-1 still verifies and returns lowercase.
        let (ok3, new_hash3) =
            index.verify_without_recording(&file, Some(&hash.to_ascii_uppercase()), Some(11), true);
        assert!(ok3);
        assert_eq!(new_hash3.as_deref(), Some(hash.as_str()));

        index.save().expect("dirty save writes index.json");
        assert!(tmp.path().join("index.json").exists());
        assert!(!index.dirty.load(Ordering::Acquire));
    }
}
