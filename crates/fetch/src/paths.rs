use std::path::{Component, Path, PathBuf};

use anyhow::{Result, bail};

/// Joins an untrusted relative path (from metadata or an archive) onto `base`,
/// rejecting anything that could leave it. Backslashes and colons are refused on
/// every platform so that a path means the same thing on Windows and Linux.
pub fn safe_join(base: &Path, rel: &str) -> Result<PathBuf> {
    if rel.is_empty() || rel.contains(['\\', ':', '\0']) {
        bail!("unsafe path: {rel:?}");
    }
    let mut out = base.to_path_buf();
    for part in Path::new(rel).components() {
        match part {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => bail!("unsafe path: {rel:?}"),
        }
    }
    Ok(out)
}

/// True if `name` can be used as a single file or directory name.
pub fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', ':', '\0'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escapes() {
        let base = Path::new("/data");
        for bad in ["../x", "a/../../x", "/etc/passwd", "a\\..\\x", "C:/x", ""] {
            assert!(safe_join(base, bad).is_err(), "{bad}");
        }
        assert_eq!(safe_join(base, "a/./b").unwrap(), Path::new("/data/a/b"));
        assert!(!is_plain_name(".."));
        assert!(!is_plain_name("a/b"));
        assert!(is_plain_name("1.20.4"));
    }
}
