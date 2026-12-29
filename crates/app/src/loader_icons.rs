//! Shared default instance icon: a simple 3D cube in the accent color.
//!
//! Both the sidebar and the instance grid call this helper so instances
//! without a custom avatar look identical everywhere.

use eframe::egui;
use stl_core::LoaderKind;

/// Paints the default 3D accent cube centered inside `rect`.
pub(crate) fn paint_default_instance_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    _loader: LoaderKind,
) {
    let accent = crate::theme::accent();
    let side = rect.width().min(rect.height());
    let c = rect.center();
    let half_width = side * 0.27;
    let top = egui::pos2(c.x, c.y - side * 0.26);
    let upper_left = egui::pos2(c.x - half_width, c.y - side * 0.13);
    let upper_right = egui::pos2(c.x + half_width, c.y - side * 0.13);
    let middle = egui::pos2(c.x, c.y);
    let lower_left = egui::pos2(c.x - half_width, c.y + side * 0.13);
    let lower_right = egui::pos2(c.x + half_width, c.y + side * 0.13);
    let bottom = egui::pos2(c.x, c.y + side * 0.26);

    let faces = [
        (vec![top, upper_left, middle, upper_right], accent),
        (
            vec![upper_left, lower_left, bottom, middle],
            crate::theme::darken(accent, 0.78),
        ),
        (
            vec![middle, bottom, lower_right, upper_right],
            crate::theme::darken(accent, 0.60),
        ),
    ];
    for (points, fill) in faces {
        painter.add(egui::Shape::convex_polygon(
            points,
            fill,
            egui::Stroke::new(
                (side * 0.012).clamp(0.7, 1.4),
                crate::theme::darken(accent, 0.45),
            ),
        ));
    }
}
