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

/// Darkens the RGB channels of an sRGB color while preserving its alpha.
///
/// Unlike `Color32::gamma_multiply`, this keeps translucent fills at the same
/// opacity so hovered buttons only get darker instead of also fading out.
pub fn darken(color: Color32, factor: f32) -> Color32 {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let scale = |channel: u8| (channel as f32 * factor).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(scale(r), scale(g), scale(b), a)
}

pub fn mix(from: Color32, to: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let [fr, fg, fb, fa] = from.to_srgba_unmultiplied();
    let [tr, tg, tb, ta] = to.to_srgba_unmultiplied();
    let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(lerp(fr, tr), lerp(fg, tg), lerp(fb, tb), lerp(fa, ta))
}

pub const ERROR: Color32 = Color32::from_rgb(238, 103, 103);
pub const WARNING: Color32 = Color32::from_rgb(224, 174, 83);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(145, 145, 145);
pub const TEXT: Color32 = Color32::from_rgb(232, 235, 242);
pub const BG: Color32 = Color32::from_rgb(14, 15, 18);
pub const SIDEBAR: Color32 = Color32::from_rgb(19, 20, 24);
pub const SURFACE: Color32 = Color32::from_rgb(29, 31, 36);
pub const SURFACE_HI: Color32 = Color32::from_rgb(39, 42, 49);

pub const RADIUS_MODAL: u8 = 12;
pub const RADIUS_PANEL: u8 = 12;
pub const RADIUS_CONTROL: u8 = 8;
pub const RADIUS_BADGE: u8 = 6;

/// Applies the Blaze palette, spacing and widget geometry to an egui style.
///
/// All interactive states share the same 1px border width so hovering never
/// changes a button's measured size or shifts its label.
pub fn configure(style: &mut egui::Style) {
    style.spacing.item_spacing = egui::vec2(12.0, 12.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.window_margin = egui::Margin::same(18);
    style.spacing.interact_size.y = 36.0;
    style.visuals.dark_mode = true;
    style.visuals.panel_fill = BG;
    style.visuals.window_fill = SURFACE;
    style.visuals.window_corner_radius = CornerRadius::same(RADIUS_MODAL);
    style.visuals.menu_corner_radius = CornerRadius::same(RADIUS_CONTROL);
    style.visuals.extreme_bg_color = BG;
    style.visuals.faint_bg_color = SURFACE;
    style.visuals.selection.bg_fill = accent().gamma_multiply(0.50);
    style.visuals.selection.stroke = Stroke::new(1.0, accent());

    let widgets = &mut style.visuals.widgets;
    widgets.noninteractive.bg_fill = BG;
    widgets.noninteractive.weak_bg_fill = SURFACE;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, SURFACE_HI);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);

    widgets.inactive.bg_fill = SURFACE;
    widgets.inactive.weak_bg_fill = SURFACE;
    widgets.inactive.bg_stroke = Stroke::new(1.0, TEXT_MUTED.gamma_multiply(0.45));
    widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);

    widgets.hovered.bg_fill = SURFACE_HI;
    widgets.hovered.weak_bg_fill = SURFACE_HI;
    widgets.hovered.bg_stroke = Stroke::new(1.0, SURFACE_HI);
    widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);

    widgets.active.bg_fill = accent().gamma_multiply(0.22);
    widgets.active.weak_bg_fill = accent().gamma_multiply(0.22);
    widgets.active.bg_stroke = Stroke::new(1.0, accent().gamma_multiply(0.75));
    widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);

    widgets.open.bg_fill = SURFACE_HI;
    widgets.open.weak_bg_fill = SURFACE_HI;
    widgets.open.bg_stroke = Stroke::new(1.0, SURFACE_HI);
    widgets.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);

    for w in [
        &mut widgets.noninteractive,
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(RADIUS_CONTROL);
        w.expansion = 0.0;
    }
}

pub fn apply(ctx: &egui::Context) {
    // Bundle open-source Noto Sans Symbols fonts so UI icons render identically
    // on Linux, Windows and macOS without missing-glyph rectangles.
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "noto_symbols".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
            "../../../assets/fonts/NotoSansSymbols-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        "noto_symbols2".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
            "../../../assets/fonts/NotoSansSymbols2-Regular.ttf"
        ))),
    );
    // CJK coverage (Japanese, Chinese, Korean and kana/kanji) plus monochrome
    // emoji so user-provided language packs and titles never render as boxes.
    fonts.font_data.insert(
        "noto_cjk".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
            "../../../assets/fonts/NotoSansCJK-Regular.ttc"
        ))),
    );
    fonts.font_data.insert(
        "noto_emoji".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(include_bytes!(
            "../../../assets/fonts/NotoEmoji-Regular.ttf"
        ))),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        let entry = fonts.families.entry(family).or_default();
        entry.push("noto_cjk".to_owned());
        entry.push("noto_symbols".to_owned());
        entry.push("noto_symbols2".to_owned());
        entry.push("noto_emoji".to_owned());
    }
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(configure);
}

/// Colors used to render a custom hover-aware button.
#[derive(Clone, Copy, Debug)]
pub struct ButtonPalette {
    pub fill: Color32,
    pub hover_fill: Color32,
    pub active_fill: Color32,
    pub stroke: Stroke,
    pub hover_stroke: Stroke,
    pub active_stroke: Stroke,
}

impl ButtonPalette {
    pub fn neutral() -> Self {
        Self {
            fill: SURFACE,
            hover_fill: SURFACE_HI,
            active_fill: accent().gamma_multiply(0.22),
            stroke: Stroke::new(1.0, TEXT_MUTED.gamma_multiply(0.45)),
            hover_stroke: Stroke::new(1.0, SURFACE_HI),
            active_stroke: Stroke::new(1.0, accent().gamma_multiply(0.75)),
        }
    }

    pub fn outline() -> Self {
        Self {
            fill: BG,
            hover_fill: SURFACE_HI,
            active_fill: accent().gamma_multiply(0.22),
            stroke: Stroke::new(1.0, TEXT_MUTED.gamma_multiply(0.45)),
            hover_stroke: Stroke::new(1.0, SURFACE_HI),
            active_stroke: Stroke::new(1.0, accent().gamma_multiply(0.75)),
        }
    }

    pub fn soft() -> Self {
        Self {
            fill: SURFACE_HI,
            hover_fill: darken(SURFACE_HI, 0.82),
            active_fill: darken(SURFACE_HI, 0.70),
            stroke: Stroke::NONE,
            hover_stroke: Stroke::NONE,
            active_stroke: Stroke::NONE,
        }
    }

    pub fn filled(fill: Color32) -> Self {
        Self {
            fill,
            hover_fill: darken(fill, 0.86),
            active_fill: darken(fill, 0.74),
            stroke: Stroke::NONE,
            hover_stroke: Stroke::NONE,
            active_stroke: Stroke::NONE,
        }
    }

    pub fn danger() -> Self {
        Self::filled(ERROR)
    }

    /// A pill/tab button that keeps its active accent while hovering.
    pub fn tonal(active: bool, inactive_fill: Color32, accent_color: Color32) -> Self {
        if active {
            let fill = accent_color.gamma_multiply(0.18);
            Self {
                fill,
                hover_fill: darken(fill, 0.82),
                active_fill: accent_color.gamma_multiply(0.28),
                stroke: Stroke::new(1.0, accent_color.gamma_multiply(0.65)),
                hover_stroke: Stroke::new(1.0, accent_color.gamma_multiply(0.85)),
                active_stroke: Stroke::new(1.0, accent_color),
            }
        } else {
            Self {
                fill: inactive_fill,
                hover_fill: SURFACE_HI,
                active_fill: accent_color.gamma_multiply(0.18),
                stroke: Stroke::new(1.0, SURFACE_HI),
                hover_stroke: Stroke::new(1.0, SURFACE_HI),
                active_stroke: Stroke::new(1.0, accent_color.gamma_multiply(0.75)),
            }
        }
    }

    /// Destructive secondary action with a tinted background.
    pub fn danger_soft() -> Self {
        let fill = ERROR.gamma_multiply(0.12);
        Self {
            fill,
            hover_fill: darken(fill, 0.70),
            active_fill: darken(fill, 0.58),
            stroke: Stroke::new(1.0, ERROR.gamma_multiply(0.35)),
            hover_stroke: Stroke::new(1.0, ERROR.gamma_multiply(0.70)),
            active_stroke: Stroke::new(1.0, ERROR),
        }
    }
}

/// A button with explicit, geometry-stable hover and pressed colors.
///
/// Using egui's `Button::fill` overrides its state visuals, which is why the
/// launcher previously had some buttons without any hover feedback. Applying
/// the palette through the scoped widget visuals keeps egui's layout logic
/// (and therefore button size and label position) identical in every state.
pub struct HoverButton {
    text: egui::WidgetText,
    palette: ButtonPalette,
    min_size: egui::Vec2,
    corner_radius: Option<CornerRadius>,
    truncate_text: bool,
}

impl HoverButton {
    pub fn new(text: impl Into<egui::WidgetText>, palette: ButtonPalette) -> Self {
        Self {
            text: text.into(),
            palette,
            min_size: egui::Vec2::ZERO,
            corner_radius: None,
            truncate_text: false,
        }
    }

    pub fn min_size(mut self, min_size: impl Into<egui::Vec2>) -> Self {
        self.min_size = min_size.into();
        self
    }

    pub fn corner_radius(mut self, corner_radius: impl Into<CornerRadius>) -> Self {
        self.corner_radius = Some(corner_radius.into());
        self
    }

    pub fn truncate(mut self) -> Self {
        self.truncate_text = true;
        self
    }
}

fn apply_visual(visuals: &mut egui::style::WidgetVisuals, fill: Color32, stroke: Stroke) {
    visuals.bg_fill = fill;
    visuals.weak_bg_fill = fill;
    visuals.bg_stroke = stroke;
}

impl egui::Widget for HoverButton {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let Self {
            text,
            palette,
            min_size,
            corner_radius,
            truncate_text,
        } = self;
        ui.scope(|scope| {
            let widgets = &mut scope.visuals_mut().widgets;
            apply_visual(&mut widgets.inactive, palette.fill, palette.stroke);
            apply_visual(
                &mut widgets.hovered,
                palette.hover_fill,
                palette.hover_stroke,
            );
            apply_visual(
                &mut widgets.active,
                palette.active_fill,
                palette.active_stroke,
            );

            // Grow spacers on both sides keep the label horizontally centered inside
            // fixed-width buttons even when the parent layout is left-aligned
            // (for example popup menus or settings forms).
            let mut button = egui::Button::new((egui::Atom::grow(), text, egui::Atom::grow()))
                .min_size(min_size);
            if let Some(radius) = corner_radius {
                button = button.corner_radius(radius);
            }
            if truncate_text {
                button = button.truncate();
            }
            scope.add(button)
        })
        .inner
    }
}

pub fn primary(text: &str) -> HoverButton {
    primary_with_opacity(text, 1.0)
}

pub fn primary_with_opacity(text: &str, opacity: f32) -> HoverButton {
    primary_sized_with_opacity(text, 14.0, opacity)
}

pub fn primary_sized(text: &str, font_size: f32) -> HoverButton {
    primary_sized_with_opacity(text, font_size, 1.0)
}

pub fn primary_sized_with_opacity(text: &str, font_size: f32, opacity: f32) -> HoverButton {
    let color = accent();
    let [r, g, b, _] = color.to_array();
    let luminance = 0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32;
    let text_color = if luminance > 145.0 {
        Color32::from_rgb(10, 16, 13)
    } else {
        Color32::WHITE
    };
    let fill = color.gamma_multiply(opacity.clamp(0.15, 1.0));
    HoverButton::new(
        egui::RichText::new(text)
            .color(text_color)
            .strong()
            .size(font_size),
        ButtonPalette::filled(fill),
    )
    .corner_radius(CornerRadius::same(RADIUS_CONTROL))
}

pub fn neutral(text: impl Into<egui::WidgetText>) -> HoverButton {
    HoverButton::new(text, ButtonPalette::neutral())
}

pub fn outline(text: impl Into<egui::WidgetText>) -> HoverButton {
    HoverButton::new(text, ButtonPalette::outline())
}

pub fn soft(text: impl Into<egui::WidgetText>) -> HoverButton {
    HoverButton::new(text, ButtonPalette::soft())
}

pub fn danger(text: impl Into<egui::WidgetText>) -> HoverButton {
    HoverButton::new(text, ButtonPalette::danger())
}

pub fn danger_soft(text: impl Into<egui::WidgetText>) -> HoverButton {
    HoverButton::new(text, ButtonPalette::danger_soft())
}

pub fn tonal(
    text: impl Into<egui::WidgetText>,
    active: bool,
    inactive_fill: Color32,
    accent_color: Color32,
) -> HoverButton {
    HoverButton::new(
        text,
        ButtonPalette::tonal(active, inactive_fill, accent_color),
    )
}

pub fn filled(text: impl Into<egui::WidgetText>, fill: Color32) -> HoverButton {
    HoverButton::new(text, ButtonPalette::filled(fill))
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
    ui.painter()
        .circle_filled(rect.center(), rect.width() * 0.5, fill);
    ui.painter().circle_stroke(
        rect.center(),
        rect.width() * 0.5,
        Stroke::new(1.0, TEXT_MUTED.gamma_multiply(0.65)),
    );
    let half = 5.0;
    let center = rect.center();
    let color = if response.hovered() {
        Color32::WHITE
    } else {
        TEXT_MUTED
    };
    ui.painter().line_segment(
        [
            center + egui::vec2(-half, -half),
            center + egui::vec2(half, half),
        ],
        Stroke::new(1.8, color),
    );
    ui.painter().line_segment(
        [
            center + egui::vec2(-half, half),
            center + egui::vec2(half, -half),
        ],
        Stroke::new(1.8, color),
    );
    let clicked = response.clicked();
    response.on_hover_text(tooltip);
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darken_keeps_alpha_and_darkens_rgb() {
        let opaque = Color32::from_rgb(200, 100, 50);
        assert_eq!(
            darken(opaque, 0.5).to_srgba_unmultiplied(),
            [100, 50, 25, 255]
        );
        let translucent = Color32::from_rgba_unmultiplied(200, 100, 50, 128);
        let [r, g, b, a] = darken(translucent, 0.5).to_srgba_unmultiplied();
        assert_eq!(a, 128);
        assert!(r < 200 && g < 100 && b < 50);
    }

    #[test]
    fn button_label_is_centered_in_justified_layout() {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(configure);
        let button_rect = std::sync::Arc::new(std::sync::Mutex::new(None));
        let slot = button_rect.clone();
        let mut output = ctx.run_ui(egui::RawInput::default(), move |ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(240.0, 120.0),
                egui::Layout::top_down_justified(egui::Align::Min),
                |ui| {
                    let response = ui.add(
                        neutral("Открыть папку")
                            .truncate()
                            .min_size(egui::vec2(200.0, 30.0)),
                    );
                    *slot.lock().unwrap() = Some(response.rect);
                },
            );
        });
        let rect = button_rect.lock().unwrap().expect("button rect");
        let text = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some(text),
                _ => None,
            })
            .expect("button label");
        let text_center = text.pos + text.galley.size() * 0.5;
        assert!((text_center.x - rect.center().x).abs() < 1.0);
        assert!((text_center.y - rect.center().y).abs() < 1.0);
        output.textures_delta.clear();
    }

    #[test]
    fn hover_does_not_change_button_geometry() {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(configure);
        let last_rect = std::sync::Arc::new(std::sync::Mutex::new(None));
        let run_frame = |pointer: Option<egui::Pos2>| {
            let mut input = egui::RawInput::default();
            if let Some(pos) = pointer {
                input.events.push(egui::Event::PointerMoved(pos));
            }
            let slot = last_rect.clone();
            let mut output = ctx.run_ui(input, move |ui| {
                ui.horizontal(|row| {
                    let hover = row.add(neutral("Play").min_size(egui::vec2(80.0, 36.0)));
                    let plain =
                        row.add(egui::Button::new("Cancel").min_size(egui::vec2(80.0, 36.0)));
                    let rects = (hover.rect, plain.rect);
                    *slot.lock().unwrap() = Some(rects);
                });
            });
            output.textures_delta.clear();
            last_rect.lock().unwrap().expect("button rects")
        };

        let (hover_idle, plain_idle) = run_frame(None);
        let hovered = hover_idle.center();
        run_frame(Some(hovered));
        let (hover_active, _) = run_frame(Some(hovered));
        assert_eq!(
            hover_idle, hover_active,
            "hover must not move the themed button"
        );
        assert_eq!(plain_idle.size(), hover_active.size());
    }
}
