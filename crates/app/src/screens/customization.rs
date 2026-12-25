use eframe::egui;
use stl_core::{Command, Core};

use crate::{state::State, theme};

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let ru = state.settings.language == "ru";
    ui.label(
        egui::RichText::new(if ru {
            "Настрой внешний вид рабочей области. Изменения сразу видны в интерфейсе."
        } else {
            "Personalize the workspace. Changes are previewed throughout the interface."
        })
        .weak(),
    );
    ui.add_space(14.0);

    let mut changed = false;
    section(ui, if ru { "Фоновое изображение" } else { "Background image" }, |ui| {
        ui.label(
            egui::RichText::new(if ru {
                "Фон отображается в основной рабочей области на всех страницах."
            } else {
                "The wallpaper appears in the main workspace on every page."
            })
            .weak(),
        );
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(if ru { "Выбрать изображение…" } else { "Choose image…" }).clicked() {
                if let Some(file) = rfd::FileDialog::new()
                    .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                    .pick_file()
                {
                    state.settings.background_path = Some(file.display().to_string());
                    changed = true;
                }
            }
            if state.settings.background_path.is_some()
                && ui.button(if ru { "Убрать фон" } else { "Remove background" }).clicked()
            {
                state.settings.background_path = None;
                changed = true;
            }
        });
        ui.add_space(6.0);
        let path = state.settings.background_path.as_deref().unwrap_or(
            if ru { "Изображение не выбрано" } else { "No image selected" },
        );
        ui.label(egui::RichText::new(path).weak());
    });

    section(ui, if ru { "Настройка фона" } else { "Background adjustments" }, |ui| {
        changed |= slider_row(ui, &mut state.settings.background_blur, 0.0..=24.0,
            if ru { "Размытие" } else { "Blur" }, " px", 170.0);
        changed |= slider_row(ui, &mut state.settings.background_brightness, 0.10..=1.50,
            if ru { "Яркость" } else { "Brightness" }, "%", 170.0);
        ui.label(egui::RichText::new(if ru {
            "100% — исходная яркость. Чем выше значение, тем светлее фон."
        } else {
            "100% is the original brightness. Higher values make the wallpaper lighter."
        }).weak());
    });

    section(ui, if ru { "Цвет и элементы интерфейса" } else { "Accent & interface" }, |ui| {
        ui.horizontal(|ui| {
            ui.label(if ru { "Цвет акцента" } else { "Accent color" });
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
            ui.weak(if ru { "Выбери любой цвет" } else { "Choose any color" });
        });
        ui.add_space(12.0);
        changed |= slider_row(ui, &mut state.settings.button_opacity, 0.15..=1.0,
            if ru { "Прозрачность кнопок" } else { "Button opacity" }, "%", 170.0);
        changed |= slider_row(ui, &mut state.settings.font_size, 12.0..=20.0,
            if ru { "Размер шрифта" } else { "Font size" }, " px", 170.0);
        ui.add_space(10.0);
        ui.label(egui::RichText::new(if ru { "Предпросмотр" } else { "Preview" }).strong());
        let preview_alpha = state.settings.button_opacity.clamp(0.15, 1.0);
        let preview_fill = theme::SURFACE_HI.gamma_multiply(preview_alpha);
        egui::Frame::new()
            .fill(preview_fill)
            .stroke(egui::Stroke::new(1.0, theme::accent()))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(if ru { "Пример текста" } else { "Sample text" })
                            .size(state.settings.font_size),
                    );
                    ui.add_space(14.0);
                    ui.add(theme::primary_with_opacity(
                        if ru { "Кнопка" } else { "Button" },
                        preview_alpha,
                    ));
                });
            });
    });

    ui.add_space(14.0);
    ui.horizontal(|ui| {
        if ui.add(theme::primary(if ru { "Сохранить оформление" } else { "Save appearance" })).clicked() {
            core.send(Command::SaveSettings(state.settings.clone()));
        }
        if ui.button(if ru { "Сбросить" } else { "Reset" }).clicked() {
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

fn section<R>(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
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
        let shown = if suffix == "%" {
            format!("{:.0}%", *value * 100.0)
        } else {
            format!("{:.1}{}", *value, suffix)
        };
        ui.add_sized([74.0, 28.0], egui::Label::new(shown));
    });
    changed
}
