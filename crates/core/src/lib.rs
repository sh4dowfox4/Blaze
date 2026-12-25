//! Instances, launch planning and orchestration. The interface talks to this
//! crate only through [`Core`]: commands in, events out.

mod args;
mod config;
mod engine;
mod instance;
mod layout;
mod logger;
mod natives;
mod plan;
mod planner;
mod player;
mod service;
mod season;

pub use config::{Config, Settings};
pub use instance::{Instance, InstanceFile, Loader, LoaderKind, LoaderVersion};
pub use season::{
    SeasonContent, SeasonContentFormat, SeasonDefinition, SeasonInstance, SeasonJava,
    SeasonLoader, SeasonLoaderKind, SeasonManifest, SeasonMemory, SeasonMinecraft,
};
pub use service::{Command, Core, Event, JobKind, LogBuffer};
pub use stl_auth::{AuthEndpoints, TokenStore};
pub use stl_fetch::Progress;
pub use stl_meta::{Endpoints, VersionEntry, VersionKind};
