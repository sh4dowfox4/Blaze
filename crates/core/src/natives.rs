//! Extraction of native libraries (used by versions before 1.19).

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use stl_fetch::{safe_join, write_atomic};

use crate::plan::Native;

const MARKER: &str = ".complete";
const MAX_NATIVES_BYTES: u64 = 512 * 1024 * 1024;

/// Unpacks natives into `dir` unless that already happened.
pub(crate) fn extract(natives: &[Native], dir: &Path, force: bool) -> Result<()> {
    if !force && dir.join(MARKER).exists() {
        return Ok(());
    }
    if dir.exists() {
        fs::remove_dir_all(dir)?;
    }
    fs::create_dir_all(dir)?;
    let mut total_bytes = 0u64;
    let mut buffer = [0_u8; 64 * 1024];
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
            if entry
                .unix_mode()
                .is_some_and(|mode| mode & 0o170000 == 0o120000)
            {
                bail!("symbolic links are not allowed in native archives: {name}");
            }
            let path = safe_join(dir, &name)?;
            fs::create_dir_all(path.parent().context("no parent")?)?;
            let mut out = fs::File::create(&path)?;
            loop {
                let n = entry.read(&mut buffer)?;
                if n == 0 {
                    break;
                }
                total_bytes = total_bytes.saturating_add(n as u64);
                if total_bytes > MAX_NATIVES_BYTES {
                    drop(out);
                    let _ = fs::remove_file(&path);
                    bail!("native libraries exceed the 512 MiB safety limit");
                }
                out.write_all(&buffer[..n])?;
            }
            out.flush()?;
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
