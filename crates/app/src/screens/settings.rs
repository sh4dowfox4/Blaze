use eframe::egui;
use stl_core::{Command, Core};

use crate::state::{Account, Screen, SettingsTab, State};
use crate::theme;
use crate::ui;

const GITHUB_REPO_URL: &str = "https://github.com/sh4dowfox4/Blaze";

const ACCENT_PRESETS: [(&str, [u8; 3]); 6] = [
    ("Blaze Orange", [255, 146, 36]),
    ("Blaze Gold", [255, 184, 48]),
    ("Emerald", [38, 211, 123]),
    ("Sky", [56, 189, 248]),
    ("Violet", [139, 92, 246]),
    ("Rose", [244, 63, 94]),
];

pub fn show_modal(
    ctx: &egui::Context,
    state: &mut State,
    core: &Core,
    skin: Option<&egui::TextureHandle>,
) {
    if !state.settings_open {
        return;
    }

    let screen = ctx.content_rect();
    let size = egui::vec2(
        780.0_f32.min((screen.width() - 32.0).max(460.0)),
        700.0_f32.min((screen.height() - 32.0).max(400.0)),
    );
    let inner = egui::vec2((size.x - 40.0).max(280.0), (size.y - 40.0).max(240.0));
    let mut close = false;
    let mut save = false;
    let mut open_sign_in = false;
    let mut sign_out = false;
    let mut sign_in_offline: Option<String> = None;
    let mut open_github = false;
    let russian = state.settings.language == "ru";

    let modal = egui::Modal::new(egui::Id::unique("launcher-settings-modal"))
        .backdrop_color(egui::Color32::from_black_alpha(190))
        .frame(
            egui::Frame::new()
                .fill(theme::BG)
                .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::same(20)),
        )
        .show(ctx, |ui| {
            ui.set_min_size(inner);
            ui.set_max_size(inner);

            // Header
            ui.horizontal(|ui| {
                ui.vertical(|title| {
                    title.spacing_mut().item_spacing.y = 2.0;
                    title.label(
                        egui::RichText::new(if russian { "Настройки" } else { "Settings" })
                            .strong()
                            .size(21.0),
                    );
                    title.label(
                        egui::RichText::new(if russian {
                            "Аккаунт, внешний вид, производительность и Java."
                        } else {
                            "Account, appearance, performance and Java."
                        })
                        .weak()
                        .size(12.5),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::modal_close_button(ui, if russian { "Закрыть" } else { "Close" }) {
                        close = true;
                    }
                });
            });
            ui.add_space(10.0);

            // Sub-tab bar
            ui.horizontal(|tabs| {
                tabs.spacing_mut().item_spacing.x = 8.0;
                let tab_specs = [
                    (
                        SettingsTab::General,
                        if russian { "Основные" } else { "General" },
                    ),
                    (
                        SettingsTab::Appearance,
                        if russian {
                            "Внешний вид"
                        } else {
                            "Appearance"
                        },
                    ),
                    (
                        SettingsTab::Launcher,
                        if russian { "Лаунчер" } else { "Launcher" },
                    ),
                ];
                for (tab, label) in tab_specs {
                    let active = state.settings_tab == tab;
                    if tab_button(tabs, label, active).clicked() {
                        state.settings_tab = tab;
                    }
                }
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(8.0);

            let footer_height = 50.0;
            let scroll_height = (ui.available_height() - footer_height).max(160.0);
            egui::ScrollArea::vertical()
                .id_salt(("launcher-settings-scroll", state.settings_tab as u8))
                .max_height(scroll_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 12.0;

                    match state.settings_tab {
                        SettingsTab::General => {
                            draw_general_tab(
                                ui,
                                state,
                                core,
                                skin,
                                russian,
                                &mut open_sign_in,
                                &mut sign_out,
                                &mut sign_in_offline,
                                &mut open_github,
                            );
                        }
                        SettingsTab::Appearance => {
                            draw_appearance_tab(ui, state, russian);
                        }
                        SettingsTab::Launcher => {
                            draw_launcher_tab(ui, state, core, russian);
                        }
                    }
                });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui
                    .button(if russian { "Отмена" } else { "Cancel" })
                    .clicked()
                {
                    close = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(theme::primary(if russian {
                            "Сохранить"
                        } else {
                            "Save settings"
                        }))
                        .clicked()
                    {
                        save = true;
                    }
                });
            });
        });

    if modal.should_close() {
        close = true;
    }

    if open_github {
        ctx.open_url(egui::OpenUrl::new_tab(GITHUB_REPO_URL));
    }

    if let Some(nick) = sign_in_offline {
        state.sign_in_error = None;
        core.send(Command::SignInOffline(nick));
    } else if open_sign_in {
        state.settings_open = false;
        state.screen = Screen::SignIn;
    } else if sign_out {
        core.send(Command::SignOut);
    } else if save {
        if state.settings.instances_directory.trim().is_empty() {
            state.settings.instances_directory = core.instances_directory().display().to_string();
        }
        let settings_to_save = state.settings.clone();
        core.send(Command::SaveSettings(settings_to_save));
        state.settings.instances_directory = core.instances_directory().display().to_string();
        state.settings_snapshot = None;
        state.settings_open = false;
    } else if close {
        if let Some(snapshot) = state.settings_snapshot.take() {
            state.settings = snapshot;
            theme::set_accent_rgb(state.settings.accent_color);
            theme::set_animations_enabled(state.settings.animations_enabled);
        }
        state.settings_open = false;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_general_tab(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    skin: Option<&egui::TextureHandle>,
    russian: bool,
    open_sign_in: &mut bool,
    sign_out: &mut bool,
    sign_in_offline: &mut Option<String>,
    open_github: &mut bool,
) {
    // 1. Account / Auth
    section(
        ui,
        if russian { "Авторизация" } else { "Account" },
        if russian {
            "Вход через лицензию Microsoft или оффлайн-ник."
        } else {
            "Sign in with a Microsoft account or an offline nickname."
        },
        |ui| {
            ui.horizontal(|row| {
                row.spacing_mut().item_spacing.x = 14.0;
                crate::app::profile_avatar(row, skin, 48.0);
                let info_width = (row.available_width() - 48.0 - 14.0 - 170.0).max(160.0);
                row.vertical(|info| {
                    info.set_max_width(info_width);
                    info.spacing_mut().item_spacing.y = 3.0;
                    match &state.account {
                        Account::SignedIn { name, uuid } => {
                            ui::truncated_label(info, name, 16.0, true, None, info_width);
                            let short_uuid: String = uuid.chars().take(8).collect();
                            info.label(
                                egui::RichText::new(if russian {
                                    format!("Microsoft · Лицензия · ID {short_uuid}…")
                                } else {
                                    format!("Microsoft · Licensed · ID {short_uuid}…")
                                })
                                .size(12.0)
                                .color(theme::accent()),
                            );
                        }
                        Account::Offline { name, uuid } => {
                            ui::truncated_label(info, name, 16.0, true, None, info_width);
                            let short_uuid: String = uuid.chars().take(8).collect();
                            info.label(
                                egui::RichText::new(if russian {
                                    format!("Оффлайн-профиль · ID {short_uuid}…")
                                } else {
                                    format!("Offline profile · ID {short_uuid}…")
                                })
                                .size(12.0)
                                .color(theme::WARNING),
                            );
                        }
                        Account::Checking => {
                            info.label(
                                egui::RichText::new(if russian {
                                    "Проверка аккаунта…"
                                } else {
                                    "Checking account…"
                                })
                                .strong()
                                .size(15.0),
                            );
                            info.label(
                                egui::RichText::new(if russian {
                                    "Пожалуйста, подожди"
                                } else {
                                    "Please wait"
                                })
                                .weak()
                                .size(12.0),
                            );
                        }
                        Account::Requesting | Account::Waiting { .. } => {
                            info.label(
                                egui::RichText::new(if russian {
                                    "Ожидание входа Microsoft…"
                                } else {
                                    "Waiting for Microsoft sign-in…"
                                })
                                .strong()
                                .size(15.0),
                            );
                            info.label(
                                egui::RichText::new(if russian {
                                    "Завершите авторизацию в браузере"
                                } else {
                                    "Finish signing in inside your browser"
                                })
                                .weak()
                                .size(12.0),
                            );
                        }
                        Account::SignedOut => {
                            info.label(
                                egui::RichText::new(if russian {
                                    "Вы не вошли в аккаунт"
                                } else {
                                    "Not signed in"
                                })
                                .strong()
                                .size(15.0),
                            );
                            info.label(
                                egui::RichText::new(if russian {
                                    "Войдите через Microsoft или укажите оффлайн-ник ниже."
                                } else {
                                    "Sign in with Microsoft or enter an offline nickname below."
                                })
                                .weak()
                                .size(12.0),
                            );
                        }
                    }
                });

                row.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |actions| match &state.account {
                        Account::SignedIn { .. } | Account::Offline { .. } => {
                            let sign_out_btn = theme::danger_soft(
                                egui::RichText::new(if russian { "Выйти" } else { "Sign out" })
                                    .color(theme::ERROR),
                            )
                            .corner_radius(egui::CornerRadius::same(8));
                            if actions.add(sign_out_btn).clicked() {
                                *sign_out = true;
                            }
                        }
                        Account::Checking => {}
                        Account::SignedOut | Account::Requesting | Account::Waiting { .. } => {
                            if actions
                                .add(theme::primary(if russian {
                                    "Войти (Microsoft)"
                                } else {
                                    "Sign in (Microsoft)"
                                }))
                                .clicked()
                            {
                                *open_sign_in = true;
                            }
                        }
                    },
                );
            });

            if matches!(
                state.account,
                Account::SignedOut | Account::Offline { .. }
            ) {
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);
                ui.horizontal(|row| {
                    row.spacing_mut().item_spacing.x = 10.0;
                    row.label(
                        egui::RichText::new(if russian {
                            "Оффлайн-ник:"
                        } else {
                            "Offline nick:"
                        })
                        .strong()
                        .size(13.0),
                    );
                    row.add_sized(
                        [210.0, 34.0],
                        egui::TextEdit::singleline(&mut state.offline_nick_input).align(egui::Align2::LEFT_CENTER)
                            .hint_text("Steve"),
                    );
                    let nick = state.offline_nick_input.trim().to_owned();
                    if row
                        .add_enabled(
                            !nick.is_empty(),
                            theme::neutral(if russian {
                                "Войти по нику"
                            } else {
                                "Use nickname"
                            })
                            .corner_radius(egui::CornerRadius::same(8))
                            .min_size(egui::vec2(0.0, 34.0)),
                        )
                        .clicked()
                    {
                        *sign_in_offline = Some(nick);
                    }
                });
                if let Some(err) = state.sign_in_error.as_deref() {
                    ui.add_space(4.0);
                    ui.colored_label(theme::ERROR, err);
                }
                ui.label(
                    egui::RichText::new(if russian {
                        "От 3 до 16 символов: латинские буквы, цифры или «_»."
                    } else {
                        "3 to 16 characters: ASCII letters, digits or '_'."
                    })
                    .weak()
                    .size(11.5),
                );
            }
        },
    );

    // 2. Language
    section(
        ui,
        if russian { "Язык" } else { "Language" },
        if russian {
            "Язык интерфейса лаунчера."
        } else {
            "Launcher interface language."
        },
        |ui| {
            setting_row(
                ui,
                if russian {
                    "Язык интерфейса"
                } else {
                    "Interface language"
                },
                if russian {
                    "Применяется мгновенно ко всем экранам."
                } else {
                    "Applies immediately across all screens."
                },
                |row| {
                    egui::ComboBox::from_id_salt("launcher-settings-language")
                        .selected_text(if state.settings.language == "ru" {
                            "Русский"
                        } else {
                            "English"
                        })
                        .width(150.0)
                        .show_ui(row, |menu| {
                            menu.selectable_value(&mut state.settings.language, "en".into(), "English");
                            menu.selectable_value(&mut state.settings.language, "ru".into(), "Русский");
                        });
                },
            );
        },
    );

    // 3. About + GitHub + Updates
    section(
        ui,
        if russian { "О лаунчере" } else { "About" },
        if russian {
            "Версия сборки, проверка обновлений и исходный код."
        } else {
            "Build version, updates and source code repository."
        },
        |ui| {
            ui.horizontal(|row| {
                row.label(
                    egui::RichText::new(format!("Blaze v{}", env!("CARGO_PKG_VERSION")))
                        .strong()
                        .size(15.0)
                        .color(theme::accent()),
                );
                row.label(
                    egui::RichText::new(format!(
                        "·  {} / {}",
                        std::env::consts::OS,
                        std::env::consts::ARCH
                    ))
                    .weak()
                    .size(12.5),
                );
                row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |right| {
                    if github_button(right).clicked() {
                        *open_github = true;
                    }
                    right.add_space(6.0);
                    if let Some(info) = state.update_available.as_ref() {
                        let label = if russian {
                            format!("Обновить до v{}", info.latest_version)
                        } else {
                            format!("Update to v{}", info.latest_version)
                        };
                        if right.add(theme::primary(&label)).clicked() {
                            state.settings_open = false;
                            state.update_modal_open = true;
                        }
                    } else if state.update_checking {
                        right.add_enabled(
                            false,
                            theme::neutral(if russian { "Проверка…" } else { "Checking…" }),
                        );
                    } else if right
                        .add(theme::neutral(if russian {
                            "Проверить обновления"
                        } else {
                            "Check for updates"
                        }))
                        .clicked()
                    {
                        core.send(Command::CheckForUpdate { manual: true });
                    }
                });
            });
        },
    );
}

fn draw_appearance_tab(ui: &mut egui::Ui, state: &mut State, russian: bool) {
    // 1. Customization
    section(
        ui,
        if russian {
            "Кастомизация"
        } else {
            "Customization"
        },
        if russian {
            "Вид главной страницы, анимации и цвет акцента."
        } else {
            "Home layout, animations and accent color."
        },
        |ui| {
            setting_row(
                ui,
                if russian {
                    "Вид инстанций на главной"
                } else {
                    "Home instance view"
                },
                if russian {
                    "Отображение списка или плиток."
                } else {
                    "Choose between list rows or compact tiles."
                },
                |row| {
                    let is_tiles = state.settings.home_instance_view == "tiles";
                    if segmented_pill(
                        row,
                        if russian { "Плитки" } else { "Tiles" },
                        is_tiles,
                    )
                    .clicked()
                    {
                        state.settings.home_instance_view = "tiles".into();
                    }
                    if segmented_pill(
                        row,
                        if russian { "Список" } else { "List" },
                        !is_tiles,
                    )
                    .clicked()
                    {
                        state.settings.home_instance_view = "list".into();
                    }
                },
            );

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            setting_row(
                ui,
                if russian {
                    "Плавные анимации"
                } else {
                    "Smooth animations"
                },
                if russian {
                    "Отключите для экономии ресурсов на слабых устройствах."
                } else {
                    "Disable for maximum speed on low-end devices."
                },
                |row| {
                    let toggle = settings_toggle_switch(row, state.settings.animations_enabled);
                    if toggle.clicked() {
                        state.settings.animations_enabled = !state.settings.animations_enabled;
                        theme::set_animations_enabled(state.settings.animations_enabled);
                    }
                },
            );

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            setting_row(
                ui,
                if russian {
                    "Цвет акцента"
                } else {
                    "Accent color"
                },
                if russian {
                    "Выберите пресет или свой оттенок."
                } else {
                    "Pick a preset swatch or a custom color."
                },
                |row| {
                    let [r, g, b] = state.settings.accent_color;
                    let mut color = egui::Color32::from_rgb(r, g, b);
                    if row.color_edit_button_srgba(&mut color).changed() {
                        state.settings.accent_color = [color.r(), color.g(), color.b()];
                        theme::set_accent_rgb(state.settings.accent_color);
                    }
                    row.add_space(4.0);
                    for (name, rgb) in ACCENT_PRESETS.iter().rev() {
                        let swatch_color = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                        let selected = state.settings.accent_color == *rgb;
                        let (rect, response) =
                            row.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::click());
                        row.painter().circle_filled(rect.center(), 10.0, swatch_color);
                        if selected {
                            row.painter().circle_stroke(
                                rect.center(),
                                12.0,
                                egui::Stroke::new(2.0, egui::Color32::WHITE),
                            );
                        } else if response.hovered() {
                            row.painter().circle_stroke(
                                rect.center(),
                                11.5,
                                egui::Stroke::new(1.5, swatch_color.gamma_multiply(0.8)),
                            );
                        }
                        if response.on_hover_text(*name).clicked() {
                            state.settings.accent_color = *rgb;
                            theme::set_accent_rgb(*rgb);
                        }
                    }
                },
            );
        },
    );

    // 2. Custom background image (blur & dimming)
    section(
        ui,
        if russian {
            "Фоновая картинка"
        } else {
            "Background image"
        },
        if russian {
            "Установите своё изображение с настройкой блюра и затемнения."
        } else {
            "Choose a custom wallpaper with adjustable blur and dimming."
        },
        |ui| {
            let current_bg = state.settings.background_image_path.trim().to_owned();
            if current_bg.is_empty() {
                ui.label(
                    egui::RichText::new(if russian {
                        "Фон не выбран (используется стандартная тёмная тема)."
                    } else {
                        "No background selected (using default dark theme)."
                    })
                    .weak()
                    .size(12.0),
                );
            } else {
                path_chip(ui, &current_bg);
            }
            ui.add_space(6.0);
            ui.horizontal(|row| {
                if row
                    .add(theme::primary(if russian {
                        "Выбрать изображение…"
                    } else {
                        "Choose image…"
                    }))
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                        .pick_file()
                {
                    state.settings.background_image_path = path.display().to_string();
                }
                if !current_bg.is_empty()
                    && row
                        .button(if russian { "Убрать фон" } else { "Clear" })
                        .clicked()
                {
                    state.settings.background_image_path.clear();
                }
            });

            let background_path = state.settings.background_image_path.trim().to_owned();
            let has_background = !background_path.is_empty()
                && std::path::Path::new(&background_path).is_file();
            if has_background {
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(10.0);

                // Blur slider
                state.settings.background_blur = state.settings.background_blur.clamp(0.0, 24.0);
                ui.horizontal(|row| {
                    row.label(
                        egui::RichText::new(if russian {
                            "Размытие (блюр)"
                        } else {
                            "Blur"
                        })
                        .strong(),
                    );
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                        row.label(
                            egui::RichText::new(format!("{:.0} px", state.settings.background_blur))
                                .strong()
                                .color(theme::accent()),
                        );
                    });
                });
                draw_visible_float_slider(
                    ui,
                    &mut state.settings.background_blur,
                    0.0,
                    24.0,
                    "0",
                    "24",
                );

                ui.add_space(8.0);

                // Dimming slider
                state.settings.background_dim = state.settings.background_dim.clamp(0.0, 0.90);
                let mut dim_pct = state.settings.background_dim * 100.0;
                ui.horizontal(|row| {
                    row.label(
                        egui::RichText::new(if russian {
                            "Затемнение"
                        } else {
                            "Dimming"
                        })
                        .strong(),
                    );
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                        row.label(
                            egui::RichText::new(format!("{dim_pct:.0}%"))
                                .strong()
                                .color(theme::accent()),
                        );
                    });
                });
                if draw_visible_float_slider(ui, &mut dim_pct, 0.0, 90.0, "0%", "90%") {
                    state.settings.background_dim = (dim_pct / 100.0).clamp(0.0, 0.90);
                }
            }
        },
    );
}

fn draw_launcher_tab(ui: &mut egui::Ui, state: &mut State, core: &Core, russian: bool) {
    // 1. Performance & Downloads
    section(
        ui,
        if russian {
            "Производительность и загрузки"
        } else {
            "Performance & Downloads"
        },
        if russian {
            "Выделение ОЗУ по умолчанию и число параллельных загрузок."
        } else {
            "Default RAM allocation and parallel download concurrency."
        },
        |ui| {
            let max_memory = crate::screens::editor::max_instance_memory_mb();
            state.settings.default_memory_mb =
                state.settings.default_memory_mb.clamp(1024, max_memory);
            ui.horizontal(|row| {
                row.label(
                    egui::RichText::new(if russian {
                        "ОЗУ по умолчанию"
                    } else {
                        "Default RAM"
                    })
                    .strong(),
                );
                row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                    row.label(
                        egui::RichText::new(format!(
                            "{} MB  ({:.1} GB)",
                            state.settings.default_memory_mb,
                            state.settings.default_memory_mb as f32 / 1024.0
                        ))
                        .strong()
                        .color(theme::accent()),
                    );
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
                .size(11.5),
            );

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(10.0);

            state.settings.concurrency = state.settings.concurrency.clamp(4, 64);
            ui.horizontal(|row| {
                row.label(
                    egui::RichText::new(if russian {
                        "Параллельные загрузки"
                    } else {
                        "Parallel downloads"
                    })
                    .strong(),
                );
                row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                    row.label(
                        egui::RichText::new(if russian {
                            format!("{} потоков", state.settings.concurrency)
                        } else {
                            format!("{} files", state.settings.concurrency)
                        })
                        .strong()
                        .color(theme::accent()),
                    );
                });
            });
            draw_visible_concurrency_slider(ui, &mut state.settings.concurrency);
            ui.label(
                egui::RichText::new(if russian {
                    "Количество файлов, скачиваемых одновременно (4–64)."
                } else {
                    "Number of files downloaded simultaneously (4–64)."
                })
                .weak()
                .size(11.5),
            );
        },
    );

    // 2. Java runtime selection & custom Java installer
    section(
        ui,
        "Java",
        if russian {
            "Выбор установленной Java, загрузка кастомного рантайма, GC и раннера (по умолчанию для новых инстанций)."
        } else {
            "Select Java, download custom runtimes, GC and wrapper (defaults for new instances)."
        },
        |ui| {
            let system_javas = crate::screens::editor::detected_java();
            let managed_javas = core.installed_java_runtimes();

            ui.label(
                egui::RichText::new(if russian {
                    "Java по умолчанию"
                } else {
                    "Default Java"
                })
                .strong()
                .size(13.5),
            );
            ui.add_space(2.0);
            let selected_label = if state.settings.default_java_path.trim().is_empty() {
                if russian {
                    "Автоматически (управляется Blaze)".to_owned()
                } else {
                    "Automatic (Blaze managed)".to_owned()
                }
            } else if let Some((comp, _)) = managed_javas
                .iter()
                .find(|(_, p)| p.display().to_string() == state.settings.default_java_path)
            {
                stl_core::format_java_runtime_name(comp)
            } else {
                state.settings.default_java_path.clone()
            };

            egui::ComboBox::from_id_salt("launcher-settings-default-java")
                .selected_text(selected_label)
                .width(ui.available_width().max(220.0))
                .truncate()
                .show_ui(ui, |menu| {
                    if menu
                        .selectable_label(
                            state.settings.default_java_path.trim().is_empty(),
                            if russian {
                                "Автоматически (управляется Blaze)"
                            } else {
                                "Automatic (Blaze managed)"
                            },
                        )
                        .clicked()
                    {
                        state.settings.default_java_path.clear();
                    }
                    if !managed_javas.is_empty() {
                        menu.separator();
                        menu.label(
                            egui::RichText::new(if russian {
                                "Скачанные рантаймы"
                            } else {
                                "Downloaded runtimes"
                            })
                            .weak()
                            .small(),
                        );
                        for (component, path) in &managed_javas {
                            let path_str = path.display().to_string();
                            let selected = state.settings.default_java_path == path_str;
                            if menu
                                .selectable_label(
                                    selected,
                                    stl_core::format_java_runtime_name(component),
                                )
                                .on_hover_text(&path_str)
                                .clicked()
                            {
                                state.settings.default_java_path = path_str;
                            }
                        }
                    }
                    if !system_javas.is_empty() {
                        menu.separator();
                        menu.label(
                            egui::RichText::new(if russian {
                                "Системная Java"
                            } else {
                                "System Java"
                            })
                            .weak()
                            .small(),
                        );
                        for path in system_javas {
                            let path_str = path.display().to_string();
                            let selected = state.settings.default_java_path == path_str;
                            if ui::selectable_truncated(menu, selected, path_str.clone()).clicked() {
                                state.settings.default_java_path = path_str;
                            }
                        }
                    }
                });

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(10.0);

            ui.label(
                egui::RichText::new(if russian {
                    "Скачать кастомную Java"
                } else {
                    "Download custom Java"
                })
                .strong()
                .size(13.5),
            );
            ui.add_space(6.0);

            setting_row(
                ui,
                if russian { "Версия Java" } else { "Java version" },
                if russian {
                    "Выберите мажорную версию рантайма."
                } else {
                    "Choose the major runtime version."
                },
                |row| {
                    egui::ComboBox::from_id_salt("launcher-java-version")
                        .selected_text(format!("Java {}", state.settings.java_version))
                        .width(170.0)
                        .show_ui(row, |menu| {
                            for v in [8_u8, 11, 17, 21, 25] {
                                menu.selectable_value(
                                    &mut state.settings.java_version,
                                    v,
                                    format!("Java {v}"),
                                );
                            }
                        });
                },
            );

            ui.add_space(4.0);

            setting_row(
                ui,
                if russian { "Сборщик Java" } else { "Java distribution" },
                if russian {
                    "Поставщик сборок (Temurin, Zulu, Liberica, Mojang)."
                } else {
                    "Runtime vendor (Temurin, Zulu, Liberica, Mojang)."
                },
                |row| {
                    let dist_label = match state.settings.java_distribution.as_str() {
                        "temurin" => "Adoptium Temurin",
                        "zulu" => "Azul Zulu",
                        "liberica" => "BellSoft Liberica",
                        "graalvm" => "GraalVM CE",
                        _ => "Mojang Runtime",
                    };
                    egui::ComboBox::from_id_salt("launcher-java-dist")
                        .selected_text(dist_label)
                        .width(170.0)
                        .show_ui(row, |menu| {
                            menu.selectable_value(
                                &mut state.settings.java_distribution,
                                "mojang".into(),
                                "Mojang Runtime",
                            );
                            menu.selectable_value(
                                &mut state.settings.java_distribution,
                                "temurin".into(),
                                "Adoptium Temurin",
                            );
                            menu.selectable_value(
                                &mut state.settings.java_distribution,
                                "zulu".into(),
                                "Azul Zulu",
                            );
                            menu.selectable_value(
                                &mut state.settings.java_distribution,
                                "liberica".into(),
                                "BellSoft Liberica",
                            );
                            menu.selectable_value(
                                &mut state.settings.java_distribution,
                                "graalvm".into(),
                                "GraalVM CE",
                            );
                        });
                },
            );

            if state.settings.java_distribution == "graalvm" {
                state.settings.java_vm = "graalvm".into();
                if !matches!(state.settings.java_version, 17 | 21 | 25) {
                    state.settings.java_version = 21;
                }
            } else if state.settings.java_distribution == "temurin" {
                if state.settings.java_vm == "graalvm" {
                    state.settings.java_vm = "hotspot".into();
                }
            } else {
                state.settings.java_vm = "hotspot".into();
            }

            ui.add_space(4.0);

            setting_row(
                ui,
                if russian { "Виртуальная машина" } else { "Virtual Machine" },
                if russian {
                    "OpenJ9 доступен для Temurin, GraalVM — для GraalVM CE (Java 17/21/25)."
                } else {
                    "OpenJ9 is available with Temurin, GraalVM with GraalVM CE (Java 17/21/25)."
                },
                |row| {
                    let vm_label = match state.settings.java_vm.as_str() {
                        "openj9" => "OpenJ9",
                        "graalvm" => "GraalVM",
                        _ => "HotSpot",
                    };
                    let openj9_allowed = state.settings.java_distribution == "temurin";
                    let graal_allowed = state.settings.java_distribution == "graalvm";
                    egui::ComboBox::from_id_salt("launcher-java-vm")
                        .selected_text(vm_label)
                        .width(170.0)
                        .show_ui(row, |menu| {
                            menu.add_enabled_ui(!graal_allowed, |m| {
                                m.selectable_value(
                                    &mut state.settings.java_vm,
                                    "hotspot".into(),
                                    "HotSpot",
                                );
                            });
                            menu.add_enabled_ui(openj9_allowed, |m| {
                                m.selectable_value(
                                    &mut state.settings.java_vm,
                                    "openj9".into(),
                                    "OpenJ9",
                                );
                            });
                            menu.add_enabled_ui(graal_allowed, |m| {
                                m.selectable_value(
                                    &mut state.settings.java_vm,
                                    "graalvm".into(),
                                    "GraalVM",
                                );
                            });
                        });
                },
            );

            ui.add_space(4.0);

            let effective_java_ver = if !state.settings.default_java_path.trim().is_empty() {
                stl_core::infer_java_major_from_path(std::path::Path::new(
                    state.settings.default_java_path.trim(),
                ))
                .unwrap_or(state.settings.java_version)
            } else {
                state.settings.java_version
            };
            let current_gc_check = stl_core::check_gc_compatibility(
                &state.settings.default_gc,
                effective_java_ver,
                &state.settings.java_vm,
            );
            setting_row(
                ui,
                if russian {
                    "Сборщик мусора (GC)"
                } else {
                    "Garbage Collector (GC)"
                },
                if russian {
                    "По умолчанию для всех новых инстанций (с проверкой Java)."
                } else {
                    "Default for new instances (checked against Java version)."
                },
                |row| {
                    let selected_gc_label = stl_core::GC_OPTIONS
                        .iter()
                        .find(|(id, _, _)| *id == state.settings.default_gc)
                        .map(|(_, en, ru)| if russian { *ru } else { *en })
                        .unwrap_or(if russian {
                            "Автоматически (по умолчанию)"
                        } else {
                            "Automatic (JVM default)"
                        });
                    egui::ComboBox::from_id_salt("launcher-default-gc")
                        .selected_text(selected_gc_label)
                        .width(230.0)
                        .show_ui(row, |menu| {
                            for (id, en, ru) in stl_core::GC_OPTIONS {
                                let compat = stl_core::check_gc_compatibility(
                                    id,
                                    effective_java_ver,
                                    &state.settings.java_vm,
                                );
                                let label = if russian { *ru } else { *en };
                                if let Err(reason) = compat {
                                    menu.add_enabled_ui(false, |m| {
                                        let _ = m
                                            .selectable_label(false, label)
                                            .on_disabled_hover_text(reason);
                                    });
                                } else {
                                    menu.selectable_value(
                                        &mut state.settings.default_gc,
                                        (*id).to_owned(),
                                        label,
                                    );
                                }
                            }
                        });
                },
            );
            if let Err(reason) = current_gc_check {
                ui.label(
                    egui::RichText::new(if russian {
                        format!("⚠ Несовместимо с Java {effective_java_ver} ({}): {reason}", state.settings.java_vm)
                    } else {
                        format!("⚠ Incompatible with Java {effective_java_ver} ({}): {reason}", state.settings.java_vm)
                    })
                    .color(theme::WARNING)
                    .size(11.5),
                );
            }

            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(if russian {
                    "Раннер (Wrapper) по умолчанию"
                } else {
                    "Default wrapper / runner"
                })
                .strong()
                .size(13.0),
            );
            ui.add(
                egui::TextEdit::singleline(&mut state.settings.default_wrapper_command).align(egui::Align2::LEFT_CENTER)
                    .hint_text("gamemoderun / mangohud / prime-run")
                    .desired_width(f32::INFINITY),
            );
            ui.label(
                egui::RichText::new(if russian {
                    "Команда перед запуском Java (применяется по умолчанию ко всем новым инстанциям)."
                } else {
                    "Command prepended before Java (inherited by instances without an override)."
                })
                .weak()
                .size(11.0),
            );

            ui.add_space(8.0);
            ui.horizontal(|row| {
                if row
                    .add(theme::primary(if russian {
                        "Скачать и выбрать"
                    } else {
                        "Download & select"
                    }))
                    .clicked()
                {
                    core.send(Command::InstallCustomJava {
                        distribution: state.settings.java_distribution.clone(),
                        version: state.settings.java_version,
                        vm: state.settings.java_vm.clone(),
                    });
                }
                row.label(
                    egui::RichText::new(if russian {
                        format!("Установлено Blaze: {}", managed_javas.len())
                    } else {
                        format!("Blaze runtimes: {}", managed_javas.len())
                    })
                    .weak()
                    .size(12.0),
                );
            });

            ui.add_space(6.0);
            if !managed_javas.is_empty() {
                let mut delete_component: Option<String> = None;
                for (component, path) in &managed_javas {
                    let pretty = stl_core::format_java_runtime_name(component);
                    let path_str = path.display().to_string();
                    egui::Frame::new()
                        .fill(theme::BG)
                        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |chip| {
                            let chip_width = chip.available_width();
                            let info_width = (chip_width - 26.0 - 12.0).max(120.0);
                            chip.horizontal(|row| {
                                row.spacing_mut().item_spacing.x = 12.0;
                                row.vertical(|info| {
                                    info.set_max_width(info_width);
                                    info.spacing_mut().item_spacing.y = 1.0;
                                    info.label(egui::RichText::new(&pretty).strong().size(12.5));
                                    ui::truncated_label(
                                        info,
                                        &path_str,
                                        10.5,
                                        false,
                                        Some(theme::TEXT_MUTED),
                                        info_width,
                                    );
                                });
                                row.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |right| {
                                        if right
                                            .add(
                                                theme::danger_soft(
                                                    egui::RichText::new("✕")
                                                        .color(theme::ERROR)
                                                        .size(12.5),
                                                )
                                                .corner_radius(egui::CornerRadius::same(12))
                                                .min_size(egui::vec2(26.0, 26.0)),
                                            )
                                            .on_hover_text(if russian {
                                                "Удалить этот рантайм Java"
                                            } else {
                                                "Delete this Java runtime"
                                            })
                                            .clicked()
                                        {
                                            delete_component = Some(component.clone());
                                        }
                                    },
                                );
                            });
                        });
                }
                if let Some(comp) = delete_component {
                    let deleted_dir = core.java_directory().join(&comp);
                    match core.delete_java_runtime(&comp) {
                        Ok(()) => {
                            let current = state.settings.default_java_path.trim();
                            if !current.is_empty()
                                && std::path::Path::new(current).starts_with(&deleted_dir)
                            {
                                state.settings.default_java_path.clear();
                            }
                            state.push_notice(crate::state::Notice::info(if russian {
                                format!("Удалена Java: {}", stl_core::format_java_runtime_name(&comp))
                            } else {
                                format!("Removed Java: {}", stl_core::format_java_runtime_name(&comp))
                            }));
                        }
                        Err(err) => {
                            state.push_notice(crate::state::Notice::error(format!(
                                "Failed to remove Java: {err:#}"
                            )));
                        }
                    }
                }
                ui.add_space(4.0);
            }
            path_chip(ui, &core.java_directory().display().to_string());
        },
    );

    // 3. Storage
    section(
        ui,
        if russian { "Хранилище" } else { "Storage" },
        if russian {
            "Расположение всех инстанций."
        } else {
            "Location of all Minecraft instances."
        },
        |ui| {
            let current_path = if state.settings.instances_directory.trim().is_empty() {
                core.instances_directory().display().to_string()
            } else {
                state.settings.instances_directory.clone()
            };
            path_chip(ui, &current_path);
            ui.add_space(4.0);
            ui.horizontal(|row| {
                if row
                    .button(if russian { "Обзор…" } else { "Browse…" })
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new().pick_folder()
                {
                    state.settings.instances_directory = path.display().to_string();
                }
                if row
                    .button(if russian {
                        "Открыть папку"
                    } else {
                        "Open folder"
                    })
                    .clicked()
                {
                    let target = std::path::PathBuf::from(&current_path);
                    crate::screens::instances::open_instance_folder(&target);
                }
            });
            ui.label(
                egui::RichText::new(if russian {
                    "При смене папки существующие инстанции безопасно копируются."
                } else {
                    "Existing instances are safely copied when changing the folder."
                })
                .weak()
                .size(11.5),
            );
        },
    );
}

fn tab_button(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let text_color = if active {
        theme::accent()
    } else {
        theme::TEXT_MUTED
    };
    ui.add(
        theme::tonal(
            egui::RichText::new(label).color(text_color).strong().size(13.0),
            active,
            theme::SURFACE,
            theme::accent(),
        )
        .corner_radius(egui::CornerRadius::same(8))
        .min_size(egui::vec2(110.0, 34.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn github_button(ui: &mut egui::Ui) -> egui::Response {
    let size = egui::vec2(96.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let bg = if response.hovered() {
        theme::SURFACE_HI
    } else {
        theme::BG
    };
    let border = if response.hovered() {
        theme::accent().gamma_multiply(0.7)
    } else {
        theme::SURFACE_HI
    };
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(8), bg);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(8),
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    // Minimal vector GitHub mark (circle + ears + chin silhouette)
    let icon_center = egui::pos2(rect.left() + 18.0, rect.center().y);
    let fg = egui::Color32::WHITE;
    painter.circle_filled(icon_center, 7.5, fg);
    let head = egui::pos2(icon_center.x, icon_center.y - 0.5);
    painter.circle_filled(head, 4.4, bg);
    // Cat ears
    let left_ear = vec![
        egui::pos2(head.x - 4.0, head.y - 1.5),
        egui::pos2(head.x - 3.3, head.y - 5.2),
        egui::pos2(head.x - 1.0, head.y - 3.4),
    ];
    let right_ear = vec![
        egui::pos2(head.x + 4.0, head.y - 1.5),
        egui::pos2(head.x + 3.3, head.y - 5.2),
        egui::pos2(head.x + 1.0, head.y - 3.4),
    ];
    painter.add(egui::Shape::convex_polygon(left_ear, bg, egui::Stroke::NONE));
    painter.add(egui::Shape::convex_polygon(right_ear, bg, egui::Stroke::NONE));
    // Shoulders/body cutout
    painter.rect_filled(
        egui::Rect::from_center_size(
            egui::pos2(icon_center.x, icon_center.y + 4.8),
            egui::vec2(3.8, 5.5),
        ),
        egui::CornerRadius::same(1),
        bg,
    );

    painter.text(
        egui::pos2(rect.left() + 33.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "GitHub",
        egui::FontId::proportional(12.5),
        fg,
    );

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(GITHUB_REPO_URL)
}

fn setting_row(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    right_contents: impl FnOnce(&mut egui::Ui),
) {
    let row_width = ui.available_width();
    let left_width = (row_width - 272.0).max(150.0);
    ui.horizontal(|row| {
        row.vertical(|left| {
            left.set_max_width(left_width);
            left.spacing_mut().item_spacing.y = 2.0;
            left.label(egui::RichText::new(title).strong().size(13.5));
            left.label(egui::RichText::new(description).weak().size(11.5));
        });
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |right| {
            right_contents(right);
        });
    });
}

fn segmented_pill(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let text_color = if active {
        theme::accent()
    } else {
        theme::TEXT_MUTED
    };
    ui.add(
        theme::tonal(
            egui::RichText::new(label).color(text_color).strong().size(12.5),
            active,
            theme::BG,
            theme::accent(),
        )
        .corner_radius(egui::CornerRadius::same(8))
        .min_size(egui::vec2(72.0, 30.0)),
    )
}

fn path_chip(ui: &mut egui::Ui, path: &str) {
    egui::Frame::new()
        .fill(theme::BG)
        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |chip| {
            chip.set_min_width(chip.available_width());
            chip.add(egui::Label::new(egui::RichText::new(path).monospace().size(11.5)).wrap());
        });
}

fn settings_toggle_switch(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let size = egui::vec2(44.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let t = theme::anim_bool(ui.ctx(), response.id, enabled, 0.14);
    let off_fill = egui::Color32::from_rgb(56, 62, 74);
    let on_fill = theme::accent();
    let fill = egui::Color32::from_rgb(
        (off_fill.r() as f32 + (on_fill.r() as f32 - off_fill.r() as f32) * t) as u8,
        (off_fill.g() as f32 + (on_fill.g() as f32 - off_fill.g() as f32) * t) as u8,
        (off_fill.b() as f32 + (on_fill.b() as f32 - off_fill.b() as f32) * t) as u8,
    );
    let fill = if response.hovered() {
        theme::darken(fill, 0.88)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, egui::CornerRadius::same(12), fill);
    let knob_x = rect.left() + 12.0 + (rect.width() - 24.0) * t;
    ui.painter().circle_filled(
        egui::pos2(knob_x, rect.center().y),
        9.0,
        egui::Color32::WHITE,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn draw_visible_float_slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    min: f32,
    max: f32,
    left_label: &str,
    right_label: &str,
) -> bool {
    *value = value.clamp(min, max);
    let desired = egui::vec2(ui.available_width().max(220.0), 46.0);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let track_left = rect.left() + 14.0;
    let track_right = rect.right() - 14.0;
    let track_width = (track_right - track_left).max(1.0);
    let center_y = rect.top() + 16.0;

    let mut changed = false;
    if (response.clicked() || response.dragged()) && max > min {
        if let Some(pointer) = response.interact_pointer_pos() {
            let ratio = ((pointer.x - track_left) / track_width).clamp(0.0, 1.0);
            let raw = min + ratio * (max - min);
            let next = ((raw * 2.0).round() / 2.0).clamp(min, max);
            if (next - *value).abs() > 0.01 {
                *value = next;
                changed = true;
                ui.ctx().request_repaint();
            }
        }
    }

    let ratio = if max > min {
        ((*value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let knob_x = track_left + ratio * track_width;
    let track_rect = egui::Rect::from_min_max(
        egui::pos2(track_left, center_y - 5.0),
        egui::pos2(track_right, center_y + 5.0),
    );
    painter.rect_filled(
        track_rect,
        egui::CornerRadius::same(6),
        egui::Color32::from_rgb(56, 62, 74),
    );
    let filled_rect = egui::Rect::from_min_max(
        egui::pos2(track_left, center_y - 5.0),
        egui::pos2(knob_x.max(track_left + 2.0), center_y + 5.0),
    );
    painter.rect_filled(filled_rect, egui::CornerRadius::same(6), theme::accent());

    let knob = egui::pos2(knob_x, center_y);
    painter.circle_filled(knob, 11.0, theme::BG);
    painter.circle_filled(knob, 9.0, egui::Color32::from_rgb(248, 250, 252));
    painter.circle_stroke(knob, 9.0, egui::Stroke::new(2.5, theme::accent()));
    painter.circle_filled(knob, 3.5, theme::accent());

    let label_y = rect.bottom() - 2.0;
    painter.text(
        egui::pos2(track_left, label_y),
        egui::Align2::LEFT_BOTTOM,
        left_label,
        egui::FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );
    painter.text(
        egui::pos2(track_right, label_y),
        egui::Align2::RIGHT_BOTTOM,
        right_label,
        egui::FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );

    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    changed
}

fn draw_visible_concurrency_slider(ui: &mut egui::Ui, value: &mut usize) {
    const MIN_VAL: usize = 4;
    const MAX_VAL: usize = 64;
    *value = (*value).clamp(MIN_VAL, MAX_VAL);

    let desired = egui::vec2(ui.available_width().max(220.0), 50.0);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let track_left = rect.left() + 14.0;
    let track_right = rect.right() - 14.0;
    let track_width = (track_right - track_left).max(1.0);
    let center_y = rect.top() + 18.0;

    if response.clicked() || response.dragged() {
        if let Some(pointer) = response.interact_pointer_pos() {
            let ratio = ((pointer.x - track_left) / track_width).clamp(0.0, 1.0);
            let raw = MIN_VAL as f32 + ratio * (MAX_VAL - MIN_VAL) as f32;
            *value = raw.round().clamp(MIN_VAL as f32, MAX_VAL as f32) as usize;
        }
    }

    let ratio = ((*value - MIN_VAL) as f32 / (MAX_VAL - MIN_VAL) as f32).clamp(0.0, 1.0);
    let knob_x = track_left + ratio * track_width;
    let track_rect = egui::Rect::from_min_max(
        egui::pos2(track_left, center_y - 5.0),
        egui::pos2(track_right, center_y + 5.0),
    );
    painter.rect_filled(
        track_rect,
        egui::CornerRadius::same(6),
        egui::Color32::from_rgb(56, 62, 74),
    );
    let filled_rect = egui::Rect::from_min_max(
        egui::pos2(track_left, center_y - 5.0),
        egui::pos2(knob_x.max(track_left + 2.0), center_y + 5.0),
    );
    painter.rect_filled(filled_rect, egui::CornerRadius::same(6), theme::accent());

    let knob = egui::pos2(knob_x, center_y);
    painter.circle_filled(knob, 12.0, theme::BG);
    painter.circle_filled(knob, 10.0, egui::Color32::from_rgb(248, 250, 252));
    painter.circle_stroke(knob, 10.0, egui::Stroke::new(2.5, theme::accent()));
    painter.circle_filled(knob, 4.0, theme::accent());

    let label_y = rect.bottom() - 2.0;
    painter.text(
        egui::pos2(track_left, label_y),
        egui::Align2::LEFT_BOTTOM,
        "4",
        egui::FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );
    painter.text(
        egui::pos2(track_right, label_y),
        egui::Align2::RIGHT_BOTTOM,
        "64",
        egui::FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );

    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    response.on_hover_text(format!("{}", *value));
}

fn draw_visible_memory_slider(ui: &mut egui::Ui, value_mb: &mut u32, max_memory_mb: u32) {
    const MIN_MB: u32 = 1024;
    const STEP_MB: u32 = 1024;
    let maximum = max_memory_mb.max(MIN_MB);
    let max_steps = maximum.saturating_sub(MIN_MB) / STEP_MB;
    let max_aligned = MIN_MB + max_steps * STEP_MB;
    *value_mb = (*value_mb).clamp(MIN_MB, max_aligned);

    let desired = egui::vec2(ui.available_width().max(220.0), 54.0);
    let (rect, response) = ui.allocate_exact_size(desired, egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let track_left = rect.left() + 14.0;
    let track_right = rect.right() - 14.0;
    let track_width = (track_right - track_left).max(1.0);
    let center_y = rect.top() + 20.0;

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
        egui::pos2(track_left, center_y - 5.0),
        egui::pos2(track_right, center_y + 5.0),
    );
    painter.rect_filled(
        track_rect,
        egui::CornerRadius::same(6),
        egui::Color32::from_rgb(56, 62, 74),
    );
    let filled_rect = egui::Rect::from_min_max(
        egui::pos2(track_left, center_y - 5.0),
        egui::pos2(knob_x.max(track_left + 2.0), center_y + 5.0),
    );
    painter.rect_filled(filled_rect, egui::CornerRadius::same(6), theme::accent());

    if max_steps > 0 && max_steps <= 24 {
        for step in 0..=max_steps {
            let x = track_left + track_width * step as f32 / max_steps as f32;
            painter.line_segment(
                [egui::pos2(x, center_y - 8.0), egui::pos2(x, center_y + 8.0)],
                egui::Stroke::new(1.0, egui::Color32::from_white_alpha(80)),
            );
        }
    }

    let knob = egui::pos2(knob_x, center_y);
    painter.circle_filled(knob, 12.0, theme::BG);
    painter.circle_filled(knob, 10.0, egui::Color32::from_rgb(248, 250, 252));
    painter.circle_stroke(knob, 10.0, egui::Stroke::new(2.5, theme::accent()));
    painter.circle_filled(knob, 4.0, theme::accent());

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

fn section<R>(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(egui::RichText::new(title).strong().size(15.0));
            ui.label(egui::RichText::new(subtitle).weak().size(11.5));
            ui.add_space(10.0);
            add_contents(ui)
        })
        .inner
}
