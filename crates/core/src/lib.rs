//! Instances, launch planning and orchestration. The interface talks to this
//! crate only through [`Core`]: commands in, events out.

mod args;
mod catalog;
mod config;
mod engine;
mod gc;
mod instance;
mod layout;
mod logger;
mod natives;
mod mod_lookup;
mod plan;
mod planner;
mod player;
mod service;
mod season;
mod updater;

pub use config::{Config, Settings};
pub use gc::{
    GC_OPTIONS, JavaProbe, check_gc_compatibility, format_java_runtime_name, gc_jvm_args,
    infer_java_major_from_path, parse_java_version_output,
};
pub use catalog::{
    CatalogAutoInstallRequest, CatalogDetailsRequest, CatalogGalleryImage, CatalogInstallRequest,
    CatalogProject, CatalogProjectDetails, CatalogProvider, CatalogSearchRequest, CatalogSearchResult,
    CatalogVersion, CatalogVersionsRequest,
};
pub use instance::{ExternalInstanceImport, Instance, InstanceFile, Loader, LoaderKind, LoaderVersion};
pub use season::{
    SeasonContent, SeasonContentFormat, SeasonDefinition, SeasonInstance, SeasonJava,
    SeasonLoader, SeasonLoaderKind, SeasonManifest, SeasonMemory, SeasonMinecraft,
};
pub use service::{Command, Core, DownloadTaskInfo, Event, JobKind, LogBuffer};
pub use updater::UpdateInfo;
pub use stl_auth::{AuthEndpoints, TokenStore};
pub use stl_fetch::Progress;
pub use stl_meta::{Endpoints, VersionEntry, VersionKind};
