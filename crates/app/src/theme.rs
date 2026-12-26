use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use eframe::egui::{self, Color32, CornerRadius, Stroke};

// Blaze signature yellow-orange (#FF9224).
const DEFAULT_ACCENT: u32 = (255 << 16) | (146 << 8) | 36;
static ACCENT_RGB: AtomicU32 = AtomicU32::new(DEFAULT_ACCENT);
static ANIMATIONS_ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_accent_rgb(rgb: [u8; 3]) {
    let packed = ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | rgb[2] as u32;
    ACCENT_RGB.store(packed, Ordering::Relaxed);
}

pub fn set_animations_enabled(enabled: bool) {
    ANIMATIONS_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn animations_enabled() -> bool {
    ANIMATIONS_ENABLED.load(Ordering::Relaxed)
}

pub fn anim_bool(ctx: &egui::Context, id: egui::Id, value: bool, duration_secs: f32) -> f32 {
    if animations_enabled() {
        ctx.animate_bool_with_time(id, value, duration_secs)
    } else if value {
        1.0
    } else {
        0.0
    }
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
    primary_sized_with_opacity(text, 14.0, opacity)
}

pub fn primary_sized(text: &str, font_size: f32) -> egui::Button<'_> {
    primary_sized_with_opacity(text, font_size, 1.0)
}

pub fn primary_sized_with_opacity(text: &str, font_size: f32, opacity: f32) -> egui::Button<'_> {
    let color = accent();
    let [r, g, b, _] = color.to_array();
    let luminance = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
    let text_color = if luminance > 145.0 {
        Color32::from_rgb(10, 16, 13)
    } else {
        Color32::WHITE
    };
    egui::Button::new(
        egui::RichText::new(text)
            .color(text_color)
            .strong()
            .size(font_size),
    )
    .fill(color.gamma_multiply(opacity.clamp(0.15, 1.0)))
    .corner_radius(CornerRadius::same(9))
}

/// A compact circular close control shared by modal windows.
pub fn modal_close_button(ui: &mut egui::Ui, tooltip: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        SURFACE_HI.gamma_multiply(1.35)
    } else if response.hovered() {
        SURFACE_HI
    } else {
        SURFACE_HI.gamma_multiply(0.72)
    };
    ui.painter().circle_filled(rect.center(), rect.width() * 0.5, fill);
    ui.painter().circle_stroke(
        rect.center(),
        rect.width() * 0.5,
        Stroke::new(1.0, TEXT_MUTED.gamma_multiply(0.65)),
    );
    let half = 5.0;
    let center = rect.center();
    let color = if response.hovered() { Color32::WHITE } else { TEXT_MUTED };
    ui.painter().line_segment(
        [center + egui::vec2(-half, -half), center + egui::vec2(half, half)],
        Stroke::new(1.8, color),
    );
    ui.painter().line_segment(
        [center + egui::vec2(-half, half), center + egui::vec2(half, -half)],
        Stroke::new(1.8, color),
    );
    let clicked = response.clicked();
    response.on_hover_text(tooltip);
    clicked
}
