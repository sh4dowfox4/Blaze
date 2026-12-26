//! The stlauncher window. All work happens in `stl-core`; this crate only draws
//! state and sends commands.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod screens;
mod state;
mod season_config;
mod theme;

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow};
use eframe::egui;

fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("STLAUNCHER_DATA") {
        return Ok(std::path::absolute(dir)?);
    }
    let dirs = directories::ProjectDirs::from("", "", "stlauncher")
        .context("cannot find the user data directory")?;
    Ok(dirs.data_dir().to_path_buf())
}

fn main() -> Result<()> {
    let data = data_dir()?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("stlauncher")
            .with_inner_size([1220.0, 780.0])
            .with_min_inner_size([900.0, 620.0])
            .with_decorations(false)
            .with_resizable(true),
        ..Default::default()
    };
    eframe::run_native(
        "STLauncher",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::App::new(cc.egui_ctx.clone(), data)?))
        }),
    )
    .map_err(|e| anyhow!("{e}"))
}
