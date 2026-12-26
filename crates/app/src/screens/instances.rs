use eframe::egui::{self, Align, Layout, RichText};
use stl_core::{Command, Core, Instance, InstanceFile, JobKind, Loader, SeasonManifest};

use crate::screens::editor;
use crate::state::{Account, State};
use crate::theme;

enum Action {
    Edit(Instance),
    Play(String),
    #[cfg(feature = "test-launch")]
    PlayDemo(String),
    Repair(String),
    AskDelete(String),
    OpenFolder(String),
    RefreshFiles(String),
    ToggleFile(String, InstanceFile),
    DeleteFile(String, InstanceFile),
    SetFilesEnabled(String, Vec<InstanceFile>, bool),
    DeleteFiles(String, Vec<InstanceFile>),
    Logs(String),
    OpenDetails(String),
    InstallSeason(SeasonManifest),
    CancelJob,
}

/// Draw a fixed-size instance tile without relying on optional Unicode icon glyphs.
pub(super) fn instance_tile(ui: &mut egui::Ui, size: f32, instance: Option<&Instance>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    if let Some(path) = instance.and_then(|item| item.icon_path.as_ref()) {
        let texture_size = size.round().max(1.0) as u32;
        let id = egui::Id::unique(("instance-icon", path, texture_size));
        let cached = ui
            .ctx()
            .data_mut(|data| data.get_temp::<egui::TextureHandle>(id));
        let texture = cached.or_else(|| {
            let bytes = std::fs::read(path).ok()?;
            let decoded = image::load_from_memory(&bytes).ok()?.to_rgba8();
            let side = decoded.width().min(decoded.height());
            if side == 0 {
                return None;
            }

            let crop_x = (decoded.width() - side) / 2;
            let crop_y = (decoded.height() - side) / 2;
            let square = image::imageops::crop_imm(&decoded, crop_x, crop_y, side, side)
                .to_image();
            let mut icon = image::imageops::resize(
                &square,
                texture_size,
                texture_size,
                image::imageops::FilterType::Lanczos3,
            );
            round_image_corners(&mut icon);

            let image_size = [icon.width() as usize, icon.height() as usize];
            let color = egui::ColorImage::from_rgba_unmultiplied(image_size, icon.as_raw());
            let texture = ui.ctx().load_texture(
                format!("instance-icon:{}:{texture_size}", path.display()),
                color,
                egui::TextureOptions::LINEAR,
            );
            ui.ctx()
                .data_mut(|data| data.insert_temp(id, texture.clone()));
            Some(texture)
        });

        if let Some(texture) = texture {
            ui.painter().image(
                texture.id(),
                rect,
                egui::Rect::from_min_max(
                    egui::pos2(0.0, 0.0),
                    egui::pos2(1.0, 1.0),
                ),
                egui::Color32::WHITE,
            );
            ui.painter().rect_stroke(
                rect,
                egui::CornerRadius::same(10),
                egui::Stroke::new(1.0, theme::SURFACE_HI),
                egui::StrokeKind::Inside,
            );
            return response;
        }
    }
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(10),
        theme::SURFACE_HI,
    );
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(10),
        egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.45)),
        egui::StrokeKind::Inside,
    );
    // Isometric Minecraft-style cube made from vector lines. Avoid painter
    // text here: icon glyphs are not guaranteed to exist on the host OS.
    let c = rect.center();
    let s = size;
    let top = egui::pos2(c.x, c.y - s * 0.23);
    let left = egui::pos2(c.x - s * 0.25, c.y - s * 0.08);
    let right = egui::pos2(c.x + s * 0.25, c.y - s * 0.08);
    let middle = egui::pos2(c.x, c.y + s * 0.07);
    let bottom_left = egui::pos2(c.x - s * 0.25, c.y + s * 0.22);
    let bottom_right = egui::pos2(c.x + s * 0.25, c.y + s * 0.22);
    let bottom = egui::pos2(c.x, c.y + s * 0.37);
    let stroke = egui::Stroke::new((size * 0.035).clamp(1.4, 3.0), theme::accent());
    let painter = ui.painter();
    for (a, b) in [
        (top, left), (top, right), (left, middle), (right, middle),
        (left, bottom_left), (right, bottom_right),
        (bottom_left, bottom), (bottom_right, bottom), (middle, bottom),
        (middle, c),
    ] {
        painter.line_segment([a, b], stroke);
    }
    response
}

fn round_image_corners(image: &mut image::RgbaImage) {
    let width = image.width() as f32;
    let height = image.height() as f32;
    let radius = width.min(height) * 0.18;
    let radius_squared = radius * radius;

    for y in 0..image.height() {
        for x in 0..image.width() {
            let pixel_x = x as f32 + 0.5;
            let pixel_y = y as f32 + 0.5;
            let nearest_x = pixel_x.clamp(radius, width - radius);
            let nearest_y = pixel_y.clamp(radius, height - radius);
            let dx = pixel_x - nearest_x;
            let dy = pixel_y - nearest_y;

            if dx * dx + dy * dy > radius_squared {
                image.get_pixel_mut(x, y).0[3] = 0;
            }
        }
    }
}

fn toggle_switch(ui: &mut egui::Ui, enabled: bool) -> egui::Response {
    let size = egui::vec2(42.0, 24.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let fill = if enabled {
        theme::accent()
    } else {
        theme::SURFACE_HI
    };

    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(12),
        fill,
    );
    let knob_x = if enabled { rect.right() - 12.0 } else { rect.left() + 12.0 };
    ui.painter().circle_filled(
        egui::pos2(knob_x, rect.center().y),
        9.0,
        egui::Color32::WHITE,
    );

    response
}

fn description(instance: &Instance) -> String {
    match &instance.loader {
        Loader::Vanilla => format!("Minecraft {} | Vanilla", instance.version),
        Loader::Fabric { version } => {
            format!("Minecraft {} | Fabric {version}", instance.version)
        }
        Loader::Forge { version } => {
            format!("Minecraft {} | Forge {version}", instance.version)
        }
        Loader::NeoForge { version } => {
            format!("Minecraft {} | NeoForge {version}", instance.version)
        }
    }
}

fn playtime_label(seconds: u64, russian: bool) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;

    if russian {
        if hours == 0 {
            format!("{minutes} мин в игре")
        } else {
            format!("{hours} ч {minutes:02} мин в игре")
        }
    } else if hours == 0 {
        format!("{minutes}m played")
    } else {
        format!("{hours}h {minutes:02}m played")
    }
}

fn instance_menu(
    ui: &mut egui::Ui,
    instance: &Instance,
    idle: bool,
    running: bool,
    include_logs: bool,
) -> Option<Action> {
    let mut action = None;

    // Use a native popup trigger but draw the ellipsis as vector dots so it
    // does not depend on the host system's Unicode font coverage.
    let menu = ui
        .scope(|menu_ui| {
            // Match the Play button height and keep the trigger a true square.
            menu_ui.spacing_mut().interact_size = egui::vec2(48.0, 40.0);
            menu_ui.spacing_mut().button_padding = egui::vec2(12.0, 0.0);

            menu_ui.menu_button("  ", |ui| {
                if ui.button("Open Folder").clicked() {
                    action = Some(Action::OpenFolder(instance.id.clone()));
                    ui.close();
                }
                if ui.button("Edit").clicked() {
                    action = Some(Action::Edit(instance.clone()));
                    ui.close();
                }
                if ui.add_enabled(idle, egui::Button::new("Repair")).clicked() {
                    action = Some(Action::Repair(instance.id.clone()));
                    ui.close();
                }
                if include_logs && ui.button("Logs").clicked() {
                    action = Some(Action::Logs(instance.id.clone()));
                    ui.close();
                }
                if ui.add_enabled(!running, egui::Button::new("Delete")).clicked() {
                    action = Some(Action::AskDelete(instance.id.clone()));
                    ui.close();
                }
            })
        })
        .inner;

    let center = menu.response.rect.center();
    let dot_color = ui.visuals().text_color();
    for offset in [-5.0, 0.0, 5.0] {
        ui.painter().circle_filled(
            egui::pos2(center.x, center.y + offset),
            1.7,
            dot_color,
        );
    }

    action
}

/// Compact Home row: open the instance by clicking its icon or description.
fn card(ui: &mut egui::Ui, state: &State, instance: &Instance) -> Option<Action> {
    let mut action = None;
    let running = state.running.as_deref() == Some(instance.id.as_str());
    let idle = !state.busy() && state.running.is_none();
    let signed_in = matches!(&state.account, Account::SignedIn { .. });
    let selected = state.screen == crate::state::Screen::InstanceDetails
        && state.selected_instance.as_deref() == Some(instance.id.as_str());

    let mut frame = egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::symmetric(12, 10))
        .corner_radius(egui::CornerRadius::same(14));
    frame.fill = theme::SURFACE;
    frame.stroke = egui::Stroke::new(
        if selected { 1.4 } else { 1.0 },
        if selected {
            theme::accent().gamma_multiply(0.7)
        } else {
            theme::SURFACE_HI
        },
    );

    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let icon_response = instance_tile(ui, 52.0, Some(instance));
            if icon_response.clicked() {
                action = Some(Action::OpenDetails(instance.id.clone()));
            }

            ui.add_space(10.0);
            let info_width = (ui.available_width() - 142.0).max(100.0);
            let info = ui.allocate_ui_with_layout(
                egui::vec2(info_width, 54.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.add_space(2.0);
                    ui.label(RichText::new(&instance.name).strong().size(16.0));
                    ui.label(RichText::new(description(instance)).weak().size(12.5));
                    let russian = state.settings.language == "ru";
                    ui.label(
                        RichText::new(playtime_label(instance.playtime_seconds, russian))
                            .weak()
                            .small(),
                    );
                },
            );
            let info_response = ui.interact(
                info.response.rect,
                ui.scope_id().with(("open-instance-home", instance.id.as_str())),
                egui::Sense::click(),
            );
            if info_response.clicked() {
                action = Some(Action::OpenDetails(instance.id.clone()));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(next) = instance_menu(ui, instance, idle, running, false) {
                    action = Some(next);
                }
                ui.add_space(8.0);

                let play = ui.add_enabled(
                    idle && signed_in,
                    theme::primary_with_opacity(
                        if running { "Running" } else { "Play" },
                        1.0,
                    )
                    .min_size(egui::vec2(86.0, 40.0)),
                );
                if play.clicked() {
                    action = Some(Action::Play(instance.id.clone()));
                }
            });
        });
    });

    action
}

fn season_description(manifest: &SeasonManifest) -> String {
    let season = &manifest.season;
    let loader = match season.loader.kind {
        stl_core::SeasonLoaderKind::Vanilla => "Vanilla".to_owned(),
        stl_core::SeasonLoaderKind::Fabric => format!(
            "Fabric {}",
            season.loader.version.as_deref().unwrap_or_default()
        ),
        stl_core::SeasonLoaderKind::Forge => format!(
            "Forge {}",
            season.loader.version.as_deref().unwrap_or_default()
        ),
        stl_core::SeasonLoaderKind::NeoForge => format!(
            "NeoForge {}",
            season.loader.version.as_deref().unwrap_or_default()
        ),
    };
    format!("Minecraft {} · {loader}", season.minecraft.version)
}

fn season_card(
    ui: &mut egui::Ui,
    state: &State,
    manifest: &SeasonManifest,
) -> Option<Action> {
    let season = &manifest.season;
    let ru = state.settings.language == "ru";
    let installed = state.instances.iter().find(|instance| {
        instance
            .season
            .as_ref()
            .is_some_and(|metadata| metadata.id == season.id)
    });
    let installing = state.job.as_ref().is_some_and(|job| {
        job.kind == JobKind::SeasonInstall
            && job.instance == format!("season-{}", season.id)
            && job.result.is_none()
    });
    let mut action = None;

    ui.add_space(14.0);
    ui.label(
        RichText::new(if ru {
            "ТЕКУЩИЙ СЕЗОН СЕРВЕРА"
        } else {
            "CURRENT SERVER SEASON"
        })
        .small()
        .strong()
        .color(theme::accent()),
    );

    if installing {
        egui::Frame::group(ui.style())
            .inner_margin(egui::Margin::same(16))
            .show(ui, |ui| {
                if let Some(job) = &state.job {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.vertical(|ui| {
                            ui.heading(&season.name);
                            ui.label(RichText::new(job.stage).weak());
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(if ru { "Отмена" } else { "Cancel" }).clicked() {
                                action = Some(Action::CancelJob);
                            }
                        });
                    });
                }
            });
        return action;
    }

    if let Some(instance) = installed {
        let installed_revision = instance
            .season
            .as_ref()
            .map_or(0, |metadata| metadata.revision);
        if installed_revision < season.revision {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if ru {
                        format!(
                            "Доступно обновление · версия {}",
                            season.revision
                        )
                    } else {
                        format!("Update available · revision {}", season.revision)
                    })
                    .color(theme::WARNING),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !state.busy() && state.running.is_none(),
                            theme::primary_with_opacity(
                                if ru { "Обновить сезон" } else { "Update season" },
                                1.0,
                            ),
                        )
                        .clicked()
                    {
                        action = Some(Action::InstallSeason(manifest.clone()));
                    }
                });
            });
            ui.add_space(8.0);
        }

        if let Some(next) = card(ui, state, instance) {
            action = Some(next);
        }
        return action;
    }

    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(16))
        .corner_radius(egui::CornerRadius::same(14))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.heading(&season.name);
                    ui.label(RichText::new(season_description(manifest)).weak());
                    if !season.description.is_empty() {
                        ui.add_space(3.0);
                        ui.label(&season.description);
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !state.busy() && state.running.is_none(),
                            theme::primary_with_opacity(
                                if ru { "Установить" } else { "Install season" },
                                1.0,
                            ),
                        )
                        .clicked()
                    {
                        action = Some(Action::InstallSeason(manifest.clone()));
                    }
                });
            });
        });
    action
}

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let mut action = None;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.heading("Jump back in");
            ui.label(RichText::new("Your Minecraft instances, ready when you are.").weak());
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(theme::primary_with_opacity(
                    "+ New instance",
                    1.0,
                ))
                .clicked()
            {
                action = Some(Action::Edit(Instance::default()));
            }
        });
    });

    #[cfg(feature = "test-launch")]
    ui.horizontal(|ui| {
        ui.label("Test nickname");
        ui.add(egui::TextEdit::singleline(&mut state.nickname).char_limit(16).desired_width(150.0));
    });

    if let Some(manifest) = state.season_manifest.as_ref() {
        ui.add_space(14.0);
        if let Some(next) = season_card(ui, state, manifest) {
            action = Some(next);
        }
        if let Some(error) = &state.season_error {
            ui.colored_label(theme::WARNING, error);
        }
    } else if state.season_loading {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Loading the current server season...");
        });
    } else if let Some(error) = &state.season_error {
        ui.add_space(8.0);
        ui.colored_label(theme::WARNING, error);
    }

    let season_id = state
        .season_manifest
        .as_ref()
        .map(|manifest| manifest.season.id.as_str());
    let own_instances: Vec<&Instance> = state
        .instances
        .iter()
        .filter(|instance| {
            instance
                .season
                .as_ref()
                .is_none_or(|metadata| Some(metadata.id.as_str()) != season_id)
        })
        .collect();

    if own_instances.is_empty() {
        if state.season_manifest.is_some() {
            ui.add_space(16.0);
            ui.heading("Your instances");
            ui.label(RichText::new("Your personal instances will appear here.").weak());
            if ui.button("Create instance").clicked() {
                action = Some(Action::Edit(Instance::default()));
            }
        } else if state.instances.is_empty() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_height(160.0);
                ui.vertical_centered(|ui| {
                    ui.add_space(24.0);
                    instance_tile(ui, 64.0, None);
                    ui.heading("Create your first instance");
                    ui.label("Choose a Minecraft version and loader, then install and play.");
                    if ui
                        .add(theme::primary_with_opacity(
                            "Create instance",
                            1.0,
                        ))
                        .clicked()
                    {
                        action = Some(Action::Edit(Instance::default()));
                    }
                });
            });
        }
    } else {
        ui.add_space(16.0);
        ui.heading("Your instances");
        let cols = if ui.available_width() > 700.0 { 2 } else { 1 };
        if cols == 2 {
            ui.columns(2, |columns| {
                for (index, instance) in own_instances.iter().enumerate() {
                    let column = index % 2;
                    columns[column].push_id(&instance.id, |ui| {
                        if let Some(next) = card(ui, state, instance) {
                            action = Some(next);
                        }
                    });
                }
            });
        } else {
            for instance in own_instances {
                ui.push_id(&instance.id, |ui| {
                    if let Some(next) = card(ui, state, instance) {
                        action = Some(next);
                    }
                });
            }
        }
    }

    match action {
        Some(Action::Edit(instance)) => {
            if instance.id.is_empty() {
                editor::open_chooser(state, core);
            } else {
                editor::open(state, core, instance);
            }
        },
        Some(Action::Play(id)) => core.send(Command::Play(id)),
        #[cfg(feature = "test-launch")]
        Some(Action::PlayDemo(instance)) => core.send(Command::PlayDemo {
            instance,
            nickname: state.nickname.clone(),
        }),
        Some(Action::Repair(id)) => core.send(Command::Repair(id)),
        Some(Action::AskDelete(id)) => state.confirm_delete = Some(id),
        Some(Action::OpenDetails(id)) => {
            state.selected_instance = Some(id.clone());
            state.selected_content_files.clear();
            state.content_tab = "mods".into();
            state.content_search.clear();
            state.screen = crate::state::Screen::InstanceDetails;
            state.files_loading = true;
            core.send(Command::RefreshInstanceFiles(id));
        }
        Some(Action::Logs(id)) => {
            state.log_instance_id = Some(id);
            state.screen = crate::state::Screen::Log;
        }
        Some(Action::OpenFolder(id)) => open_instance_folder(&core.instance_folder(&id)),
        Some(Action::InstallSeason(manifest)) => core.send(Command::InstallSeason(manifest)),
        Some(Action::CancelJob) => core.send(Command::CancelJob),
        Some(
            Action::RefreshFiles(_)
            | Action::ToggleFile(_, _)
            | Action::DeleteFile(_, _)
            | Action::SetFilesEnabled(_, _, _)
            | Action::DeleteFiles(_, _),
        ) => {}
        None => {}
    }
    confirm_delete(ui, state, core);
}

pub fn show_selected(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let selected_id = state.selected_instance.clone();
    let Some(instance) = selected_id
        .and_then(|id| state.instances.iter().find(|item| item.id == id))
        .cloned()
    else {
        state.screen = crate::state::Screen::Instances;
        show(ui, state, core);
        return;
    };

    let mut action = None;
    let ru = state.settings.language == "ru";
    let idle = !state.busy() && state.running.is_none();
    let signed_in = matches!(&state.account, Account::SignedIn { .. });
    let running = state.running.as_deref() == Some(instance.id.as_str());

    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(16))
        .corner_radius(egui::CornerRadius::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                instance_tile(ui, 84.0, Some(&instance));
                ui.add_space(12.0);

                let details_width = (ui.available_width() - 170.0).max(120.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(details_width, 88.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.add_space(2.0);
                        ui.heading(RichText::new(&instance.name).size(22.0));
                        let version_and_playtime = format!(
                            "{}  |  {}",
                            description(&instance),
                            playtime_label(instance.playtime_seconds, ru),
                        );
                        ui.label(RichText::new(version_and_playtime).weak());
                    },
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(next) = instance_menu(ui, &instance, idle, running, true) {
                        action = Some(next);
                    }
                    ui.add_space(8.0);

                    let play = ui.add_enabled(
                        idle && signed_in,
                        theme::primary_with_opacity(
                            if running { "Running" } else { "Play" },
                            1.0,
                        )
                        .min_size(egui::vec2(92.0, 40.0)),
                    );
                    if play.clicked() {
                        action = Some(Action::Play(instance.id.clone()));
                    }
                });
            });
        });

    ui.add_space(16.0);
    ui.horizontal(|ui| {
        ui.heading(if ru { "Содержимое игры" } else { "Game content" });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(if ru { "Обновить" } else { "Refresh" }).clicked() {
                state.files_loading = true;
                action = Some(Action::RefreshFiles(instance.id.clone()));
            }
        });
    });
    ui.add_space(6.0);
    let ru = state.settings.language == "ru";
    ui.horizontal(|ui| {
        ui.label(if ru { "Поиск" } else { "Search" });
        ui.add(
            egui::TextEdit::singleline(&mut state.content_search)
                .hint_text(if ru {
                    "Название, версия или имя файла..."
                } else {
                    "Name, version or file name..."
                })
                .desired_width(340.0),
        );
        let clear_label = if ru { "Очистить" } else { "Clear" };
        if !state.content_search.is_empty() && ui.small_button(clear_label).clicked() {
            state.content_search.clear();
        }
    });
    ui.add_space(8.0);
    let active_tab = if state.content_tab.is_empty() {
        "mods".to_owned()
    } else {
        state.content_tab.clone()
    };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
        let tabs = [
            ("mods", "Mods"),
            ("shaderpacks", "Shaderpacks"),
            ("resourcepacks", "Resourcepacks"),
            ("texturepacks", "Texturepacks"),
        ];
        for (key, label) in tabs {
            if ui.selectable_label(active_tab == key, label).clicked() {
                state.content_tab = key.to_owned();
            }
        }
    });
    ui.separator();
    let query = state.content_search.trim().to_lowercase();
    let files: Vec<_> = state
        .instance_files
        .iter()
        .filter(|file| file.category == active_tab.as_str())
        .filter(|file| {
            query.is_empty()
                || [
                    file.name.as_str(),
                    file.version.as_str(),
                    file.filename.as_str(),
                ]
                .iter()
                .any(|value| value.to_lowercase().contains(&query))
        })
        .cloned()
        .collect();
    if !state.files_loading && !files.is_empty() {
        let selected_count = state.selected_content_files.len();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);

            if ui
                .button(if ru { "Выбрать видимые" } else { "Select visible" })
                .clicked()
            {
                state.selected_content_files.extend(
                    files
                        .iter()
                        .map(|file| (file.category.clone(), file.filename.clone())),
                );
            }
            if selected_count > 0 {
                if ui
                    .button(if ru { "Снять выбор" } else { "Clear selection" })
                    .clicked()
                {
                    state.selected_content_files.clear();
                }

                ui.label(format!(
                    "{} {}",
                    selected_count,
                    if ru { "выбрано" } else { "selected" }
                ));

                let selected_files: Vec<InstanceFile> = state
                    .instance_files
                    .iter()
                    .filter(|file| {
                        state
                            .selected_content_files
                            .contains(&(file.category.clone(), file.filename.clone()))
                    })
                    .cloned()
                    .collect();

                if ui.button(if ru { "Включить" } else { "Enable" }).clicked() {
                    action = Some(Action::SetFilesEnabled(
                        instance.id.clone(),
                        selected_files.clone(),
                        true,
                    ));
                }
                if ui.button(if ru { "Отключить" } else { "Disable" }).clicked() {
                    action = Some(Action::SetFilesEnabled(
                        instance.id.clone(),
                        selected_files.clone(),
                        false,
                    ));
                }
                if ui
                    .button(
                        RichText::new(if ru { "Удалить" } else { "Delete" })
                            .color(theme::ERROR),
                    )
                    .clicked()
                {
                    action = Some(Action::DeleteFiles(instance.id.clone(), selected_files));
                }
            }
        });
        ui.add_space(6.0);
    }
    let needs_refresh =
        state.files_instance.as_deref() != Some(instance.id.as_str()) && !state.files_loading;
    if needs_refresh {
        state.files_loading = true;
        action = Some(Action::RefreshFiles(instance.id.clone()));
    }

    // Expand the file list to the bottom of the available page area. A fixed
    // height here used to leave a large unused region on taller windows.
    let content_list_height = ui.available_height().max(0.0);
    egui::ScrollArea::vertical()
        .id_salt(("instance-game-content", instance.id.as_str()))
        .max_height(content_list_height)
        .auto_shrink([false, false])
        .show(ui, |list_ui| {
            list_ui.set_min_width(list_ui.available_width());

            if state.files_loading || needs_refresh {
                list_ui.label(if ru {
                    "Загрузка содержимого папки..."
                } else {
                    "Loading folder contents..."
                });
            } else if files.is_empty() {
                let message = if query.is_empty() {
                    if ru {
                        format!("В инстансе пока нет файлов в категории {active_tab}.")
                    } else {
                        format!("No {} found in this instance.", active_tab)
                    }
                } else if ru {
                    "Ничего не найдено. Попробуй изменить запрос.".to_owned()
                } else {
                    "No matching content found. Try a different search.".to_owned()
                };
                list_ui.label(RichText::new(message).weak());
            } else {
                for file in &files {
                    egui::Frame::group(list_ui.style())
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .corner_radius(egui::CornerRadius::same(10))
                        .show(list_ui, |row_ui| {
                            row_ui.horizontal(|row_ui| {
                                let selection_key =
                                    (file.category.clone(), file.filename.clone());
                                let mut selected = state
                                    .selected_content_files
                                    .contains(&selection_key);

                                if row_ui.checkbox(&mut selected, "").changed() {
                                    if selected {
                                        state.selected_content_files.insert(selection_key.clone());
                                    } else {
                                        state.selected_content_files.remove(&selection_key);
                                    }
                                }

                                row_ui.vertical(|text_ui| {
                                    text_ui.add_space(2.0);
                                    text_ui.label(
                                        RichText::new(&file.name).strong().size(14.5),
                                    );
                                    text_ui.add_space(3.0);
                                    text_ui.label(
                                        RichText::new(format!(
                                            "{}  |  {}",
                                            file.version, file.filename
                                        ))
                                        .weak()
                                        .size(12.5),
                                    );
                                });

                                row_ui.with_layout(
                                    Layout::right_to_left(Align::Center),
                                    |actions_ui| {
                                        actions_ui.spacing_mut().item_spacing.x = 12.0;

                                        if actions_ui
                                            .add_sized(
                                                [78.0, 34.0],
                                                egui::Button::new(if ru {
                                                    "Удалить"
                                                } else {
                                                    "Delete"
                                                }),
                                            )
                                            .clicked()
                                        {
                                            action = Some(Action::DeleteFile(
                                                instance.id.clone(),
                                                file.clone(),
                                            ));
                                        }

                                        let toggle = toggle_switch(actions_ui, file.enabled)
                                            .on_hover_text(if file.enabled {
                                                if ru {
                                                    "Отключить файл"
                                                } else {
                                                    "Disable file"
                                                }
                                            } else if ru {
                                                "Включить файл"
                                            } else {
                                                "Enable file"
                                            });
                                        if toggle.clicked() {
                                            action = Some(Action::ToggleFile(
                                                instance.id.clone(),
                                                file.clone(),
                                            ));
                                        }
                                    },
                                );
                            });
                        });
                    list_ui.add_space(7.0);
                }
            }
        });

    match action {
        Some(Action::OpenFolder(id)) => open_instance_folder(&core.instance_folder(&id)),
        Some(Action::RefreshFiles(id)) => core.send(Command::RefreshInstanceFiles(id)),
        Some(Action::ToggleFile(instance, file)) => {
            state.files_loading = true;
            state.selected_content_files.clear();
            core.send(Command::SetInstanceFilesEnabled {
                instance,
                files: vec![file.clone()],
                enabled: !file.enabled,
            });
        }
        Some(Action::DeleteFile(instance, file)) => {
            state.files_loading = true;
            state.selected_content_files.clear();
            core.send(Command::DeleteInstanceFiles {
                instance,
                files: vec![file],
            });
        }
        Some(Action::SetFilesEnabled(instance, files, enabled)) => {
            state.files_loading = true;
            state.selected_content_files.clear();
            core.send(Command::SetInstanceFilesEnabled {
                instance,
                files,
                enabled,
            });
        }
        Some(Action::DeleteFiles(instance, files)) => {
            state.confirm_delete_files = Some((instance, files));
        }
        Some(Action::Edit(instance)) => {
            if instance.id.is_empty() {
                editor::open_chooser(state, core);
            } else {
                editor::open(state, core, instance);
            }
        },
        Some(Action::Play(id)) => core.send(Command::Play(id)),
        #[cfg(feature = "test-launch")]
        Some(Action::PlayDemo(instance)) => core.send(Command::PlayDemo {
            instance,
            nickname: state.nickname.clone(),
        }),
        Some(Action::Repair(id)) => core.send(Command::Repair(id)),
        Some(Action::AskDelete(id)) => state.confirm_delete = Some(id),
        Some(Action::Logs(id)) => {
            state.log_instance_id = Some(id);
            state.screen = crate::state::Screen::Log;
        }
        Some(Action::OpenDetails(_)) => {}
        Some(Action::InstallSeason(manifest)) => {
            core.send(Command::InstallSeason(manifest));
        }
        Some(Action::CancelJob) => {
            core.send(Command::CancelJob);
        }
        None => {}
    }
    confirm_delete(ui, state, core);
    confirm_delete_files(ui, state, core);
}

fn confirm_delete_files(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let Some((instance, files)) = state.confirm_delete_files.clone() else {
        return;
    };

    let ru = state.settings.language == "ru";
    let response = egui::Modal::new(egui::Id::unique("delete-content-files"))
        .show(ui.ctx(), |ui| {
        ui.set_max_width(360.0);
        ui.heading(if ru {
            "Удалить выбранные файлы?"
        } else {
            "Delete selected files?"
        });
        ui.label(if ru {
            format!("Будет удалено файлов: {}", files.len())
        } else {
            format!("{} files will be permanently removed from this instance.", files.len())
        });
        ui.horizontal(|ui| {
            let delete = ui
                .button(
                    RichText::new(if ru { "Удалить" } else { "Delete" })
                        .color(theme::ERROR),
                )
                .clicked();
            let cancel = ui.button(if ru { "Отмена" } else { "Cancel" }).clicked();
            (delete, cancel)
        }).inner
    });

    let (delete, cancel) = response.inner;
    if delete {
        state.files_loading = true;
        state.selected_content_files.clear();
        core.send(Command::DeleteInstanceFiles { instance, files });
    }
    if delete || cancel || response.backdrop_response.clicked() {
        state.confirm_delete_files = None;
    }
}

fn confirm_delete(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let Some(id) = state.confirm_delete.clone() else {
        return;
    };
    let response = egui::Modal::new(egui::Id::unique("delete")).show(ui.ctx(), |ui| {
        ui.set_max_width(320.0);
        ui.heading(format!("Delete {}?", state.instance_name(&id)));
        ui.label("Its worlds, mods and settings will be permanently removed.");
        ui.horizontal(|ui| {
            let delete = ui
                .button(RichText::new("Delete").color(theme::ERROR))
                .clicked();
            let keep = ui.button("Keep").clicked();
            (delete, keep)
        }).inner
    });
    let (delete, keep) = response.inner;
    if delete {
        core.send(Command::DeleteInstance(id));
    }
    if delete || keep || response.backdrop_response.clicked() {
        state.confirm_delete = None;
    }
}


fn open_instance_folder(path: &std::path::Path) {
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
}
