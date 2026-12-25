use eframe::egui;
use stl_core::{Command, Core};

use crate::state::State;

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core, ctx: &egui::Context) {
    let is_russian = state.settings.language == "ru";
    launcher_settings(ui, state, core, ctx, is_russian);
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

fn launcher_settings(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    ctx: &egui::Context,
    is_russian: bool,
) {
    let downloads_title = if is_russian { "Загрузки" } else { "Downloads" };
    section(ui, downloads_title, |ui| {
        let concurrency_label = if is_russian {
            "Параллельные загрузки"
        } else {
            "Parallel downloads"
        };

        ui.add(
            egui::Slider::new(&mut state.settings.concurrency, 4..=64)
                .text(concurrency_label)
                .show_value(true),
        );
        ui.add_space(4.0);

        let concurrency_hint = if is_russian {
            "Количество одновременных загрузок файлов игры и загрузчиков."
        } else {
            "How many game and mod-loader files can download at the same time."
        };
        ui.label(egui::RichText::new(concurrency_hint).weak());
    });

    let instances_title = if is_russian {
        "Новые инстансы"
    } else {
        "New instances"
    };
    section(ui, instances_title, |ui| {
        let memory_label = if is_russian {
            "ОЗУ по умолчанию"
        } else {
            "Default instance RAM"
        };

        ui.add(
            egui::Slider::new(&mut state.settings.default_memory_mb, 1024..=32768)
                .step_by(512.0)
                .text(memory_label)
                .suffix(" MB"),
        );
        ui.add_space(4.0);

        let memory_hint = if is_russian {
            concat!(
                "Это значение будет назначаться новым инстансам. ",
                "Для существующих сборок ОЗУ меняется через Edit."
            )
        } else {
            concat!(
                "This value is assigned to new instances. ",
                "Existing instances can be changed through Edit."
            )
        };
        ui.label(egui::RichText::new(memory_hint).weak());
    });

    let display_title = if is_russian {
        "Язык и отображение"
    } else {
        "Language & display"
    };
    section(ui, display_title, |ui| {
        ui.horizontal(|ui| {
            let language_label = if is_russian {
                "Язык интерфейса"
            } else {
                "Interface language"
            };
            ui.label(language_label);

            let selected_language = if state.settings.language == "ru" {
                "Русский"
            } else {
                "English"
            };
            egui::ComboBox::from_id_salt("launcher-language")
                .selected_text(selected_language)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut state.settings.language, "en".into(), "English");
                    ui.selectable_value(&mut state.settings.language, "ru".into(), "Русский");
                });
        });

        ui.add_space(12.0);
        let window_size_label = if is_russian { "Размер окна" } else { "Window size" };
        ui.label(window_size_label);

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
        let apply_label = if is_russian {
            "Применить размер окна"
        } else {
            "Apply display settings"
        };
        if ui.button(apply_label).clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(state.settings.fullscreen));

            if !state.settings.fullscreen {
                let window_size = egui::vec2(
                    state.settings.window_width,
                    state.settings.window_height,
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(window_size));
            }

            core.send(Command::SaveSettings(state.settings.clone()));
        }
    });

    ui.add_space(14.0);
    ui.horizontal(|ui| {
        let save_label = if is_russian {
            "Сохранить настройки"
        } else {
            "Save settings"
        };
        if ui.button(save_label).clicked() {
            core.send(Command::SaveSettings(state.settings.clone()));
        }

        let save_hint = if is_russian {
            "Изменения сохраняются в профиль лаунчера."
        } else {
            "Changes are saved to your launcher profile."
        };
        ui.label(egui::RichText::new(save_hint).weak());
    });
}
