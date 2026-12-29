use std::collections::HashSet;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::version::Arguments;
use crate::{Coordinate, Library, VersionInfo};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FabricLoader {
    pub loader: LoaderVersion,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LoaderVersion {
    pub version: String,
    #[serde(default)]
    pub stable: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FabricProfile {
    pub inherits_from: String,
    pub main_class: String,
    #[serde(default)]
    pub arguments: Arguments,
    pub libraries: Vec<Library>,
}

/// Applies an `inheritsFrom` profile on top of its base version. Child
/// libraries come first and replace base libraries of the same identity.
pub fn merge(mut base: VersionInfo, child: FabricProfile) -> Result<VersionInfo> {
    if child.inherits_from != base.id {
        bail!(
            "loader profile is for {}, not {}",
            child.inherits_from,
            base.id
        );
    }
    let mut taken = HashSet::with_capacity(child.libraries.len());
    for library in &child.libraries {
        taken.insert(Coordinate::parse(&library.name)?.key());
    }
    let mut libraries = child.libraries;
    libraries.reserve(base.libraries.len());
    for library in base.libraries {
        if !taken.contains(&Coordinate::parse(&library.name)?.key()) {
            libraries.push(library);
        }
    }
    base.libraries = libraries;
    base.main_class = child.main_class;
    base.arguments.game.reserve(child.arguments.game.len());
    base.arguments.game.extend(child.arguments.game);
    base.arguments.jvm.reserve(child.arguments.jvm.len());
    base.arguments.jvm.extend(child.arguments.jvm);
    Ok(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherits_from() {
        let base: VersionInfo = serde_json::from_str(
            r#"{"id":"1.20.4","type":"release","mainClass":"Main",
            "assetIndex":{"id":"12","url":"u","sha1":"s","size":1},
            "downloads":{"client":{"url":"u"}},
            "libraries":[{"name":"a:shared:1"},{"name":"a:base:1"}],
            "arguments":{"game":["--base"],"jvm":[]},
            "javaVersion":{"component":"c","majorVersion":17}}"#,
        )
        .unwrap();
        let child: FabricProfile = serde_json::from_str(
            r#"{"inheritsFrom":"1.20.4","mainClass":"Knot","arguments":{"jvm":["-Dx"]},
            "libraries":[{"name":"a:shared:2","url":"https://m/"}]}"#,
        )
        .unwrap();
        let merged = merge(base.clone(), child.clone()).unwrap();
        let names: Vec<_> = merged.libraries.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["a:shared:2", "a:base:1"]);
        assert_eq!(merged.main_class, "Knot");
        assert_eq!(
            (merged.arguments.game.len(), merged.arguments.jvm.len()),
            (1, 1)
        );

        let mut other = base;
        other.id = "1.16.5".into();
        assert!(merge(other, child).is_err());
    }
}
