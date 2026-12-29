//! Instances, launch planning and orchestration. The interface talks to this
//! crate only through [`Core`]: commands in, events out.

mod args;
mod catalog;
mod config;
mod custom_modpacks;
mod engine;
mod gc;
mod horizon;
mod image;
mod instance;
mod layout;
mod logger;
mod mod_lookup;
mod natives;
mod plan;
mod planner;
mod player;
mod season;
mod service;
mod updater;

pub use catalog::{
    CatalogAutoInstallRequest, CatalogDetailsRequest, CatalogGalleryImage, CatalogInstallRequest,
    CatalogProject, CatalogProjectDetails, CatalogProvider, CatalogSearchRequest,
    CatalogSearchResult, CatalogVersion, CatalogVersionsRequest,
};
pub use config::{Config, Settings};
pub use gc::{
    GC_OPTIONS, JavaProbe, check_gc_compatibility, format_java_runtime_name, gc_jvm_args,
    infer_java_major_from_path, parse_java_version_output,
};
pub use image::detect_image_extension;
pub use instance::{
    ExternalInstanceImport, Instance, InstanceFile, InstanceTreeEntry, Loader, LoaderKind,
    LoaderVersion, ModpackOrigin,
};
pub use season::{
    SeasonContent, SeasonContentFormat, SeasonDefinition, SeasonInstance, SeasonJava, SeasonLoader,
    SeasonLoaderKind, SeasonManifest, SeasonMemory, SeasonMinecraft,
};
pub use service::{Command, Core, DownloadTaskInfo, Event, JobKind, LogBuffer};
pub use stl_auth::{AuthEndpoints, TokenStore};
pub use stl_fetch::Progress;
pub use stl_meta::{Endpoints, VersionEntry, VersionKind};
pub use updater::UpdateInfo;
