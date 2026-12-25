use eframe::egui;
use stl_core::{Command, Core};

use crate::{state::State, theme};

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let is_russian = state.settings.language == "ru";
    let mut changed = false;

    ui.label(
        egui::RichText::new(if is_russian {
            "Настрой внешний вид рабочей области. Изменения сразу видны в интерфейсе."
        } else {
            "Personalize the workspace. Changes are previewed throughout the interface."
        })
        .weak(),
    );
    ui.add_space(14.0);

    section(
        ui,
        if is_russian {
            "Фоновое изображение"
        } else {
            "Background image"
        },
        |ui| {
            ui.label(
                egui::RichText::new(if is_russian {
                    "Фон отображается в основной рабочей области на всех страницах."
                } else {
                    "The wallpaper appears in the main workspace on every page."
                })
                .weak(),
            );
            ui.add_space(10.0);

            ui.horizontal_wrapped(|ui| {
                let choose_label = if is_russian {
                    "Выбрать изображение…"
                } else {
                    "Choose image…"
                };

                if ui.button(choose_label).clicked() {
                    let selected_file = rfd::FileDialog::new()
                        .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                        .pick_file();

                    if let Some(file) = selected_file {
                        state.settings.background_path = Some(file.display().to_string());
                        changed = true;
                    }
                }

                let has_background = state.settings.background_path.is_some();
                let remove_label = if is_russian {
                    "Убрать фон"
                } else {
                    "Remove background"
                };

                if has_background && ui.button(remove_label).clicked() {
                    state.settings.background_path = None;
                    changed = true;
                }
            });

            ui.add_space(6.0);
            let empty_path = if is_russian {
                "Изображение не выбрано"
            } else {
                "No image selected"
            };
            let path = state
                .settings
                .background_path
                .as_deref()
                .unwrap_or(empty_path);

            ui.label(egui::RichText::new(path).weak());
        },
    );

    section(
        ui,
        if is_russian {
            "Настройка фона"
        } else {
            "Background adjustments"
        },
        |ui| {
            changed |= slider_row(
                ui,
                &mut state.settings.background_blur,
                0.0..=24.0,
                if is_russian { "Размытие" } else { "Blur" },
                " px",
                170.0,
            );
            changed |= slider_row(
                ui,
                &mut state.settings.background_brightness,
                0.10..=1.50,
                if is_russian { "Яркость" } else { "Brightness" },
                "%",
                170.0,
            );

            let brightness_hint = if is_russian {
                "100% — исходная яркость. Чем выше значение, тем светлее фон."
            } else {
                "100% is the original brightness. Higher values make the wallpaper lighter."
            };
            ui.label(egui::RichText::new(brightness_hint).weak());
        },
    );

    section(
        ui,
        if is_russian {
            "Цвет и элементы интерфейса"
        } else {
            "Accent & interface"
        },
        |ui| {
            ui.horizontal(|ui| {
                ui.label(if is_russian {
                    "Цвет акцента"
                } else {
                    "Accent color"
                });

                let mut accent = egui::Color32::from_rgba_unmultiplied(
                    state.settings.accent_color[0],
                    state.settings.accent_color[1],
                    state.settings.accent_color[2],
                    state.settings.accent_color[3],
                );

                if ui.color_edit_button_srgba(&mut accent).changed() {
                    state.settings.accent_color = accent.to_array();
                    changed = true;
                }

                ui.weak(if is_russian {
                    "Выбери любой цвет"
                } else {
                    "Choose any color"
                });
            });

            ui.add_space(12.0);
            changed |= slider_row(
                ui,
                &mut state.settings.button_opacity,
                0.15..=1.0,
                if is_russian {
                    "Прозрачность кнопок"
                } else {
                    "Button opacity"
                },
                "%",
                170.0,
            );
            changed |= slider_row(
                ui,
                &mut state.settings.font_size,
                12.0..=20.0,
                if is_russian {
                    "Размер шрифта"
                } else {
                    "Font size"
                },
                " px",
                170.0,
            );

            ui.add_space(10.0);
            let preview_label = if is_russian { "Предпросмотр" } else { "Preview" };
            ui.label(egui::RichText::new(preview_label).strong());

            let preview_alpha = state.settings.button_opacity.clamp(0.15, 1.0);
            let preview_fill = theme::SURFACE_HI.gamma_multiply(preview_alpha);

            egui::Frame::new()
                .fill(preview_fill)
                .stroke(egui::Stroke::new(1.0, theme::accent()))
                .corner_radius(egui::CornerRadius::same(10))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let sample_text = if is_russian {
                            "Пример текста"
                        } else {
                            "Sample text"
                        };
                        let button_label = if is_russian { "Кнопка" } else { "Button" };

                        ui.label(
                            egui::RichText::new(sample_text)
                                .size(state.settings.font_size),
                        );
                        ui.add_space(14.0);
                        ui.add(theme::primary_with_opacity(button_label, preview_alpha));
                    });
                });
        },
    );

    ui.add_space(14.0);
    ui.horizontal(|ui| {
        let save_label = if is_russian {
            "Сохранить оформление"
        } else {
            "Save appearance"
        };

        if ui.add(theme::primary(save_label)).clicked() {
            core.send(Command::SaveSettings(state.settings.clone()));
        }

        let reset_label = if is_russian { "Сбросить" } else { "Reset" };
        if ui.button(reset_label).clicked() {
            state.settings.background_path = None;
            state.settings.background_blur = 0.0;
            state.settings.background_brightness = 0.35;
            state.settings.button_opacity = 0.88;
            state.settings.font_size = 15.0;
            state.settings.accent_color = [38, 211, 123, 255];

            changed = true;
            core.send(Command::SaveSettings(state.settings.clone()));
        }
    });

    if changed {
        ui.ctx().request_repaint();
    }
}

fn section<R>(
    ui: &mut egui::Ui,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(18))
        .outer_margin(egui::Margin::symmetric(0, 4))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(title).strong().size(16.0));
            ui.add_space(12.0);
            add_contents(ui)
        })
        .inner
}

fn slider_row(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    label: &str,
    suffix: &str,
    label_width: f32,
) -> bool {
    let mut changed = false;

    ui.horizontal(|ui| {
        ui.add_sized([label_width, 28.0], egui::Label::new(label));

        let slider_width = (ui.available_width() - 90.0).max(80.0);
        let response = ui.add_sized(
            [slider_width, 28.0],
            egui::Slider::new(value, range).show_value(false),
        );
        changed = response.changed();

        let shown_value = if suffix == "%" {
            format!("{:.0}%", *value * 100.0)
        } else {
            format!("{:.1}{}", *value, suffix)
        };
        ui.add_sized([74.0, 28.0], egui::Label::new(shown_value));
    });

    changed
}
