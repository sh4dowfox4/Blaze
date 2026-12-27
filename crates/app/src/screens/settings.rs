use eframe::egui;
use stl_core::{Command, Core};

use crate::state::{Account, Screen, State};
use crate::theme;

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
        760.0_f32.min((screen.width() - 32.0).max(460.0)),
        690.0_f32.min((screen.height() - 32.0).max(380.0)),
    );
    let inner = egui::vec2((size.x - 40.0).max(280.0), (size.y - 40.0).max(240.0));
    let mut close = false;
    let mut save = false;
    let mut open_sign_in = false;
    let mut sign_out = false;
    let russian = state.settings.language == "ru";

    let modal = egui::Modal::new(egui::Id::unique("launcher-settings-modal"))
        .backdrop_color(egui::Color32::from_black_alpha(190))
        .frame(
            egui::Frame::new()
                .fill(theme::BG)
                .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                .corner_radius(egui::CornerRadius::same(16))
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
                            "Аккаунт, внешний вид, производительность и пути лаунчера."
                        } else {
                            "Account, appearance, performance and launcher paths."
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
            ui.separator();
            ui.add_space(8.0);

            let footer_height = 50.0;
            let scroll_height = (ui.available_height() - footer_height).max(160.0);
            egui::ScrollArea::vertical()
                .id_salt("launcher-settings-scroll")
                .max_height(scroll_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;

                    // 1. Profile / Microsoft Account
                    section(
                        ui,
                        if russian { "Профиль" } else { "Profile" },
                        if russian {
                            "Аккаунт Microsoft для запуска лицензионного Minecraft."
                        } else {
                            "Microsoft account used to launch Minecraft: Java Edition."
                        },
                        |ui| {
                            ui.horizontal(|row| {
                                row.spacing_mut().item_spacing.x = 14.0;
                                crate::app::profile_avatar(row, skin, 48.0);
                                row.vertical(|info| {
                                    info.spacing_mut().item_spacing.y = 3.0;
                                    match &state.account {
                                        Account::SignedIn { name, uuid } => {
                                            info.label(
                                                egui::RichText::new(name).strong().size(16.0),
                                            );
                                            let short_uuid: String =
                                                uuid.chars().take(8).collect();
                                            info.label(
                                                egui::RichText::new(if russian {
                                                    format!("Вход выполнен · ID {short_uuid}…")
                                                } else {
                                                    format!("Signed in · ID {short_uuid}…")
                                                })
                                                .size(12.0)
                                                .color(theme::accent()),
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
                                                    "Ожидание входа…"
                                                } else {
                                                    "Waiting for sign-in…"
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
                                                    "Войдите через Microsoft, чтобы запускать игру."
                                                } else {
                                                    "Sign in with Microsoft to launch the game."
                                                })
                                                .weak()
                                                .size(12.0),
                                            );
                                        }
                                    }
                                });

                                row.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |actions| {
                                        match &state.account {
                                            Account::SignedIn { .. } => {
                                                let sign_out_btn = egui::Button::new(
                                                    egui::RichText::new(if russian {
                                                        "Выйти"
                                                    } else {
                                                        "Sign out"
                                                    })
                                                    .color(theme::ERROR),
                                                )
                                                .fill(theme::ERROR.gamma_multiply(0.12))
                                                .stroke(egui::Stroke::new(
                                                    1.0,
                                                    theme::ERROR.gamma_multiply(0.35),
                                                ))
                                                .corner_radius(egui::CornerRadius::same(8));
                                                if actions.add(sign_out_btn).clicked() {
                                                    sign_out = true;
                                                }
                                            }
                                            Account::Checking => {}
                                            Account::SignedOut
                                            | Account::Requesting
                                            | Account::Waiting { .. } => {
                                                if actions
                                                    .add(theme::primary(if russian {
                                                        "Войти"
                                                    } else {
                                                        "Sign in"
                                                    }))
                                                    .clicked()
                                                {
                                                    open_sign_in = true;
                                                }
                                            }
                                        }
                                    },
                                );
                            });
                        },
                    );

                    // 2. Appearance
                    section(
                        ui,
                        if russian { "Внешний вид" } else { "Appearance" },
                        if russian {
                            "Язык, отображение карточек на главной и цвет акцента."
                        } else {
                            "Language, Home layout and accent color."
                        },
                        |ui| {
                            setting_row(
                                ui,
                                if russian { "Язык интерфейса" } else { "Interface language" },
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
                                            menu.selectable_value(
                                                &mut state.settings.language,
                                                "en".into(),
                                                "English",
                                            );
                                            menu.selectable_value(
                                                &mut state.settings.language,
                                                "ru".into(),
                                                "Русский",
                                            );
                                        });
                                },
                            );

                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(6.0);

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
                                if russian { "Плавные анимации" } else { "Smooth animations" },
                                if russian {
                                    "Отключите для экономии ресурсов на слабых устройствах."
                                } else {
                                    "Disable for maximum speed on low-end devices."
                                },
                                |row| {
                                    let toggle = settings_toggle_switch(
                                        row,
                                        state.settings.animations_enabled,
                                    );
                                    if toggle.clicked() {
                                        state.settings.animations_enabled =
                                            !state.settings.animations_enabled;
                                        theme::set_animations_enabled(
                                            state.settings.animations_enabled,
                                        );
                                    }
                                },
                            );

                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(6.0);

                            setting_row(
                                ui,
                                if russian { "Цвет акцента" } else { "Accent color" },
                                if russian {
                                    "Выберите пресет или свой оттенок."
                                } else {
                                    "Pick a preset swatch or a custom color."
                                },
                                |row| {
                                    let [r, g, b] = state.settings.accent_color;
                                    let mut color = egui::Color32::from_rgb(r, g, b);
                                    if row.color_edit_button_srgba(&mut color).changed() {
                                        state.settings.accent_color =
                                            [color.r(), color.g(), color.b()];
                                        theme::set_accent_rgb(state.settings.accent_color);
                                    }
                                    row.add_space(4.0);
                                    for (name, rgb) in ACCENT_PRESETS.iter().rev() {
                                        let swatch_color =
                                            egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                                        let selected = state.settings.accent_color == *rgb;
                                        let (rect, response) = row.allocate_exact_size(
                                            egui::vec2(24.0, 24.0),
                                            egui::Sense::click(),
                                        );
                                        row.painter().circle_filled(
                                            rect.center(),
                                            10.0,
                                            swatch_color,
                                        );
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
                                                egui::Stroke::new(
                                                    1.5,
                                                    swatch_color.gamma_multiply(0.8),
                                                ),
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

                    // 3. Performance & Downloads
                    section(
                        ui,
                        if russian {
                            "Производительность и загрузки"
                        } else {
                            "Performance & Downloads"
                        },
                        if russian {
                            "Значения памяти для новых инстанций и скорость скачивания файлов."
                        } else {
                            "Default RAM for new instances and parallel file transfer limit."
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
                                row.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |row| {
                                        row.label(
                                            egui::RichText::new(format!(
                                                "{} MB  ({:.1} GB)",
                                                state.settings.default_memory_mb,
                                                state.settings.default_memory_mb as f32 / 1024.0
                                            ))
                                            .strong()
                                            .color(theme::accent()),
                                        );
                                    },
                                );
                            });
                            draw_visible_memory_slider(
                                ui,
                                &mut state.settings.default_memory_mb,
                                max_memory,
                            );
                            ui.label(
                                egui::RichText::new(if russian {
                                    format!(
                                        "Максимум: {max_memory} MB · 2 GB оставлено системе"
                                    )
                                } else {
                                    format!(
                                        "Maximum: {max_memory} MB · 2 GB reserved for the system"
                                    )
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
                                row.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |row| {
                                        row.label(
                                            egui::RichText::new(if russian {
                                                format!("{} потоков", state.settings.concurrency)
                                            } else {
                                                format!("{} files", state.settings.concurrency)
                                            })
                                            .strong()
                                            .color(theme::accent()),
                                        );
                                    },
                                );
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

                    // 4. Java & Storage
                    section(
                        ui,
                        if russian {
                            "Java и хранилище"
                        } else {
                            "Java & Storage"
                        },
                        if russian {
                            "Обнаруженные рантаймы Java и расположение всех инстанций."
                        } else {
                            "Detected Java runtimes and storage folder for your instances."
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
                            ui.label(
                                egui::RichText::new(if russian {
                                    "Если оставить автоматически, Blaze сам скачает нужную Java для каждой версии Minecraft."
                                } else {
                                    "When set to Automatic, Blaze downloads the right Java runtime for each Minecraft version."
                                })
                                .weak()
                                .size(11.5),
                            );
                            ui.add_space(4.0);

                            let selected_label = if state.settings.default_java_path.trim().is_empty() {
                                if russian {
                                    "Автоматически (управляется Blaze)".to_owned()
                                } else {
                                    "Automatic (Blaze managed)".to_owned()
                                }
                            } else if let Some((comp, _)) = managed_javas.iter().find(|(_, p)| {
                                p.display().to_string() == state.settings.default_java_path
                            }) {
                                format!("Blaze · {comp}")
                            } else {
                                state.settings.default_java_path.clone()
                            };

                            egui::ComboBox::from_id_salt("launcher-settings-default-java")
                                .selected_text(selected_label)
                                .width(ui.available_width().max(220.0))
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
                                            egui::RichText::new("Blaze Java")
                                                .weak()
                                                .small(),
                                        );
                                        for (component, path) in &managed_javas {
                                            let path_str = path.display().to_string();
                                            let selected =
                                                state.settings.default_java_path == path_str;
                                            if menu
                                                .selectable_label(
                                                    selected,
                                                    format!("Blaze · {component}"),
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
                                            let selected =
                                                state.settings.default_java_path == path_str;
                                            if menu
                                                .selectable_label(selected, &path_str)
                                                .clicked()
                                            {
                                                state.settings.default_java_path = path_str;
                                            }
                                        }
                                    }
                                });

                            ui.add_space(6.0);
                            ui.horizontal(|row| {
                                let has_java21 = managed_javas
                                    .iter()
                                    .any(|(comp, _)| comp == "java-runtime-delta");
                                if row
                                    .add(theme::primary(if has_java21 {
                                        if russian {
                                            "Перепроверить Java 21"
                                        } else {
                                            "Verify Java 21"
                                        }
                                    } else if russian {
                                        "Скачать Java 21"
                                    } else {
                                        "Download Java 21"
                                    }))
                                    .clicked()
                                {
                                    core.send(Command::InstallDefaultJava);
                                }
                                if system_javas.is_empty() && managed_javas.is_empty() {
                                    row.label(
                                        egui::RichText::new(if russian {
                                            "Java не найдена — нажмите для автоустановки."
                                        } else {
                                            "No Java found — click to auto-install."
                                        })
                                        .color(theme::WARNING)
                                        .size(12.0),
                                    );
                                } else {
                                    row.label(
                                        egui::RichText::new(if russian {
                                            format!(
                                                "Найдено: {} системн. · {} Blaze",
                                                system_javas.len(),
                                                managed_javas.len()
                                            )
                                        } else {
                                            format!(
                                                "Found: {} system · {} Blaze",
                                                system_javas.len(),
                                                managed_javas.len()
                                            )
                                        })
                                        .weak()
                                        .size(12.0),
                                    );
                                }
                            });

                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(if russian {
                                    "Каталог встроенной Java Blaze"
                                } else {
                                    "Blaze managed Java folder"
                                })
                                .weak()
                                .size(12.0),
                            );
                            path_chip(ui, &core.java_directory().display().to_string());

                            ui.add_space(10.0);
                            ui.separator();
                            ui.add_space(10.0);

                            ui.label(
                                egui::RichText::new(if russian {
                                    "Папка инстанций"
                                } else {
                                    "Instances directory"
                                })
                                .strong()
                                .size(13.0),
                            );
                            let current_path = if state.settings.instances_directory.trim().is_empty()
                            {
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
                                    state.settings.instances_directory =
                                        path.display().to_string();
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

                    // 5. About
                    section(
                        ui,
                        if russian { "О лаунчере" } else { "About" },
                        if russian {
                            "Информация о текущей сборке и платформе."
                        } else {
                            "Current build and platform information."
                        },
                        |ui| {
                            ui.horizontal(|row| {
                                row.label(
                                    egui::RichText::new(format!(
                                        "Blaze v{}",
                                        env!("CARGO_PKG_VERSION")
                                    ))
                                    .strong()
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
                                row.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |right| {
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
                                                egui::Button::new(if russian {
                                                    "Проверка…"
                                                } else {
                                                    "Checking…"
                                                }),
                                            );
                                        } else if right
                                            .button(if russian {
                                                "Проверить обновления"
                                            } else {
                                                "Check for updates"
                                            })
                                            .clicked()
                                        {
                                            core.send(Command::CheckForUpdate { manual: true });
                                        }
                                    },
                                );
                            });
                        },
                    );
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

    if open_sign_in {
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

fn setting_row(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    right_contents: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|row| {
        row.vertical(|left| {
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
    let fill = if active {
        theme::accent().gamma_multiply(0.18)
    } else {
        theme::BG
    };
    let stroke = if active {
        theme::accent().gamma_multiply(0.65)
    } else {
        theme::SURFACE_HI
    };
    let text_color = if active {
        theme::accent()
    } else {
        theme::TEXT_MUTED
    };
    ui.add(
        egui::Button::new(egui::RichText::new(label).color(text_color).strong().size(12.5))
            .fill(fill)
            .stroke(egui::Stroke::new(1.0, stroke))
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
    ui.painter().rect_filled(rect, egui::CornerRadius::same(12), fill);
    let knob_x = rect.left() + 12.0 + (rect.width() - 24.0) * t;
    ui.painter().circle_filled(
        egui::pos2(knob_x, rect.center().y),
        9.0,
        egui::Color32::WHITE,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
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
