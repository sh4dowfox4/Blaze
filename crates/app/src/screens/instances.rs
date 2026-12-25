use eframe::egui::{self, Align, Layout, RichText};
use stl_core::{Command, Core, Instance, JobKind, Loader, SeasonManifest};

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
    ToggleFile(String, String),
    DeleteFile(String, String),
    Logs(String),
    OpenDetails(String),
    InstallSeason(SeasonManifest),
    CancelJob,
}

/// Draw a fixed-size instance tile without relying on optional Unicode icon glyphs.
fn instance_tile(ui: &mut egui::Ui, size: f32, instance: Option<&Instance>) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    if let Some(path) = instance.and_then(|i| i.icon_path.as_ref()) {
        let id = egui::Id::unique(("instance-icon", path));
        let cached = ui.ctx().data_mut(|data| data.get_temp::<egui::TextureHandle>(id));
        let texture = cached.or_else(|| {
            let bytes = std::fs::read(path).ok()?;
            let image = image::load_from_memory(&bytes).ok()?.to_rgba8();
            let size = [image.width() as usize, image.height() as usize];
            let color = egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw());
            let texture = ui.ctx().load_texture(
                format!("instance-icon:{}", path.display()),
                color,
                egui::TextureOptions::LINEAR,
            );
            ui.ctx().data_mut(|data| data.insert_temp(id, texture.clone()));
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

fn card(ui: &mut egui::Ui, state: &State, instance: &Instance) -> Option<Action> {
    let mut action = None;
    let running = state.running.as_deref() == Some(instance.id.as_str());
    let idle = !state.busy() && state.running.is_none();
    let signed_in = matches!(&state.account, Account::SignedIn { .. });
    let selected = state.selected_instance.as_deref() == Some(instance.id.as_str());

    let mut frame = egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(16))
        .corner_radius(egui::CornerRadius::same(13));
    frame.fill = theme::SURFACE;
    frame.stroke = egui::Stroke::new(
        if selected { 1.5 } else { 1.0 },
        if selected { theme::accent().gamma_multiply(0.75) } else { theme::SURFACE_HI },
    );

    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());

        // Header uses a fixed icon column and a bounded text column. This
        // prevents the title/metadata from colliding with the More menu.
        let header_width = ui.available_width();
        ui.horizontal(|ui| {
            let icon_response = instance_tile(ui, 56.0, Some(instance));
            if icon_response.double_clicked() {
                action = Some(Action::OpenDetails(instance.id.clone()));
            }
            ui.add_space(12.0);
            let text_width = (header_width - 56.0 - 12.0 - 108.0).max(90.0);
            let title_area = ui.allocate_ui_with_layout(
                egui::vec2(text_width, 56.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.add_space(3.0);
                    ui.label(RichText::new(&instance.name).strong().size(17.0));
                    ui.add_space(4.0);
                    ui.label(RichText::new(description(instance)).weak().size(13.0));
                },
            );
            let title_click = ui.interact(
                title_area.response.rect,
                ui.scope_id().with(("open-instance-home", instance.id.as_str())),
                egui::Sense::click(),
            );
            if title_click.double_clicked() {
                action = Some(Action::OpenDetails(instance.id.clone()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button("More", |ui| {
                    if ui.button("Edit").clicked() {
                        action = Some(Action::Edit(instance.clone()));
                    }
                    if ui.add_enabled(idle, egui::Button::new("Repair files")).clicked() {
                        action = Some(Action::Repair(instance.id.clone()));
                    }
                    if ui.add_enabled(!running, egui::Button::new("Delete")).clicked() {
                        action = Some(Action::AskDelete(instance.id.clone()));
                    }
                });
            });
        });

        ui.add_space(14.0);
        ui.separator();
        ui.add_space(10.0);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(14.0, 10.0);
            let play = ui.add_enabled(
                idle && signed_in,
                theme::primary_with_opacity(
                    if running { "Running" } else { "Play" },
                    1.0,
                )
                .min_size(egui::vec2(88.0, 38.0)),
            )
            .on_disabled_hover_text(if signed_in {
                "Another task is running"
            } else {
                "Sign in first"
            });
            if play.clicked() {
                action = Some(Action::Play(instance.id.clone()));
            }

            if ui.add_sized([76.0, 38.0], egui::Button::new("Edit")).clicked() {
                action = Some(Action::Edit(instance.clone()));
            }
            if ui
                .add_enabled(
                    idle,
                    egui::Button::new("Repair files").min_size(egui::vec2(112.0, 38.0)),
                )
                .clicked()
            {
                action = Some(Action::Repair(instance.id.clone()));
            }
            if ui
                .add_enabled(
                    !running,
                    egui::Button::new("Delete").min_size(egui::vec2(78.0, 38.0)),
                )
                .clicked()
            {
                action = Some(Action::AskDelete(instance.id.clone()));
            }
            if ui.add_sized([76.0, 38.0], egui::Button::new("Logs")).clicked() {
                action = Some(Action::Logs(instance.id.clone()));
            }
            #[cfg(feature = "test-launch")]
            if ui.add_sized([76.0, 38.0], egui::Button::new("Demo")).clicked() {
                action = Some(Action::PlayDemo(instance.id.clone()));
            }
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
                        format!("Доступно обновление · версия {}", season.revision)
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
        Some(Action::Edit(instance)) => editor::open(state, core, instance),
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
            state.screen = crate::state::Screen::InstanceDetails;
            state.files_loading = true;
            core.send(Command::RefreshInstanceFiles(id));
        }
        Some(Action::Logs(id)) => {
            state.log_instance_id = Some(id);
            state.screen = crate::state::Screen::Log;
        }
        Some(Action::InstallSeason(manifest)) => core.send(Command::InstallSeason(manifest)),
        Some(Action::CancelJob) => core.send(Command::CancelJob),
        Some(
            Action::OpenFolder(_)
            | Action::RefreshFiles(_)
            | Action::ToggleFile(_, _)
            | Action::DeleteFile(_, _),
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
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.heading(&instance.name);
            ui.label(RichText::new(description(&instance)).weak());
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("Back to Home").clicked() {
                state.screen = crate::state::Screen::Instances;
            }
        });
    });
    ui.add_space(10.0);

    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
        ui.set_min_height(170.0);
        ui.horizontal(|ui| {
            // Fixed dimensions are important here: Frame::new().show() expands
            // to the available width and used to push all details off-screen.
            instance_tile(ui, 96.0, Some(&instance));
            ui.add_space(8.0);
            let details_width = ui.available_width().max(1.0);
            ui.allocate_ui_with_layout(
                egui::vec2(details_width, 108.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_min_width(details_width);
                    ui.set_max_width(details_width);
                    ui.heading(&instance.name);
                    ui.label(description(&instance));
                    ui.label(format!("Memory allocation: {} MB", instance.memory_mb));
                    ui.label(format!("Instance ID: {}", instance.id));
                    if let Some(path) = &instance.java_path {
                        ui.label(format!("Java: {}", path.display()));
                    } else {
                        ui.label("Java: automatic runtime");
                    }
                },
            );
        });
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(12.0, 10.0);
            let idle = !state.busy() && state.running.is_none();
            let signed_in = matches!(&state.account, Account::SignedIn { .. });
            let button_size = egui::vec2(104.0, 40.0);
            let play = ui.add_enabled(
                idle && signed_in,
                theme::primary("Play")
                    .min_size(button_size),
            );
            if play.clicked() {
                action = Some(Action::Play(instance.id.clone()));
            }
            if ui.add_sized(button_size, egui::Button::new("Edit")).clicked() {
                action = Some(Action::Edit(instance.clone()));
            }
            if ui
                .add_enabled(
                    idle,
                    egui::Button::new("Repair files").min_size(egui::vec2(132.0, 40.0)),
                )
                .clicked()
            {
                action = Some(Action::Repair(instance.id.clone()));
            }
            if ui.add_enabled(
                !state.busy() && state.running.as_deref() != Some(instance.id.as_str()),
                egui::Button::new("Delete").min_size(button_size),
            ).clicked() {
                action = Some(Action::AskDelete(instance.id.clone()));
            }
            if ui.add_sized(button_size, egui::Button::new("Logs")).clicked() {
                action = Some(Action::Logs(instance.id.clone()));
            }
        });
    });

    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(12.0, 10.0);
        if ui.add_sized([132.0, 38.0], egui::Button::new("Game folder")).clicked() {
            action = Some(Action::OpenFolder(instance.id.clone()));
        }
        if ui.add_sized([156.0, 38.0], egui::Button::new("Refresh content")).clicked() {
            state.files_loading = true;
            action = Some(Action::RefreshFiles(instance.id.clone()));
        }
    });

    ui.add_space(8.0);
    ui.heading("Game content");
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
    if state.files_instance.as_deref() != Some(instance.id.as_str()) && !state.files_loading {
        state.files_loading = true;
        ui.label("Loading folder contents...");
        action = Some(Action::RefreshFiles(instance.id.clone()));
    } else if state.files_loading {
        ui.label("Loading folder contents...");
    } else if files.is_empty() {
        let message = if query.is_empty() {
            format!("No {} found in this instance.", active_tab)
        } else if ru {
            "Ничего не найдено. Попробуй изменить запрос.".to_owned()
        } else {
            "No matching content found. Try a different search.".to_owned()
        };
        ui.label(RichText::new(message).weak());
    } else {
        egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
            for file in files {
                egui::Frame::group(ui.style())
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.add_space(2.0);
                                ui.label(RichText::new(&file.name).strong().size(14.5));
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(format!("{}  |  {}", file.version, file.filename))
                                        .weak()
                                        .size(12.5),
                                );
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;

                                let delete_button = ui
                                    .add_sized([86.0, 36.0], egui::Button::new("Delete"))
                                    .on_hover_text("Delete this file from the instance");
                                if delete_button.clicked() {
                                    action = Some(Action::DeleteFile(
                                        instance.id.clone(),
                                        file.filename.clone(),
                                    ));
                                }

                                let toggle_label = if file.enabled { "Disable" } else { "Enable" };
                                if ui
                                    .add_sized([92.0, 36.0], egui::Button::new(toggle_label))
                                    .clicked()
                                {
                                    action = Some(Action::ToggleFile(
                                        instance.id.clone(),
                                        file.filename.clone(),
                                    ));
                                }

                                ui.add_space(4.0);
                                let status = if file.enabled { "Enabled" } else { "Disabled" };
                                ui.label(RichText::new(status).weak());
                            });
                        });
                    });
                ui.add_space(7.0);
            }
        });
    }

    match action {
        Some(Action::OpenFolder(id)) => open_instance_folder(&core.instance_folder(&id)),
        Some(Action::RefreshFiles(id)) => core.send(Command::RefreshInstanceFiles(id)),
        Some(Action::ToggleFile(instance, file)) => {
            state.files_loading = true;
            core.send(Command::ToggleInstanceFile { instance, file });
        }
        Some(Action::DeleteFile(instance, file)) => {
            state.files_loading = true;
            core.send(Command::DeleteInstanceFile { instance, file });
        }
        Some(Action::Edit(instance)) => editor::open(state, core, instance),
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
        Some(Action::OpenDetails(_)) => {},
        Some(Action::InstallSeason(manifest)) => {
            core.send(Command::InstallSeason(manifest));
        }
        Some(Action::CancelJob) => {
            core.send(Command::CancelJob);
        }
        None => {}
    }
    confirm_delete(ui, state, core);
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
