//! The Blaze window. All work happens in `stl-core`; this crate only draws
//! state and sends commands.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod allocator;
mod app;
mod catalog_images;
mod i18n;
mod loader_icons;
mod screens;
mod season_config;
mod state;
mod theme;
mod ui;

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow};
use eframe::egui;

#[global_allocator]
static GLOBAL_ALLOCATOR: allocator::TrackingAllocator = allocator::TrackingAllocator;

fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("BLAZE_DATA") {
        return Ok(std::path::absolute(dir)?);
    }
    let dirs = directories::ProjectDirs::from("", "", "blaze")
        .context("cannot find the user data directory")?;
    Ok(dirs.data_dir().to_path_buf())
}

fn blaze_window_icon() -> egui::IconData {
    const SIZE: usize = 64;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    let fill_rect = |buf: &mut [u8], x0: f32, y0: f32, x1: f32, y1: f32, color: [u8; 4]| {
        let sx = x0.max(0.0).floor() as usize;
        let sy = y0.max(0.0).floor() as usize;
        let ex = x1.min(SIZE as f32).ceil() as usize;
        let ey = y1.min(SIZE as f32).ceil() as usize;
        for y in sy..ey {
            for x in sx..ex {
                let idx = (y * SIZE + x) * 4;
                buf[idx..idx + 4].copy_from_slice(&color);
            }
        }
    };

    let bg = [36, 22, 12, 255];
    let border = [255, 146, 36, 220];
    let accent = [255, 146, 36, 255];
    let gold = [255, 204, 64, 255];
    let deep_orange = [214, 88, 18, 255];
    let brow = [48, 22, 8, 255];
    let eye = [255, 246, 173, 255];

    // Rounded dark-amber emblem background + glowing border.
    let radius = 14.0_f32;
    let border_w = 2.5_f32;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let cx = px.clamp(radius, SIZE as f32 - radius);
            let cy = py.clamp(radius, SIZE as f32 - radius);
            let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            if dist <= radius {
                let idx = (y * SIZE + x) * 4;
                let on_edge = px < border_w
                    || px > SIZE as f32 - border_w
                    || py < border_w
                    || py > SIZE as f32 - border_w
                    || dist > radius - border_w;
                rgba[idx..idx + 4].copy_from_slice(if on_edge { &border } else { &bg });
            }
        }
    }

    let s = SIZE as f32 / 32.0;
    let cx = SIZE as f32 * 0.5;
    let cy = SIZE as f32 * 0.5;

    // Outer floating Blaze rods
    for dir in [-1.0_f32, 1.0_f32] {
        let rx = cx + dir * 10.6 * s;
        let ry = cy + 2.2 * s;
        fill_rect(
            &mut rgba,
            rx - 1.3 * s,
            ry - 4.8 * s,
            rx + 1.3 * s,
            ry + 4.8 * s,
            deep_orange,
        );
    }
    // Inner floating Blaze rods
    for dir in [-1.0_f32, 1.0_f32] {
        let rx = cx + dir * 7.2 * s;
        let ry = cy - 0.8 * s;
        fill_rect(
            &mut rgba,
            rx - 1.3 * s,
            ry - 6.5 * s,
            rx + 1.3 * s,
            ry + 6.5 * s,
            gold,
        );
    }
    // Blaze head + golden crown
    fill_rect(
        &mut rgba,
        cx - 5.3 * s,
        cy - 5.5 * s,
        cx + 5.3 * s,
        cy + 5.1 * s,
        accent,
    );
    fill_rect(
        &mut rgba,
        cx - 5.3 * s,
        cy - 5.5 * s,
        cx + 5.3 * s,
        cy - 2.3 * s,
        gold,
    );
    // Dark brow + bright yellow glowing eyes
    fill_rect(
        &mut rgba,
        cx - 4.6 * s,
        cy - 0.8 * s,
        cx + 4.6 * s,
        cy + 2.0 * s,
        brow,
    );
    for dir in [-1.0_f32, 1.0_f32] {
        let ex = cx + dir * 2.5 * s;
        fill_rect(
            &mut rgba,
            ex - 1.35 * s,
            cy - 0.4 * s,
            ex + 1.35 * s,
            cy + 1.6 * s,
            eye,
        );
    }
    // Bottom ember diamond
    for dy in 0..7 {
        let half = (6 - dy) as f32 * 0.7;
        let y = cy + 7.2 * s + dy as f32;
        fill_rect(&mut rgba, cx - half, y, cx + half, y + 1.0, gold);
    }

    egui::IconData {
        rgba,
        width: SIZE as u32,
        height: SIZE as u32,
    }
}

fn main() -> Result<()> {
    let data = data_dir()?;
    i18n::init(&data);
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("blaze")
            .with_icon(std::sync::Arc::new(blaze_window_icon()))
            .with_inner_size([1220.0, 780.0])
            .with_min_inner_size([900.0, 620.0])
            .with_decorations(false)
            .with_resizable(true)
            .with_drag_and_drop(true),
        ..Default::default()
    };
    #[cfg(target_os = "linux")]
    {
        // winit's Wayland backend does not implement file drag-and-drop; use X11
        // (XWayland on Wayland desktops) whenever an X display is available.
        let has_x11 = std::env::var("DISPLAY")
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false);
        if has_x11 {
            options.event_loop_builder = Some(Box::new(|builder| {
                use winit::platform::x11::EventLoopBuilderExtX11 as _;
                builder.with_x11();
            }));
        }
    }
    let print_alloc_stats = std::env::var_os("BLAZE_ALLOC_STATS").is_some();
    let result = eframe::run_native(
        "Blaze",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(app::App::new(cc.egui_ctx.clone(), data)?))
        }),
    );
    if print_alloc_stats {
        eprintln!("allocator: {}", allocator::report());
    }
    result.map_err(|e| anyhow!("{e}"))
}
