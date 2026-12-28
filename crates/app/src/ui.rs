//! Shared text layout helpers for the egui front-end.

use std::sync::Arc;

use eframe::egui::{self, Color32, RichText, text::TextWrapping};

/// Lays out text with wrapping limited to `max_rows` rows. When the text does
/// not fit, egui appends an ellipsis and marks the galley as elided.
pub fn wrap_galley(
    ui: &egui::Ui,
    text: &str,
    size: f32,
    strong: bool,
    color: Option<Color32>,
    max_width: f32,
    max_rows: usize,
) -> Arc<egui::Galley> {
    let mut rich = RichText::new(text.to_owned()).size(size);
    if strong {
        rich = rich.strong();
    }
    if let Some(color) = color {
        rich = rich.color(color);
    }
    let mut job = Arc::unwrap_or_clone(egui::WidgetText::from(rich).into_layout_job(
        ui.style(),
        egui::FontSelection::Default,
        egui::Align::LEFT,
    ));
    job.wrap = TextWrapping {
        max_width: max_width.max(1.0),
        max_rows: max_rows.max(1),
        break_anywhere: max_rows <= 1,
        ..Default::default()
    };
    ui.painter().layout_job(job)
}

/// Adds a wrapping label that ends with an ellipsis after `max_rows` rows and
/// shows the full text in a tooltip when it was shortened.
pub fn wrap_elided_label(
    ui: &mut egui::Ui,
    text: &str,
    size: f32,
    strong: bool,
    color: Option<Color32>,
    max_width: f32,
    max_rows: usize,
) -> egui::Response {
    wrap_elided_label_with_sense(
        ui,
        text,
        size,
        strong,
        color,
        max_width,
        max_rows,
        egui::Sense::hover(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn wrap_elided_label_with_sense(
    ui: &mut egui::Ui,
    text: &str,
    size: f32,
    strong: bool,
    color: Option<Color32>,
    max_width: f32,
    max_rows: usize,
    sense: egui::Sense,
) -> egui::Response {
    let galley = wrap_galley(ui, text, size, strong, color, max_width, max_rows);
    let elided = galley.elided;
    let response = ui.add(egui::Label::new(galley).sense(sense));
    if elided {
        response.on_hover_text(text.to_owned())
    } else {
        response
    }
}

/// Single-line label that truncates with an ellipsis at `max_width`.
pub fn truncated_label(
    ui: &mut egui::Ui,
    text: &str,
    size: f32,
    strong: bool,
    color: Option<Color32>,
    max_width: f32,
) -> egui::Response {
    wrap_elided_label(ui, text, size, strong, color, max_width, 1)
}

/// Selectable menu row whose label is truncated to the menu width instead of
/// forcing the popup wider than its parent control.
pub fn selectable_truncated(
    ui: &mut egui::Ui,
    selected: bool,
    label: impl Into<egui::WidgetText>,
) -> egui::Response {
    ui.add(egui::Button::selectable(selected, label.into()).truncate())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_galley_elides_after_max_rows() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let long = "A very long modpack title that cannot fit on a single row";
            let galley = wrap_galley(ui, long, 14.0, true, None, 120.0, 2);
            assert!(galley.elided);
            assert!(galley.rows.len() <= 2);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn wrap_galley_keeps_short_text_intact() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let galley = wrap_galley(ui, "Short name", 14.0, false, None, 240.0, 2);
            assert!(!galley.elided);
            assert_eq!(galley.rows.len(), 1);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn wrap_galley_breaks_long_unspaced_strings_within_width() {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let long = "a".repeat(240);
            let galley = wrap_galley(ui, &long, 14.0, false, None, 120.0, 2);
            assert!(galley.elided);
            assert!(galley.rows.len() <= 2);
            assert!(
                galley.size().x <= 121.0,
                "wrapped text overflowed: {}",
                galley.size().x
            );
        });
        output.textures_delta.clear();
    }
}
