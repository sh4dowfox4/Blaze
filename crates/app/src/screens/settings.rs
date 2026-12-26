use eframe::egui;
use stl_core::{Command, Core};

use crate::{state::State, theme};

pub fn show_modal(ctx: &egui::Context, state: &mut State, core: &Core) {
    if !state.settings_open {
        return;
    }

    let screen = ctx.content_rect();
    let size = egui::vec2(
        720.0_f32.min((screen.width() - 32.0).max(440.0)),
        650.0_f32.min((screen.height() - 32.0).max(360.0)),
    );
    let inner = egui::vec2((size.x - 36.0).max(260.0), (size.y - 36.0).max(220.0));
    let mut close = false;
    let mut save = false;

    let modal = egui::Modal::new(egui::Id::unique("launcher-settings-modal"))
        .backdrop_color(egui::Color32::from_black_alpha(184))
        .frame(
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                .corner_radius(egui::CornerRadius::same(16))
                .inner_margin(egui::Margin::same(18)),
        )
        .show(ctx, |ui| {
            ui.set_min_size(inner);
            ui.set_max_size(inner);

            ui.horizontal(|ui| {
                ui.heading(if state.settings.language == "ru" { "Настройки" } else { "Settings" });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").on_hover_text("Close").clicked() {
                        close = true;
                    }
                });
            });
            ui.separator();
            ui.add_space(6.0);

            egui::ScrollArea::vertical()
                .id_salt("launcher-settings-scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let russian = state.settings.language == "ru";

                    section(ui, if russian { "ОЗУ по умолчанию" } else { "Default RAM" }, |ui| {
                        let max_memory = crate::screens::editor::max_instance_memory_mb();
                        state.settings.default_memory_mb = state
                            .settings
                            .default_memory_mb
                            .clamp(1024, max_memory);
                        ui.horizontal(|row| {
                            row.label(if russian { "Память для новых инстанций" } else { "Memory for new instances" });
                            row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                                row.label(format!("{} MB", state.settings.default_memory_mb));
                            });
                        });
                        draw_visible_memory_slider(ui, &mut state.settings.default_memory_mb, max_memory);
                        ui.label(
                            egui::RichText::new(if russian {
                                format!("Максимум: {max_memory} MB · 2 GB оставлено системе")
                            } else {
                                format!("Maximum: {max_memory} MB · 2 GB reserved for the system")
                            })
                            .weak()
                            .size(12.0),
                        );
                    });

                    section(ui, if russian { "Язык интерфейса" } else { "Interface language" }, |ui| {
                        ui.horizontal(|row| {
                            row.label(if russian { "Язык" } else { "Language" });
                            egui::ComboBox::from_id_salt("launcher-settings-language")
                                .selected_text(if state.settings.language == "ru" { "Русский" } else { "English" })
                                .show_ui(row, |menu| {
                                    menu.selectable_value(&mut state.settings.language, "en".into(), "English");
                                    menu.selectable_value(&mut state.settings.language, "ru".into(), "Русский");
                                });
                        });
                    });

                    section(ui, if russian { "Цвет акцента" } else { "Accent color" }, |ui| {
                        ui.horizontal(|row| {
                            row.label(if russian { "Выбери любой цвет" } else { "Choose any color" });
                            let [r, g, b] = state.settings.accent_color;
                            let mut color = egui::Color32::from_rgb(r, g, b);
                            if row.color_edit_button_srgba(&mut color).changed() {
                                state.settings.accent_color = [color.r(), color.g(), color.b()];
                                theme::set_accent_rgb(state.settings.accent_color);
                            }
                            row.colored_label(theme::accent(), if russian { "Предпросмотр" } else { "Preview" });
                        });
                    });

                    section(ui, if russian { "Java в системе" } else { "System Java" }, |ui| {
                        let mut paths = crate::screens::editor::detected_java();
                        let mut seen = std::collections::HashSet::new();
                        paths.retain(|path| {
                            let identity = path.canonicalize().unwrap_or_else(|_| path.clone());
                            seen.insert(identity)
                        });
                        if let Some(preferred) = paths.first() {
                            ui.horizontal(|row| {
                                row.label(egui::RichText::new("Java").strong().color(theme::accent()));
                                row.label(egui::RichText::new(preferred.display().to_string()).monospace().size(12.0));
                            });
                        } else {
                            ui.label(egui::RichText::new(if russian {
                                "Java не найдена в PATH или JAVA_HOME."
                            } else {
                                "No Java runtime found in PATH or JAVA_HOME."
                            }).weak());
                        }
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(if russian { "Встроенная Java STLauncher:" } else { "STLauncher managed Java:" }).weak());
                        ui.label(egui::RichText::new(core.java_directory().display().to_string()).monospace().size(12.0));
                    });

                    section(ui, if russian { "Папка инстанций" } else { "Instances directory" }, |ui| {
                        let current_path = if state.settings.instances_directory.trim().is_empty() {
                            core.instances_directory().display().to_string()
                        } else {
                            state.settings.instances_directory.clone()
                        };
                        ui.label(egui::RichText::new(current_path).monospace().size(12.0));
                        ui.horizontal(|row| {
                            if row.button(if russian { "Обзор…" } else { "Browse…" }).clicked()
                                && let Some(path) = rfd::FileDialog::new().pick_folder()
                            {
                                state.settings.instances_directory = path.display().to_string();
                            }
                            row.label(egui::RichText::new(if russian {
                                "Существующие инстанции будут скопированы в выбранную папку."
                            } else {
                                "Existing instances will be copied to the selected folder."
                            }).weak().size(11.5));
                        });
                    });
                });

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(if state.settings.language == "ru" { "Отмена" } else { "Cancel" }).clicked() {
                    close = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(theme::primary(if state.settings.language == "ru" { "Сохранить" } else { "Save settings" })).clicked() {
                        save = true;
                    }
                });
            });
        });

    if modal.should_close() {
        close = true;
    }
    if save {
        if state.settings.instances_directory.trim().is_empty() {
            state.settings.instances_directory = core.instances_directory().display().to_string();
        }
        let settings_to_save = state.settings.clone();
        core.send(Command::SaveSettings(settings_to_save));
        // The core reports the canonical path on success. Until then keep the
        // currently active path so a failed directory migration doesn't make
        // the settings dialog display a path that wasn't applied.
        state.settings.instances_directory = core.instances_directory().display().to_string();
        state.settings_snapshot = None;
        state.settings_open = false;
    } else if close {
        if let Some(snapshot) = state.settings_snapshot.take() {
            state.settings = snapshot;
            theme::set_accent_rgb(state.settings.accent_color);
        }
        state.settings_open = false;
    }
}

fn draw_visible_memory_slider(ui: &mut egui::Ui, value_mb: &mut u32, max_memory_mb: u32) {
    const MIN_MB: u32 = 1024;
    const STEP_MB: u32 = 1024;
    let maximum = max_memory_mb.max(MIN_MB);
    let max_steps = maximum.saturating_sub(MIN_MB) / STEP_MB;
    let max_aligned = MIN_MB + max_steps * STEP_MB;
    *value_mb = (*value_mb).clamp(MIN_MB, max_aligned);

    // Draw this control ourselves instead of relying on egui's theme-dependent
    // slider visuals. The track, fill and thumb stay visible in every accent/theme.
    let desired = egui::vec2(ui.available_width().max(220.0), 58.0);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let track_left = rect.left() + 16.0;
    let track_right = rect.right() - 16.0;
    let track_width = (track_right - track_left).max(1.0);
    let center_y = rect.top() + 22.0;

    if (response.clicked() || response.dragged()) && max_steps > 0 {
        if let Some(pointer) = response.interact_pointer_pos() {
            let ratio = ((pointer.x - track_left) / track_width).clamp(0.0, 1.0);
            let selected_step = (ratio * max_steps as f32).round() as u32;
            *value_mb = MIN_MB + selected_step * STEP_MB;
        }
    }

    let ratio = if max_steps == 0 {
        0.0
    } else {
        ((*value_mb - MIN_MB) as f32 / (max_aligned - MIN_MB) as f32).clamp(0.0, 1.0)
    };
    let knob_x = track_left + ratio * track_width;
    let track_rect = egui::Rect::from_min_max(
        egui::pos2(track_left, center_y - 6.0),
        egui::pos2(track_right, center_y + 6.0),
    );
    painter.rect_filled(
        track_rect,
        egui::CornerRadius::same(6),
        egui::Color32::from_rgb(76, 84, 96),
    );
    let filled_rect = egui::Rect::from_min_max(
        egui::pos2(track_left, center_y - 6.0),
        egui::pos2(knob_x.max(track_left + 2.0), center_y + 6.0),
    );
    painter.rect_filled(filled_rect, egui::CornerRadius::same(6), theme::accent());

    // Small marks make the 1 GB increments visible without crowding the track.
    if max_steps > 0 && max_steps <= 24 {
        for step in 0..=max_steps {
            let x = track_left + track_width * step as f32 / max_steps as f32;
            painter.line_segment(
                [egui::pos2(x, center_y - 9.0), egui::pos2(x, center_y + 9.0)],
                egui::Stroke::new(1.0, egui::Color32::from_white_alpha(110)),
            );
        }
    }

    let knob = egui::pos2(knob_x, center_y);
    painter.circle_filled(knob, 13.0, egui::Color32::from_rgb(18, 20, 24));
    painter.circle_filled(knob, 11.0, egui::Color32::from_rgb(248, 250, 252));
    painter.circle_stroke(knob, 11.0, egui::Stroke::new(2.5, theme::accent()));
    painter.circle_filled(knob, 4.5, theme::accent());

    let label_y = rect.bottom() - 2.0;
    painter.text(
        egui::pos2(track_left, label_y),
        egui::Align2::LEFT_BOTTOM,
        "1 GB",
        egui::FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );
    painter.text(
        egui::pos2(track_right, label_y),
        egui::Align2::RIGHT_BOTTOM,
        format!("{} GB", max_aligned / 1024),
        egui::FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );

    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    response.on_hover_text(format!("{} MB", *value_mb));
}

fn section<R>(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(14))
        .outer_margin(egui::Margin::symmetric(0, 4))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(title).strong().size(15.0));
            ui.add_space(8.0);
            add_contents(ui)
        })
        .inner
}
