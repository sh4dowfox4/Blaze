use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionKind {
    Release,
    Snapshot,
    OldBeta,
    OldAlpha,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: VersionKind,
    pub url: String,
    pub sha1: String,
    pub release_time: String,
}

impl VersionEntry {
    /// Every Mojang-published version is supported. Legacy releases before
    /// 1.13 use the older `minecraftArguments` JSON shape, which the planner
    /// translates into the same launch argument list as modern versions.
    pub fn supported(&self) -> bool {
        true
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VersionManifest {
    pub versions: Vec<VersionEntry>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mojang_version_kind_is_supported() {
        for (kind, id, release_time) in [
            ("release", "1.12.2", "2017-09-18T08:00:00+00:00"),
            ("release", "1.5.2", "2013-04-25T15:45:00+00:00"),
            ("snapshot", "17w47a", "2017-11-21T15:30:00+00:00"),
            ("old_beta", "b1.7.3", "2011-07-08T12:00:00+00:00"),
            ("old_alpha", "a1.0.4", "2010-07-09T14:30:00+00:00"),
        ] {
            let entry: VersionEntry = serde_json::from_value(serde_json::json!({
                "id": id,
                "type": kind,
                "url": "https://example.invalid/v.json",
                "sha1": "0".repeat(40),
                "releaseTime": release_time
            }))
            .unwrap();
            assert!(entry.supported(), "{kind} {id} should be supported");
        }
    }
}
