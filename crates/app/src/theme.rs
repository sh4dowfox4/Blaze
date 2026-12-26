use std::sync::atomic::{AtomicU32, Ordering};

use eframe::egui::{self, Color32, CornerRadius, Stroke};

const DEFAULT_ACCENT: u32 = (38 << 16) | (211 << 8) | 123;
static ACCENT_RGB: AtomicU32 = AtomicU32::new(DEFAULT_ACCENT);

pub fn set_accent_rgb(rgb: [u8; 3]) {
    let packed = ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | rgb[2] as u32;
    ACCENT_RGB.store(packed, Ordering::Relaxed);
}

pub fn accent_rgb() -> [u8; 3] {
    let packed = ACCENT_RGB.load(Ordering::Relaxed);
    [(packed >> 16) as u8, (packed >> 8) as u8, packed as u8]
}

pub fn accent() -> Color32 {
    let [r, g, b] = accent_rgb();
    Color32::from_rgb(r, g, b)
}
pub const ERROR: Color32 = Color32::from_rgb(238, 103, 103);
pub const WARNING: Color32 = Color32::from_rgb(224, 174, 83);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(145, 145, 145);
pub const BG: Color32 = Color32::from_rgb(14, 15, 18);
pub const SIDEBAR: Color32 = Color32::from_rgb(19, 20, 24);
pub const SURFACE: Color32 = Color32::from_rgb(29, 31, 36);
pub const SURFACE_HI: Color32 = Color32::from_rgb(39, 42, 49);
//pub const SELECTED: Color32 = Color32::from_rgb(33, 63, 51);

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(12.0, 12.0);
        style.spacing.button_padding = egui::vec2(15.0, 9.0);
        style.spacing.window_margin = egui::Margin::same(18);
        style.spacing.interact_size.y = 36.0;
        style.visuals.dark_mode = true;
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = SURFACE;
        style.visuals.extreme_bg_color = BG;
        style.visuals.faint_bg_color = SURFACE;
        style.visuals.selection.bg_fill = accent().gamma_multiply(0.5);
        style.visuals.selection.stroke = Stroke::new(1.0, accent());
        style.visuals.widgets.inactive.bg_fill = SURFACE;
        style.visuals.widgets.hovered.bg_fill = SURFACE_HI;
        style.visuals.widgets.active.bg_fill = accent().gamma_multiply(0.28);
        style.visuals.widgets.noninteractive.bg_fill = BG;
        for w in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
        ] {
            w.corner_radius = CornerRadius::same(8);
        }
    });
}

/// The one highlighted action of a screen.
pub fn primary(text: &str) -> egui::Button<'_> {
    primary_with_opacity(text, 1.0)
}

pub fn primary_with_opacity(text: &str, opacity: f32) -> egui::Button<'_> {
    let color = accent();
    let [r, g, b, _] = color.to_array();
    let luminance = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
    let text_color = if luminance > 145.0 {
        Color32::from_rgb(10, 16, 13)
    } else {
        Color32::WHITE
    };
    egui::Button::new(egui::RichText::new(text).color(text_color).strong())
        .fill(color.gamma_multiply(opacity.clamp(0.15, 1.0)))
        .corner_radius(CornerRadius::same(9))
}
