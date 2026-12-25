//! Mojang, Fabric, Forge and NeoForge metadata formats and platform rules.
//! All parsing of upstream formats lives here.

mod assets;
mod cache;
mod component;
mod endpoints;
mod fabric;
mod manifest;
mod maven;
mod rules;
pub mod version;

pub use assets::AssetIndex;
pub use cache::MetaCache;
pub use component::{ComponentIndex, ComponentProfile, ComponentVersion, Requirement};
pub use endpoints::Endpoints;
pub use fabric::{FabricLoader, FabricProfile, merge};
pub use manifest::{VersionEntry, VersionKind, VersionManifest};
pub use maven::Coordinate;
pub use rules::{Platform, Rule, allowed};
pub use version::{Argument, Artifact, Library, VersionInfo};
