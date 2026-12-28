use std::collections::HashMap;

use serde::Deserialize;

#[derive(Deserialize)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

#[derive(Deserialize)]
pub struct AssetIndex {
    pub objects: HashMap<String, AssetObject>,
    /// Legacy pre-1.7 asset index: named copies live under `assets/virtual/<id>`.
    #[serde(default, rename = "virtual")]
    pub is_virtual: bool,
    /// Pre-1.6 asset index: named copies live under `<game_dir>/resources`.
    #[serde(default)]
    pub map_to_resources: bool,
}
