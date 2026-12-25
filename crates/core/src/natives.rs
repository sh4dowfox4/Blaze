//! Extraction of native libraries (used by versions before 1.19).

use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, Result};
use stl_fetch::{safe_join, write_atomic};

use crate::plan::Native;

const MARKER: &str = ".complete";

/// Unpacks natives into `dir` unless that already happened.
pub(crate) fn extract(natives: &[Native], dir: &Path, force: bool) -> Result<()> {
    if !force && dir.join(MARKER).exists() {
        return Ok(());
    }
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    fs::create_dir_all(dir)?;
    for native in natives {
        let file = fs::File::open(&native.jar)
            .with_context(|| format!("cannot open {}", native.jar.display()))?;
        let mut zip = zip::ZipArchive::new(file)?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index)?;
            let name = entry.name().to_owned();
            if entry.is_dir() || native.exclude.iter().any(|p| name.starts_with(p.as_str())) {
                continue;
            }
            let path = safe_join(dir, &name)?;
            fs::create_dir_all(path.parent().context("no parent")?)?;
            io::copy(&mut entry, &mut fs::File::create(&path)?)?;
        }
    }
    write_atomic(&dir.join(MARKER), b"")
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn jar(path: &Path, entries: &[&str]) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        for name in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"data").unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn rejects_entries_that_escape() {
        let tmp = tempfile::tempdir().unwrap();
        let good = tmp.path().join("good.jar");
        jar(&good, &["lib.so", "META-INF/MANIFEST.MF"]);
        let native = |jar| Native {
            jar,
            exclude: vec!["META-INF/".into()],
        };
        let dir = tmp.path().join("out");
        extract(&[native(good)], &dir, false).unwrap();
        assert!(dir.join("lib.so").exists() && !dir.join("META-INF").exists());

        let bad = tmp.path().join("bad.jar");
        jar(&bad, &["../escaped"]);
        assert!(extract(&[native(bad)], &dir, true).is_err());
        assert!(!tmp.path().join("escaped").exists());
    }
}
