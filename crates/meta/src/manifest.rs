use serde::{Deserialize, Serialize};

/// Release date of 1.13; older versions use a different argument format.
const OLDEST_SUPPORTED: &str = "2018-07-18";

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
    pub fn supported(&self) -> bool {
        // ISO 8601 timestamps compare correctly as text.
        matches!(self.kind, VersionKind::Release | VersionKind::Snapshot)
            && self.release_time.as_str() >= OLDEST_SUPPORTED
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VersionManifest {
    pub versions: Vec<VersionEntry>,
}
