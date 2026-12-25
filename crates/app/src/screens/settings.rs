use eframe::egui;
use stl_core::{Command, Core};

use crate::state::{SettingsTab, State};

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core, ctx: &egui::Context) {
    let ru = state.settings.language == "ru";

    // Settings has one page title (rendered by the app header) and two internal tabs.
    ui.horizontal(|ui| {
        let available = ui.available_width();
        let tab_width = ((available - 10.0) / 2.0).max(150.0);
        let launcher_label = if ru { "Лаунчер" } else { "Launcher" };
        let customization_label = if ru { "Кастомизация" } else { "Customization" };
        let inactive_fill = ui.style().visuals.widgets.inactive.bg_fill;
        if ui.add_sized(
            [tab_width, 38.0],
            egui::Button::new(egui::RichText::new(launcher_label).strong())
                .fill(if state.settings_tab == SettingsTab::Launcher {
                    crate::theme::accent().gamma_multiply(0.22)
                } else {
                    inactive_fill
                }),
        ).clicked() {
            state.settings_tab = SettingsTab::Launcher;
        }
        if ui.add_sized(
            [tab_width, 38.0],
            egui::Button::new(egui::RichText::new(customization_label).strong())
                .fill(if state.settings_tab == SettingsTab::Customization {
                    crate::theme::accent().gamma_multiply(0.22)
                } else {
                    inactive_fill
                }),
        ).clicked() {
            state.settings_tab = SettingsTab::Customization;
        }
    });
    ui.add_space(18.0);

    match state.settings_tab {
        SettingsTab::Launcher => launcher_settings(ui, state, core, ctx, ru),
        SettingsTab::Customization => crate::screens::customization::show(ui, state, core),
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

fn launcher_settings(ui: &mut egui::Ui, state: &mut State, core: &Core, ctx: &egui::Context, ru: bool) {
    section(ui, if ru { "Загрузки" } else { "Downloads" }, |ui| {
        ui.add(
            egui::Slider::new(&mut state.settings.concurrency, 4..=64)
                .text(if ru { "Параллельные загрузки" } else { "Parallel downloads" })
                .show_value(true),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(if ru {
                "Количество одновременных загрузок файлов игры и загрузчиков."
            } else {
                "How many game and mod-loader files can download at the same time."
            })
            .weak(),
        );
    });

    section(ui, if ru { "Новые инстансы" } else { "New instances" }, |ui| {
        ui.add(
            egui::Slider::new(&mut state.settings.default_memory_mb, 1024..=32768)
                .step_by(512.0)
                .text(if ru { "ОЗУ по умолчанию" } else { "Default instance RAM" })
                .suffix(" MB"),
        );
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(if ru {
                "Это значение будет назначаться новым инстансам. Для существующих сборок ОЗУ меняется через Edit."
            } else {
                "This value is assigned to new instances. Existing instances can be changed through Edit."
            })
            .weak(),
        );
    });

    section(ui, if ru { "Язык и отображение" } else { "Language & display" }, |ui| {
        ui.horizontal(|ui| {
            ui.label(if ru { "Язык интерфейса" } else { "Interface language" });
            egui::ComboBox::from_id_salt("launcher-language")
                .selected_text(if state.settings.language == "ru" { "Русский" } else { "English" })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.settings.language, "en".into(), "English");
                    ui.selectable_value(&mut state.settings.language, "ru".into(), "Русский");
                });
        });

        ui.add_space(12.0);
        ui.label(if ru { "Размер окна" } else { "Window size" });
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut state.settings.window_width)
                    .range(900.0..=3000.0)
                    .speed(5.0)
                    .suffix(" px"),
            );
            ui.label("×");
            ui.add(
                egui::DragValue::new(&mut state.settings.window_height)
                    .range(620.0..=2000.0)
                    .speed(5.0)
                    .suffix(" px"),
            );
            ui.add_space(12.0);
            ui.checkbox(&mut state.settings.fullscreen, "Fullscreen");
        });
        ui.add_space(10.0);
        if ui.button(if ru { "Применить размер окна" } else { "Apply display settings" }).clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(state.settings.fullscreen));
            if !state.settings.fullscreen {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                    state.settings.window_width,
                    state.settings.window_height,
                )));
            }
            core.send(Command::SaveSettings(state.settings.clone()));
        }
    });

    ui.add_space(14.0);
    ui.horizontal(|ui| {
        if ui.button(if ru { "Сохранить настройки" } else { "Save settings" }).clicked() {
            core.send(Command::SaveSettings(state.settings.clone()));
        }
        ui.label(
            egui::RichText::new(if ru { "Изменения сохраняются в профиль лаунчера." } else { "Changes are saved to your launcher profile." })
                .weak(),
        );
    });
}
