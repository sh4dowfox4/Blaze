use std::collections::HashSet;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command as ProcessCommand;
use std::sync::OnceLock;

use eframe::egui;
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use stl_core::{Command, Core, ExternalInstanceImport, Instance, Loader, LoaderKind, VersionKind};

use crate::state::{
    CreateFlow, CreateModalStage, Editor, EditorTab, ExternalInstanceCandidate, Screen, State,
};
use crate::theme;
use crate::ui;

pub fn open(state: &mut State, core: &Core, draft: Instance) {
    open_custom(state, core, draft);
}

pub fn open_chooser(state: &mut State, core: &Core) {
    prepare(
        state,
        core,
        Instance::default(),
        CreateModalStage::ChooseMethod,
    );
}

pub fn open_custom(state: &mut State, core: &Core, draft: Instance) {
    prepare(state, core, draft, CreateModalStage::CustomSetup);
}

fn prepare(state: &mut State, core: &Core, mut draft: Instance, stage: CreateModalStage) {
    let return_screen = if state.screen == Screen::Editor {
        Screen::Instances
    } else {
        state.screen
    };
    if draft.version.is_empty() {
        draft.version = state.latest_release().unwrap_or("").into();
    }
    if draft.id.is_empty() {
        draft.memory_mb = state.settings.default_memory_mb;
    }
    let snapshots = state
        .versions
        .iter()
        .any(|v| v.id == draft.version && v.kind == VersionKind::Snapshot);
    if state.versions.is_empty() && !state.versions_loading {
        load_versions(state, core);
    }
    let initial_kind = draft.loader.kind();
    if initial_kind != LoaderKind::Vanilla
        && !state.loader_game_versions.contains_key(&initial_kind)
        && !state.loader_game_versions_loading.contains(&initial_kind)
    {
        state.loader_game_versions_loading.insert(initial_kind);
        core.send(Command::LoadLoaderGameVersions(initial_kind));
    }
    state.loaders.retain(|_, result| result.is_ok());
    let version_input = draft.version.clone();
    let memory_input = draft.memory_mb.to_string();
    let width_input = draft.window_width.to_string();
    let height_input = draft.window_height.to_string();
    state.editor = Editor {
        tab: EditorTab::General,
        draft,
        version_input,
        version_filter: String::new(),
        version_picker_open: false,
        memory_input,
        width_input,
        height_input,
        snapshots,
        return_screen,
        modpack_path: None,
    };
    state.create_flow = Some(CreateFlow {
        stage,
        ..CreateFlow::default()
    });
}

fn load_versions(state: &mut State, core: &Core) {
    state.versions_loading = true;
    state.versions_error = None;
    core.send(Command::LoadVersions);
}

pub fn show_create_modal(
    ctx: &egui::Context,
    state: &mut State,
    core: &Core,
    loader_icons: &std::collections::HashMap<String, egui::TextureHandle>,
) {
    let Some(stage) = state.create_flow.as_ref().map(|flow| flow.stage) else {
        return;
    };

    let preferred_size = match stage {
        CreateModalStage::ChooseMethod => egui::vec2(560.0, 450.0),
        CreateModalStage::CustomSetup => egui::vec2(650.0, 710.0),
        CreateModalStage::UploadModpack => egui::vec2(560.0, 360.0),
        CreateModalStage::ImportInstances => egui::vec2(680.0, 570.0),
    };
    let screen_rect = ctx.content_rect();
    let size = egui::vec2(
        preferred_size
            .x
            .min((screen_rect.width() - 28.0).max(420.0)),
        preferred_size
            .y
            .min((screen_rect.height() - 28.0).max(320.0)),
    );
    let mut close = false;
    let mut back_to_methods = false;

    // Use egui's native Modal instead of layering an Area behind a Window.
    // ComboBox/Popup menus are then placed above the modal and remain clickable.
    // Modal also consumes background input and handles Escape only when no popup is open.
    // The frame contributes 18 px of inner margin on each side, so constrain
    // the content area to the requested outer dialog size minus those margins.
    let inner_size = egui::vec2((size.x - 36.0).max(220.0), (size.y - 36.0).max(180.0));
    let modal_response = egui::Modal::new(egui::Id::unique("create-instance-modal"))
        .backdrop_color(egui::Color32::from_black_alpha(178))
        .frame(
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::same(18)),
        )
        .show(ctx, |ui| {
            // Keep the modal at the intended size while allowing its inner scroll area
            // to handle smaller displays and long custom-setup forms.
            ui.set_min_size(inner_size);
            ui.set_max_size(inner_size);

            ui.horizontal(|ui| {
                ui.heading(match stage {
                    CreateModalStage::ChooseMethod => crate::i18n::tr("create.title"),
                    CreateModalStage::CustomSetup => crate::i18n::tr("create.custom_title"),
                    CreateModalStage::UploadModpack => crate::i18n::tr("create.modpack_title"),
                    CreateModalStage::ImportInstances => crate::i18n::tr("create.import_title"),
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::modal_close_button(ui, &crate::i18n::tr("common.close")) {
                        close = true;
                    }
                });
            });
            ui.separator();
            ui.add_space(8.0);

            match stage {
                CreateModalStage::ChooseMethod => {
                    draw_method_picker(ui, state, core);
                }
                CreateModalStage::CustomSetup => {
                    draw_custom_setup(ui, state, core, loader_icons, &mut back_to_methods);
                }
                CreateModalStage::UploadModpack => {
                    draw_modpack_picker(ui, state, &mut back_to_methods);
                }
                CreateModalStage::ImportInstances => {
                    draw_import_picker(ui, state, core, &mut back_to_methods);
                }
            }
        });

    // The selector is rendered inline in the modal. An outside click first
    // dismisses the suggestions; a subsequent outside click closes the modal.
    if modal_response.should_close() {
        if state.editor.version_picker_open {
            state.editor.version_picker_open = false;
            state.editor.version_filter.clear();
            state.editor.version_input = state.editor.draft.version.clone();
        } else {
            close = true;
        }
    }
    if close {
        state.catalog_pending_install = None;
        state.create_flow = None;
        return;
    }
    if back_to_methods {
        if let Some(flow) = &mut state.create_flow {
            flow.stage = CreateModalStage::ChooseMethod;
            flow.import_search.clear();
            flow.import_selected.clear();
        }
    }
}

fn draw_method_picker(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    ui.label(
        egui::RichText::new(crate::i18n::tr("create.subtitle"))
            .weak()
            .size(13.5),
    );
    ui.add_space(10.0);

    let methods = [
        (
            crate::i18n::tr("create.custom_setup"),
            crate::i18n::tr("create.custom_desc"),
            Some(CreateModalStage::CustomSetup),
        ),
        (
            crate::i18n::tr("create.upload_modpack"),
            crate::i18n::tr("create.upload_desc"),
            Some(CreateModalStage::UploadModpack),
        ),
        (
            crate::i18n::tr("create.download_modpack"),
            crate::i18n::tr("create.download_desc"),
            None,
        ),
        (
            crate::i18n::tr("create.import_instance"),
            crate::i18n::tr("create.import_desc"),
            Some(CreateModalStage::ImportInstances),
        ),
    ];

    // Allocate all method cards using one measured width and one fixed height.
    // This prevents the old content-sized frames from producing a staircase layout.
    let card_width = ui.available_width().max(260.0);
    let card_height = 72.0;
    for (title, description, next_stage) in methods {
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(card_width, card_height), egui::Sense::hover());
        let pointer_inside = ui
            .ctx()
            .pointer_latest_pos()
            .is_some_and(|pos| rect.contains(pos));
        let fill = if pointer_inside {
            theme::SURFACE_HI
        } else {
            theme::SURFACE_HI.gamma_multiply(0.55)
        };
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(10), fill);
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(10),
            egui::Stroke::new(
                1.0,
                if pointer_inside {
                    theme::accent()
                } else {
                    theme::SURFACE_HI
                },
            ),
            egui::StrokeKind::Inside,
        );

        let marker = match next_stage {
            Some(CreateModalStage::CustomSetup) => "1",
            Some(CreateModalStage::UploadModpack) => "2",
            None => "3",
            Some(CreateModalStage::ImportInstances) => "4",
            Some(CreateModalStage::ChooseMethod) => "•",
        };
        let inner_rect = rect.shrink2(egui::vec2(14.0, 8.0));
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(inner_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |row| {
                let (marker_rect, _) =
                    row.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
                row.painter().circle_filled(
                    marker_rect.center(),
                    14.0,
                    theme::accent().gamma_multiply(0.18),
                );
                row.painter().text(
                    marker_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    marker,
                    egui::FontId::proportional(14.0),
                    theme::accent(),
                );
                row.add_space(10.0);

                let text_width = (inner_rect.width() - 30.0 - 10.0 - 24.0).max(100.0);
                row.allocate_ui_with_layout(
                    egui::vec2(text_width, 48.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |text| {
                        text.spacing_mut().item_spacing.y = 2.0;
                        ui::wrap_elided_label(text, &title, 15.0, true, None, text_width, 1);
                        ui::wrap_elided_label(
                            text,
                            &description,
                            12.5,
                            false,
                            Some(theme::TEXT_MUTED),
                            text_width,
                            2,
                        );
                    },
                );
            },
        );
        // A vector arrow is painted in a fixed right-hand gutter, independent of text length.
        let arrow_center = egui::pos2(rect.right() - 25.0, rect.center().y);
        let arrow_color = ui.visuals().weak_text_color();
        ui.painter().line_segment(
            [
                arrow_center + egui::vec2(-4.0, -6.0),
                arrow_center + egui::vec2(2.0, 0.0),
            ],
            egui::Stroke::new(1.8, arrow_color),
        );
        ui.painter().line_segment(
            [
                arrow_center + egui::vec2(2.0, 0.0),
                arrow_center + egui::vec2(-4.0, 6.0),
            ],
            egui::Stroke::new(1.8, arrow_color),
        );

        // Register the complete card after its labels and decorative child UI.
        // This makes the whole rectangle clickable, including text and icon.
        let response = ui.interact(
            rect,
            ui.scope_id().with(("create-method-card", marker)),
            egui::Sense::click(),
        );
        if response.clicked() {
            match next_stage {
                Some(CreateModalStage::CustomSetup) => {
                    if let Some(flow) = &mut state.create_flow {
                        flow.stage = CreateModalStage::CustomSetup;
                    }
                }
                Some(CreateModalStage::ImportInstances) => {
                    let (candidates, error) = discover_external_instances();
                    if let Some(flow) = &mut state.create_flow {
                        flow.stage = CreateModalStage::ImportInstances;
                        flow.import_candidates = candidates;
                        flow.import_error = error;
                        flow.import_scanned = true;
                        flow.import_selected.clear();
                    }
                }
                Some(CreateModalStage::UploadModpack) => {
                    if let Some(flow) = &mut state.create_flow {
                        flow.stage = CreateModalStage::UploadModpack;
                    }
                }
                Some(CreateModalStage::ChooseMethod) => {}
                None => {
                    state.create_flow = None;
                    state.catalog_selected_project = None;
                    state.catalog_local_icon_path = None;
                    state.catalog_return_screen = None;
                    state.catalog_kind = "modpacks".to_owned();
                    state.catalog_loader.clear();
                    state.catalog_environment.clear();
                    state.catalog_game_version.clear();
                    state.catalog_target_instance = None;
                    state.catalog_search.clear();
                    state.catalog_page = 0;
                    state.screen = Screen::Content;
                }
            }
        }
        ui.add_space(8.0);
    }

    ui.add_space(2.0);
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 36.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if ui.button(crate::i18n::tr("common.cancel")).clicked() {
                state.create_flow = None;
            }
        },
    );
    let _ = core;
}

fn draw_modpack_picker(ui: &mut egui::Ui, state: &mut State, back: &mut bool) {
    ui.label(crate::i18n::tr("editor.modpack_pick_label"));
    ui.add_space(12.0);
    let current = state
        .create_flow
        .as_ref()
        .map(|flow| flow.modpack_path.clone())
        .unwrap_or_default();
    ui.horizontal(|ui| {
        ui.add_sized(
            egui::vec2(ui.available_width() - 108.0, 38.0),
            egui::TextEdit::singleline(&mut state.create_flow.as_mut().unwrap().modpack_path)
                .align(egui::Align2::LEFT_CENTER)
                .hint_text(crate::i18n::tr("editor.modpack_path_hint")),
        );
        if ui.button(crate::i18n::tr("editor.browse")).clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter(crate::i18n::tr("editor.modpack_filter"), &["mrpack"])
                .pick_file()
        {
            if let Some(flow) = &mut state.create_flow {
                flow.modpack_path = path.display().to_string();
            }
        }
    });
    if !current.is_empty() {
        let width = ui.available_width();
        ui::truncated_label(ui, &current, 11.5, false, Some(theme::TEXT_MUTED), width);
    }
    ui.add_space(12.0);
    ui.label(
        egui::RichText::new(crate::i18n::tr("editor.modpack_manifest_note"))
            .weak()
            .size(12.5),
    );
    ui.add_space(14.0);
    ui.horizontal(|ui| {
        if ui.button(crate::i18n::tr("import.back")).clicked() {
            *back = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let selected = state
                .create_flow
                .as_ref()
                .is_some_and(|flow| !flow.modpack_path.trim().is_empty());
            if ui
                .add_enabled(
                    selected,
                    theme::primary_with_opacity(&crate::i18n::tr("editor.continue"), 1.0),
                )
                .clicked()
            {
                let path = state
                    .create_flow
                    .as_ref()
                    .unwrap()
                    .modpack_path
                    .trim()
                    .to_owned();
                let path = PathBuf::from(path);
                if !path.is_file() {
                    state.push_notice(crate::state::Notice::error(crate::i18n::tr(
                        "editor.modpack_invalid_file",
                    )));
                    return;
                }
                state.editor.modpack_path = Some(path.clone());
                if state.editor.draft.name.trim().is_empty() {
                    let default_name = crate::i18n::tr("editor.modpack_default_name");
                    state.editor.draft.name = path
                        .file_stem()
                        .and_then(|name| name.to_str())
                        .unwrap_or(default_name.as_str())
                        .to_owned();
                }
                if let Some(flow) = &mut state.create_flow {
                    flow.stage = CreateModalStage::CustomSetup;
                }
            }
        });
    });
}

fn draw_import_picker(ui: &mut egui::Ui, state: &mut State, core: &Core, back: &mut bool) {
    let default_memory_mb = state.settings.default_memory_mb;
    let Some(flow) = state.create_flow.as_mut() else {
        return;
    };
    if let Some(error) = &flow.import_error {
        ui.colored_label(theme::WARNING, error);
    }
    ui.horizontal(|ui| {
        ui.label(crate::i18n::tr("import.search_label"));
        ui.add(
            egui::TextEdit::singleline(&mut flow.import_search)
                .align(egui::Align2::LEFT_CENTER)
                .hint_text(crate::i18n::tr("import.search_hint"))
                .desired_width(260.0),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    theme::neutral(crate::i18n::tr("import.rescan"))
                        .min_size(egui::vec2(104.0, 32.0)),
                )
                .clicked()
            {
                let (candidates, error) = discover_external_instances();
                flow.import_candidates = candidates;
                flow.import_error = error;
                flow.import_scanned = true;
                flow.import_selected.clear();
            }
        });
    });
    ui.add_space(8.0);

    let query = flow.import_search.trim().to_lowercase();
    let visible: Vec<usize> = flow
        .import_candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| {
            query.is_empty()
                || candidate.name.to_lowercase().contains(&query)
                || candidate.platform.to_lowercase().contains(&query)
        })
        .map(|(index, _)| index)
        .collect();
    egui::Frame::group(ui.style()).show(ui, |panel| {
        panel.set_min_height(300.0);
        egui::ScrollArea::vertical()
            .max_height(300.0)
            .auto_shrink(false)
            .show(panel, |list| {
                if visible.is_empty() {
                    list.vertical_centered(|ui| {
                        ui.add_space(40.0);
                        ui.label(if flow.import_candidates.is_empty() {
                            crate::i18n::tr("editor.import_empty")
                        } else {
                            crate::i18n::tr("editor.import_no_match")
                        });
                    });
                }
                for index in visible {
                    let candidate = flow.import_candidates[index].clone();
                    let path = candidate.source_path.clone();
                    let selected = flow.import_selected.contains(&path);
                    let row_width = list.available_width();
                    let row_height = 88.0;
                    let (rect, _) = list.allocate_exact_size(
                        egui::vec2(row_width, row_height),
                        egui::Sense::hover(),
                    );
                    let hovered = list
                        .ctx()
                        .pointer_latest_pos()
                        .is_some_and(|pos| rect.contains(pos));
                    list.painter().rect_filled(
                        rect,
                        egui::CornerRadius::same(8),
                        if selected {
                            theme::accent().gamma_multiply(0.13)
                        } else if hovered {
                            theme::SURFACE_HI
                        } else {
                            egui::Color32::TRANSPARENT
                        },
                    );
                    let inner = rect.shrink2(egui::vec2(10.0, 7.0));
                    list.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(inner)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        |row| {
                            let check_rect = row
                                .allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover())
                                .0;
                            row.painter().rect_filled(
                                check_rect,
                                egui::CornerRadius::same(5),
                                if selected {
                                    theme::accent()
                                } else {
                                    theme::SURFACE_HI
                                },
                            );
                            row.painter().rect_stroke(
                                check_rect,
                                egui::CornerRadius::same(5),
                                egui::Stroke::new(
                                    1.0,
                                    if selected {
                                        theme::accent()
                                    } else {
                                        theme::TEXT_MUTED
                                    },
                                ),
                                egui::StrokeKind::Inside,
                            );
                            if selected {
                                let a = check_rect.left_center() + egui::vec2(5.0, 0.0);
                                let b = check_rect.center() + egui::vec2(-1.0, 4.0);
                                let c = check_rect.right_center() + egui::vec2(-4.0, -5.0);
                                row.painter().line_segment(
                                    [a, b],
                                    egui::Stroke::new(2.0, egui::Color32::WHITE),
                                );
                                row.painter().line_segment(
                                    [b, c],
                                    egui::Stroke::new(2.0, egui::Color32::WHITE),
                                );
                            }
                            row.add_space(8.0);
                            draw_external_import_icon(row, candidate.icon_path.as_deref(), 48.0);
                            row.add_space(10.0);
                            let details_width =
                                (inner.width() - 20.0 - 8.0 - 48.0 - 10.0 - 24.0).max(120.0);
                            row.vertical(|details| {
                                details.set_max_width(details_width);
                                details.spacing_mut().item_spacing.y = 2.0;
                                ui::wrap_elided_label(
                                    details,
                                    &candidate.name,
                                    14.0,
                                    true,
                                    None,
                                    details_width,
                                    2,
                                );
                                ui::truncated_label(
                                    details,
                                    &crate::i18n::tr("editor.import_meta")
                                        .replace("{platform}", &candidate.platform)
                                        .replace("{version}", &candidate.game_version)
                                        .replace(
                                            "{loader}",
                                            &loader_description(&candidate.loader),
                                        ),
                                    12.0,
                                    false,
                                    Some(theme::TEXT_MUTED),
                                    details_width,
                                );
                                ui::truncated_label(
                                    details,
                                    &candidate.source_path.display().to_string(),
                                    11.0,
                                    false,
                                    Some(theme::TEXT_MUTED),
                                    details_width,
                                );
                            });
                        },
                    );
                    // Register the whole row after its contents so clicks on the
                    // icon, labels, or empty row space toggle the selection.
                    let response = list.interact(
                        rect,
                        list.scope_id().with(("external-instance-row", &path)),
                        egui::Sense::click(),
                    );
                    if response.clicked() {
                        if selected {
                            flow.import_selected.remove(&path);
                        } else {
                            flow.import_selected.insert(path.clone());
                        }
                    }
                    list.add_space(4.0);
                }
            });
    });

    let selected_count = flow.import_selected.len();
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if ui.button(crate::i18n::tr("import.back")).clicked() {
            *back = true;
        }
        ui.label(
            egui::RichText::new(
                crate::i18n::tr("editor.import_selected_count")
                    .replace("{count}", &selected_count.to_string()),
            )
            .weak(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let can_import = selected_count > 0 && !flow.importing;
            if ui
                .add_enabled(
                    can_import,
                    theme::primary_with_opacity(&crate::i18n::tr("import.import_selected"), 1.0),
                )
                .clicked()
            {
                let imports = flow
                    .import_candidates
                    .iter()
                    .filter(|candidate| flow.import_selected.contains(&candidate.source_path))
                    .map(|candidate| ExternalInstanceImport {
                        source_path: candidate.source_path.clone(),
                        allowed_root: candidate.allowed_root.clone(),
                        icon_path: candidate.icon_path.clone(),
                        name: candidate.name.clone(),
                        version: candidate.game_version.clone(),
                        loader: candidate.loader.clone(),
                        memory_mb: default_memory_mb,
                    })
                    .collect::<Vec<_>>();
                flow.importing = true;
                core.send(Command::ImportExternalInstances(imports));
            }
        });
    });
    if flow.importing {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(crate::i18n::tr("editor.import_copying"));
        });
    }
}

fn draw_external_import_icon(ui: &mut egui::Ui, path: Option<&Path>, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let texture = path.and_then(|path| {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut hasher);
        size.to_bits().hash(&mut hasher);
        let id = egui::Id::unique(("external-import-icon", hasher.finish()));
        if let Some(texture) = ui
            .ctx()
            .data_mut(|data| data.get_temp::<egui::TextureHandle>(id))
        {
            return Some(texture);
        }
        let bytes = std::fs::read(path).ok()?;
        if bytes.len() > 12 * 1024 * 1024 {
            return None;
        }
        let decoded = image::load_from_memory(&bytes).ok()?.to_rgba8();
        if decoded.width() == 0
            || decoded.height() == 0
            || u64::from(decoded.width()) * u64::from(decoded.height()) > 8_000_000
        {
            return None;
        }
        let side = decoded.width().min(decoded.height());
        if side == 0 {
            return None;
        }
        let x = (decoded.width() - side) / 2;
        let y = (decoded.height() - side) / 2;
        let square = image::imageops::crop_imm(&decoded, x, y, side, side).to_image();
        let mut resized = image::imageops::resize(
            &square,
            size.round().max(1.0) as u32,
            size.round().max(1.0) as u32,
            image::imageops::FilterType::Lanczos3,
        );
        // Apply a rounded-square alpha mask to the actual image pixels. A rounded
        // border alone leaves the image corners square, so clip them before upload.
        let width = resized.width();
        let height = resized.height();
        let radius = (width.min(height) as f32 * 0.22).max(1.0);
        for y in 0..height {
            for x in 0..width {
                let nearest_x = if (x as f32) < radius {
                    radius
                } else if (x as f32) > width as f32 - radius {
                    width as f32 - radius
                } else {
                    x as f32
                };
                let nearest_y = if (y as f32) < radius {
                    radius
                } else if (y as f32) > height as f32 - radius {
                    height as f32 - radius
                } else {
                    y as f32
                };
                let dx = x as f32 - nearest_x;
                let dy = y as f32 - nearest_y;
                let distance = (dx * dx + dy * dy).sqrt();
                let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
                if coverage < 1.0 {
                    let pixel = resized.get_pixel_mut(x, y);
                    pixel.0[3] = (pixel.0[3] as f32 * coverage).round() as u8;
                }
            }
        }
        let color = egui::ColorImage::from_rgba_unmultiplied(
            [resized.width() as usize, resized.height() as usize],
            resized.as_raw(),
        );
        let texture = ui.ctx().load_texture(
            format!("external-import-icon:{}", path.display()),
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
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(12),
            egui::Stroke::new(1.0, theme::SURFACE_HI),
            egui::StrokeKind::Inside,
        );
    } else {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(12), theme::SURFACE_HI);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "MC",
            egui::FontId::proportional(13.0),
            theme::accent(),
        );
    }
}

fn draw_custom_setup(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    loader_icons: &std::collections::HashMap<String, egui::TextureHandle>,
    back: &mut bool,
) {
    let is_horizon = state.editor.draft.loader.kind() == LoaderKind::Horizon;
    if is_horizon && state.editor.tab == EditorTab::Java {
        state.editor.tab = EditorTab::General;
    }
    ui.horizontal(|tabs| {
        tabs.spacing_mut().item_spacing.x = 8.0;
        for (tab, label) in [
            (EditorTab::General, crate::i18n::tr("editor.tab_general")),
            (EditorTab::Java, crate::i18n::tr("editor.tab_java")),
        ] {
            let disabled = tab == EditorTab::Java && is_horizon;
            let active = state.editor.tab == tab && !disabled;
            let color = if disabled {
                theme::TEXT_MUTED.gamma_multiply(0.45)
            } else if active {
                theme::accent()
            } else {
                theme::TEXT_MUTED
            };
            let resp = tabs.add_enabled(
                !disabled,
                theme::tonal(
                    egui::RichText::new(label).color(color).strong().size(13.0),
                    active,
                    theme::BG,
                    theme::accent(),
                )
                .corner_radius(egui::CornerRadius::same(8))
                .min_size(egui::vec2(104.0, 32.0)),
            );
            if disabled {
                resp.on_disabled_hover_text(crate::i18n::tr("editor.tab_java_horizon_tooltip"));
            } else if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                state.editor.tab = tab;
            }
        }
    });
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt(("create-instance-custom-setup", state.editor.tab as u8))
        .auto_shrink(false)
        .max_height(520.0)
        .show(ui, |body| match state.editor.tab {
            EditorTab::General => {
                let draft = &mut state.editor.draft;
                body.horizontal(|row| {
                    // Keep the upload action directly under the preview and exactly
                    // the same width as the icon. The instance name stays to its right.
                    let icon_size = 84.0;
                    row.vertical(|icon_column| {
                        crate::screens::instances::instance_tile(
                            icon_column,
                            icon_size,
                            Some(draft),
                        );
                        let upload = icon_column.add_sized(
                            [icon_size, 28.0],
                            theme::soft(
                                egui::RichText::new(crate::i18n::tr("editor.upload")).size(11.5),
                            )
                            .truncate()
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_BADGE)),
                        );
                        if upload.clicked()
                            && let Some(path) = rfd::FileDialog::new()
                                .add_filter(
                                    crate::i18n::tr("editor.images_filter"),
                                    &["png", "jpg", "jpeg", "webp"],
                                )
                                .pick_file()
                        {
                            draft.icon_path = Some(path);
                        }
                        upload.on_hover_text(
                            draft
                                .icon_path
                                .as_ref()
                                .and_then(|path| path.file_name())
                                .and_then(|name| name.to_str())
                                .map(str::to_owned)
                                .unwrap_or_else(|| crate::i18n::tr("editor.choose_icon_tooltip")),
                        );
                    });

                    row.add_space(14.0);
                    row.vertical(|name_column| {
                        name_column.label(
                            egui::RichText::new(crate::i18n::tr("game_content.name")).strong(),
                        );
                        name_column.add_sized(
                            egui::vec2(220.0, 30.0),
                            egui::TextEdit::singleline(&mut draft.name)
                                .align(egui::Align2::LEFT_CENTER)
                                .hint_text(crate::i18n::tr("editor.name_placeholder")),
                        );
                    });
                });

                let modpack_import = state.editor.modpack_path.is_some();
                if modpack_import {
                    body.add_space(10.0);
                    body.label(
                        egui::RichText::new(crate::i18n::tr("editor.modpack_settings")).strong(),
                    );
                    body.label(
                        egui::RichText::new(crate::i18n::tr("editor.modpack_manifest_locked"))
                            .weak()
                            .size(12.5),
                    );
                } else {
                    body.add_space(10.0);
                    draw_loader_picker(body, state, loader_icons, core);
                    body.add_space(12.0);
                    versions(body, state, core);
                    body.add_space(12.0);
                    loader_version(body, state, core);
                }

                body.add_space(14.0);
                memory_settings(body, state);
                body.add_space(14.0);
                window_settings(body, state);
            }
            EditorTab::Java => {
                java_settings(body, state, core);
            }
        });

    ui.separator();
    ui.horizontal(|ui| {
        if ui.button(crate::i18n::tr("import.back")).clicked() {
            if state.editor.modpack_path.is_some() {
                state.editor.modpack_path = None;
                if let Some(flow) = &mut state.create_flow {
                    flow.stage = CreateModalStage::UploadModpack;
                }
            } else {
                *back = true;
            }
        }
        if state.busy()
            && state
                .job
                .as_ref()
                .is_some_and(|job| job.kind == stl_core::JobKind::ModpackInstall)
        {
            ui.spinner();
            let installing_modpack = crate::i18n::tr("editor.installing_modpack");
            let stage = state
                .job
                .as_ref()
                .map(|job| job.stage)
                .unwrap_or(installing_modpack.as_str());
            let stage_width = (ui.available_width() - 170.0).max(100.0);
            ui::truncated_label(ui, stage, 14.0, false, None, stage_width);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if state.editor.draft.id.is_empty() {
                crate::i18n::tr("create.title")
            } else {
                crate::i18n::tr("editor.save_changes")
            };
            let loader_kind = state.editor.draft.loader.kind();
            let version_supported =
                if state.editor.modpack_path.is_some() || loader_kind == LoaderKind::Vanilla {
                    true
                } else if let Some(Ok(supported)) = state.loader_game_versions.get(&loader_kind) {
                    !supported.is_empty()
                        && supported
                            .iter()
                            .any(|v| v == state.editor.draft.version.trim())
                } else {
                    true
                };
            let enabled = !state.busy()
                && !state.editor.draft.name.trim().is_empty()
                && (state.editor.modpack_path.is_some()
                    || (!state.editor.draft.version.trim().is_empty() && version_supported));
            if ui
                .add_enabled(enabled, theme::primary_with_opacity(&label, 1.0))
                .clicked()
            {
                if let Some(archive) = state.editor.modpack_path.clone() {
                    core.send(Command::InstallMrpack {
                        archive,
                        instance: state.editor.draft.clone(),
                    });
                } else {
                    core.send(Command::SaveInstance(state.editor.draft.clone()));
                }
            }
        });
    });
}

fn versions(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let loader_kind = state.editor.draft.loader.kind();
    if loader_kind != LoaderKind::Vanilla
        && !state.loader_game_versions.contains_key(&loader_kind)
        && !state.loader_game_versions_loading.contains(&loader_kind)
    {
        state.loader_game_versions_loading.insert(loader_kind);
        core.send(Command::LoadLoaderGameVersions(loader_kind));
    }

    if state.versions_loading {
        ui.spinner();
    }
    if let Some(error) = state.versions_error.clone() {
        ui.colored_label(theme::ERROR, error);
        if ui
            .button(crate::i18n::tr("editor.retry_versions"))
            .clicked()
        {
            load_versions(state, core);
        }
    }
    if state.versions_offline {
        ui.colored_label(theme::WARNING, crate::i18n::tr("editor.versions_offline"));
    }

    ui.label(egui::RichText::new(crate::i18n::tr("editor.game_version")).strong());
    if loader_kind != LoaderKind::Vanilla
        && state.loader_game_versions_loading.contains(&loader_kind)
    {
        ui.horizontal(|row| {
            row.spinner();
            row.label(
                egui::RichText::new(crate::i18n::tr("editor.loader_versions_checking"))
                    .weak()
                    .size(11.5),
            );
        });
    }
    if let Some(Err(err)) = state.loader_game_versions.get(&loader_kind).cloned() {
        ui.horizontal(|row| {
            row.colored_label(
                theme::ERROR,
                crate::i18n::tr("editor.loader_versions_error").replace("{error}", &err),
            );
            if row.button(crate::i18n::tr("common.retry")).clicked() {
                state.loader_game_versions.remove(&loader_kind);
                state.loader_game_versions_loading.insert(loader_kind);
                core.send(Command::LoadLoaderGameVersions(loader_kind));
            }
        });
    }

    // Keep the same compact width as the previous selector. The text input and
    // the suggestions panel share this exact width, so the dropdown never jumps
    // to the width of the whole modal.
    let picker_width = 250.0_f32.min(ui.available_width());
    let mut input_changed = false;
    let mut input_gained_focus = false;
    let mut toggle_requested = false;
    let field_stroke = if state.editor.version_picker_open {
        theme::accent()
    } else {
        theme::TEXT_MUTED
    };

    egui::Frame::new()
        .fill(theme::SURFACE_HI.gamma_multiply(0.55))
        .stroke(egui::Stroke::new(1.0, field_stroke))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(8, 1))
        .show(ui, |field| {
            let content_width = (picker_width - 18.0).max(80.0);
            field.set_min_width(content_width);
            field.set_max_width(content_width);
            field.set_min_height(36.0);
            field.horizontal(|row| {
                row.spacing_mut().item_spacing.x = 0.0;
                let arrow_width = 24.0;
                let text_width = (row.available_width() - arrow_width).max(50.0);
                let response = row.add_sized(
                    egui::vec2(text_width, 36.0),
                    egui::TextEdit::singleline(&mut state.editor.version_input)
                        .align(egui::Align2::LEFT_CENTER)
                        .frame(egui::Frame::NONE)
                        // Explicit inner alignment keeps both the selected version and
                        // the placeholder centered vertically inside the 36px field.
                        .align(egui::Align2::LEFT_CENTER)
                        .margin(egui::vec2(0.0, 0.0))
                        .desired_width(text_width)
                        .hint_text(crate::i18n::tr("editor.version_hint")),
                );
                input_changed = response.changed();
                input_gained_focus = response.gained_focus();

                // Paint the chevron instead of relying on a font glyph. Some systems
                // do not have this character and render it as a black square.
                let (arrow_rect, arrow_response) =
                    row.allocate_exact_size(egui::vec2(arrow_width, 36.0), egui::Sense::click());
                let center = arrow_rect.center();
                let stroke = egui::Stroke::new(1.6, theme::TEXT_MUTED);
                let direction = if state.editor.version_picker_open {
                    -1.0
                } else {
                    1.0
                };
                row.painter().line_segment(
                    [
                        egui::pos2(center.x - 4.0, center.y - direction * 1.5),
                        egui::pos2(center.x, center.y + direction * 2.5),
                    ],
                    stroke,
                );
                row.painter().line_segment(
                    [
                        egui::pos2(center.x, center.y + direction * 2.5),
                        egui::pos2(center.x + 4.0, center.y - direction * 1.5),
                    ],
                    stroke,
                );
                if arrow_response.clicked() {
                    toggle_requested = true;
                }
            });
        });

    // Focusing the field opens the full list. Once the user starts typing, the
    // same field becomes the filter and narrows the list below it.
    if input_gained_focus && !state.editor.version_picker_open {
        state.editor.version_filter.clear();
        state.editor.version_picker_open = true;
    }
    if input_changed {
        state.editor.version_filter = state.editor.version_input.trim().to_owned();
        state.editor.version_picker_open = true;
    }
    if toggle_requested {
        if state.editor.version_picker_open {
            state.editor.version_picker_open = false;
            state.editor.version_filter.clear();
            state.editor.version_input = state.editor.draft.version.clone();
        } else {
            state.editor.version_filter.clear();
            state.editor.version_picker_open = true;
        }
    }

    if state.editor.version_picker_open {
        egui::Frame::new()
            .fill(theme::SURFACE_HI.gamma_multiply(0.55))
            .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::same(5))
            .show(ui, |menu| {
                let menu_width = (picker_width - 10.0).max(80.0);
                menu.set_min_width(menu_width);
                menu.set_max_width(menu_width);

                let query = state.editor.version_filter.trim().to_lowercase();
                let supported_set: Option<HashSet<&str>> = match loader_kind {
                    LoaderKind::Vanilla => None,
                    _ => state
                        .loader_game_versions
                        .get(&loader_kind)
                        .and_then(|r| r.as_ref().ok())
                        .map(|list| list.iter().map(String::as_str).collect()),
                };
                let versions: Vec<(String, VersionKind)> = if loader_kind == LoaderKind::Horizon {
                    state
                        .loader_game_versions
                        .get(&LoaderKind::Horizon)
                        .and_then(|r| r.as_ref().ok())
                        .into_iter()
                        .flatten()
                        .filter(|id| query.is_empty() || id.to_lowercase().contains(&query))
                        .map(|id| (id.clone(), VersionKind::Release))
                        .collect()
                } else {
                    state
                        .versions
                        .iter()
                        .filter(|version| {
                            (version.kind == VersionKind::Release || state.editor.snapshots)
                                && supported_set
                                    .as_ref()
                                    .is_none_or(|set| set.contains(version.id.as_str()))
                                && (query.is_empty() || version.id.to_lowercase().contains(&query))
                        })
                        .map(|version| (version.id.clone(), version.kind))
                        .collect()
                };

                menu.set_min_height(220.0);
                egui::ScrollArea::vertical()
                    .max_height(220.0)
                    .min_scrolled_height(220.0)
                    .auto_shrink([false, false])
                    .show(menu, |list| {
                        list.set_min_width(menu_width);
                        list.set_min_height(220.0);
                        if versions.is_empty() {
                            list.label(
                                egui::RichText::new(crate::i18n::tr("editor.no_matching_versions"))
                                    .weak(),
                            );
                        }
                        for (version_id, kind) in versions {
                            let is_selected = state.editor.draft.version == version_id;
                            let label = match kind {
                                VersionKind::Release => version_id.clone(),
                                VersionKind::Snapshot => crate::i18n::tr("editor.version_snapshot")
                                    .replace("{name}", &version_id),
                                VersionKind::OldBeta => crate::i18n::tr("editor.version_old_beta")
                                    .replace("{name}", &version_id),
                                VersionKind::OldAlpha => {
                                    crate::i18n::tr("editor.version_old_alpha")
                                        .replace("{name}", &version_id)
                                }
                            };
                            if list.selectable_label(is_selected, label).clicked() {
                                state.editor.draft.version = version_id.clone();
                                state.editor.version_input = version_id;
                                state.editor.version_filter.clear();
                                state.editor.version_picker_open = false;
                            }
                        }
                    });

                if loader_kind != LoaderKind::Horizon {
                    menu.separator();
                    menu.checkbox(
                        &mut state.editor.snapshots,
                        crate::i18n::tr("editor.show_snapshots"),
                    );
                }
            });
    }

    if loader_kind != LoaderKind::Vanilla
        && let Some(Ok(supported)) = state.loader_game_versions.get(&loader_kind)
    {
        let current = state.editor.draft.version.trim().to_owned();
        if !current.is_empty() && !supported.iter().any(|v| v == &current) {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|warn| {
                warn.colored_label(
                    theme::WARNING,
                    crate::i18n::tr("editor.version_unsupported").replace("{version}", &current),
                );
                if let Some(first) = supported.first().cloned()
                    && warn
                        .small_button(
                            crate::i18n::tr("editor.use_version").replace("{name}", &first),
                        )
                        .clicked()
                {
                    state.editor.draft.version = first.clone();
                    state.editor.version_input = first;
                }
            });
        }
    }

    // Enter accepts a manually typed version; Escape collapses the suggestions.
    if state.editor.version_picker_open
        && ui.input(|input| {
            input.key_pressed(egui::Key::Enter) || input.key_pressed(egui::Key::Escape)
        })
    {
        if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
            state.editor.draft.version = state.editor.version_input.trim().to_owned();
        } else {
            state.editor.version_input = state.editor.draft.version.clone();
        }
        state.editor.version_picker_open = false;
        state.editor.version_filter.clear();
    }
}

fn draw_loader_picker(
    ui: &mut egui::Ui,
    state: &mut State,
    icons: &std::collections::HashMap<String, egui::TextureHandle>,
    _core: &Core,
) {
    let current = state.editor.draft.loader.kind();
    ui.label(egui::RichText::new(crate::i18n::tr("editor.loader_label")).strong());
    ui.horizontal_wrapped(|row| {
        row.spacing_mut().item_spacing.x = 8.0;
        for (kind, name) in [
            (
                LoaderKind::Vanilla,
                crate::i18n::tr("editor.loader_vanilla"),
            ),
            (LoaderKind::Fabric, crate::i18n::tr("editor.loader_fabric")),
            (
                LoaderKind::NeoForge,
                crate::i18n::tr("editor.loader_neoforge"),
            ),
            (LoaderKind::Forge, crate::i18n::tr("editor.loader_forge")),
            (
                LoaderKind::Horizon,
                crate::i18n::tr("editor.loader_horizon"),
            ),
        ] {
            draw_loader_choice(
                row,
                &name,
                loader_brand_key(&name),
                current == kind,
                icons,
                || {
                    state.editor.draft.loader = match kind {
                        LoaderKind::Vanilla => Loader::Vanilla,
                        LoaderKind::Fabric => Loader::Fabric {
                            version: String::new(),
                        },
                        LoaderKind::Forge => Loader::Forge {
                            version: String::new(),
                        },
                        LoaderKind::NeoForge => Loader::NeoForge {
                            version: String::new(),
                        },
                        LoaderKind::Horizon => Loader::Horizon,
                    };
                    if kind == LoaderKind::Horizon {
                        state.editor.tab = EditorTab::General;
                    }
                    if kind != LoaderKind::Vanilla
                        && !state.loader_game_versions.contains_key(&kind)
                        && !state.loader_game_versions_loading.contains(&kind)
                    {
                        state.loader_game_versions_loading.insert(kind);
                        _core.send(Command::LoadLoaderGameVersions(kind));
                    }
                },
            );
        }
    });
    if current == LoaderKind::Horizon {
        ui.add_space(8.0);
        egui::Frame::new()
            .fill(theme::BG)
            .stroke(egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.45)))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(12))
            .show(ui, |box_ui| {
                box_ui.set_min_width(box_ui.available_width());
                box_ui.label(
                    egui::RichText::new(crate::i18n::tr("editor.horizon_note"))
                        .size(12.5)
                        .color(theme::accent()),
                );
                box_ui.add_space(4.0);
                box_ui.label(
                    egui::RichText::new(crate::i18n::tr("editor.horizon_path_label"))
                        .weak()
                        .size(11.5),
                );
                box_ui.add_space(4.0);
                box_ui.horizontal(|row| {
                    let mut path_buf = state
                        .editor
                        .draft
                        .horizon_binary_path
                        .as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    let w = (row.available_width() - 96.0).max(160.0);
                    if row
                        .add_sized(
                            [w, 32.0],
                            egui::TextEdit::singleline(&mut path_buf)
                                .align(egui::Align2::LEFT_CENTER)
                                .hint_text(crate::i18n::tr("editor.horizon_path_hint")),
                        )
                        .changed()
                    {
                        state.editor.draft.horizon_binary_path = if path_buf.trim().is_empty() {
                            None
                        } else {
                            Some(PathBuf::from(path_buf.trim()))
                        };
                    }
                    if row.button(crate::i18n::tr("editor.browse")).clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_file()
                    {
                        state.editor.draft.horizon_binary_path = Some(path);
                    }
                });
            });
    }
}

fn draw_loader_choice(
    ui: &mut egui::Ui,
    name: &str,
    icon_key: &str,
    selected: bool,
    icons: &std::collections::HashMap<String, egui::TextureHandle>,
    on_click: impl FnOnce(),
) {
    let label = egui::WidgetText::from(egui::RichText::new(name).strong().size(13.0)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        220.0,
        egui::TextStyle::Button,
    );
    let height = 34.0;
    let width = (20.0 + 17.0 + 8.0 + label.size().x).ceil();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let hover_t = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.12,
    );
    let base_fill = if selected {
        theme::accent().gamma_multiply(0.18)
    } else {
        theme::SURFACE_HI
    };
    let hover_fill = theme::darken(base_fill, 0.82);
    let fill = theme::mix(base_fill, hover_fill, hover_t);
    let base_stroke = if selected {
        theme::accent()
    } else {
        theme::SURFACE_HI
    };
    let hover_stroke = if selected {
        theme::accent()
    } else {
        theme::accent().gamma_multiply(0.55)
    };
    let stroke = theme::mix(base_stroke, hover_stroke, hover_t);
    let rounding = egui::CornerRadius::same(8);
    ui.painter().rect_filled(rect, rounding, fill);
    ui.painter().rect_stroke(
        rect,
        rounding,
        egui::Stroke::new(1.0, stroke),
        egui::StrokeKind::Inside,
    );
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(rect.left() + 10.0, rect.center().y - 8.5),
        egui::vec2(17.0, 17.0),
    );
    paint_loader_icon_at(ui, icon_rect, icon_key, icons);
    let text_color = if selected {
        theme::accent()
    } else {
        egui::Color32::from_rgb(245, 247, 250)
    };
    ui.painter().galley(
        egui::pos2(
            icon_rect.right() + 8.0,
            rect.center().y - label.size().y * 0.5,
        ),
        label,
        text_color,
    );
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        on_click();
    }
}

fn loader_version(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let kind = state.editor.draft.loader.kind();
    if matches!(kind, LoaderKind::Vanilla | LoaderKind::Horizon)
        || state.editor.draft.version.is_empty()
    {
        return;
    }
    let game_version = state.editor.draft.version.clone();
    let loader_version = match &mut state.editor.draft.loader {
        Loader::Fabric { version } | Loader::Forge { version } | Loader::NeoForge { version } => {
            version
        }
        Loader::Vanilla | Loader::Horizon => return,
    };
    let key = (kind, game_version.clone());
    match state.loaders.get(&key) {
        None => {
            state.loaders.insert(key, Err(String::new()));
            core.send(Command::LoadLoaders {
                game_version,
                loader: kind,
            });
        }
        Some(Err(error)) if error.is_empty() => {
            ui.horizontal(|row| {
                row.spinner();
                row.label(
                    crate::i18n::tr("editor.loading_loader_versions")
                        .replace("{loader}", &format!("{kind:?}")),
                );
            });
        }
        Some(Err(error)) => {
            ui.colored_label(theme::ERROR, error);
            if ui
                .button(crate::i18n::tr("editor.retry_loader_versions"))
                .clicked()
            {
                state.loaders.remove(&key);
            }
        }
        Some(Ok(list)) if list.is_empty() => {
            ui.label(
                crate::i18n::tr("editor.loader_unsupported_version")
                    .replace("{loader}", &format!("{kind:?}")),
            );
        }
        Some(Ok(list)) => {
            if !list.iter().any(|item| item.version == *loader_version) {
                let best = list
                    .iter()
                    .find(|item| item.recommended)
                    .unwrap_or(&list[0]);
                *loader_version = best.version.clone();
            }
            ui.label(egui::RichText::new(crate::i18n::tr("editor.loader_version_label")).strong());
            let selected = list
                .iter()
                .find(|item| item.version == *loader_version)
                .map(|item| {
                    if item.recommended {
                        crate::i18n::tr("editor.loader_version_stable")
                            .replace("{name}", &item.version)
                    } else {
                        item.version.clone()
                    }
                })
                .unwrap_or_else(|| loader_version.clone());
            egui::ComboBox::from_id_salt("create-instance-loader-version")
                .selected_text(selected)
                .width(260.0)
                .truncate()
                .show_ui(ui, |menu| {
                    for item in list {
                        let label = if item.recommended {
                            crate::i18n::tr("editor.loader_version_stable")
                                .replace("{name}", &item.version)
                        } else if let Some(channel) = &item.channel {
                            format!("{} · {channel}", item.version)
                        } else {
                            item.version.clone()
                        };
                        menu.selectable_value(loader_version, item.version.clone(), label);
                    }
                });
        }
    }
}

fn draw_instance_memory_slider(ui: &mut egui::Ui, value_mb: &mut u32, max_memory_mb: u32) -> bool {
    const MIN_MB: u32 = 1024;
    let previous_value = *value_mb;
    const STEP_MB: u32 = 1024;
    let maximum = max_memory_mb.max(MIN_MB);
    let steps = maximum.saturating_sub(MIN_MB) / STEP_MB;
    let aligned_maximum = MIN_MB + steps * STEP_MB;
    *value_mb = (*value_mb).clamp(MIN_MB, aligned_maximum);

    // Allocate the entire available content width instead of relying on the
    // default intrinsic width of egui::Slider (which can leave empty space).
    let width = ui.available_width().max(1.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 54.0), egui::Sense::click_and_drag());

    let track_left = rect.left() + 12.0;
    let track_right = (rect.right() - 12.0).max(track_left + 1.0);
    let track_width = track_right - track_left;
    let center_y = rect.top() + 17.0;

    if (response.clicked() || response.dragged()) && steps > 0 {
        if let Some(pointer) = response.interact_pointer_pos() {
            let ratio = ((pointer.x - track_left) / track_width).clamp(0.0, 1.0);
            let selected_step = (ratio * steps as f32).round() as u32;
            *value_mb = MIN_MB + selected_step * STEP_MB;
        }
    }

    let ratio = if steps == 0 {
        0.0
    } else {
        (*value_mb - MIN_MB) as f32 / (aligned_maximum - MIN_MB) as f32
    };
    let knob_x = track_left + ratio * track_width;
    let track_rect = egui::Rect::from_min_max(
        egui::pos2(track_left, center_y - 5.0),
        egui::pos2(track_right, center_y + 5.0),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        track_rect,
        egui::CornerRadius::same(6),
        egui::Color32::from_rgb(76, 84, 96),
    );
    painter.rect_filled(
        egui::Rect::from_min_max(
            egui::pos2(track_left, center_y - 5.0),
            egui::pos2(knob_x.max(track_left + 1.0), center_y + 5.0),
        ),
        egui::CornerRadius::same(6),
        theme::accent(),
    );

    if steps > 0 && steps <= 24 {
        for step in 0..=steps {
            let x = track_left + track_width * step as f32 / steps as f32;
            painter.line_segment(
                [egui::pos2(x, center_y - 8.0), egui::pos2(x, center_y + 8.0)],
                egui::Stroke::new(1.0, egui::Color32::from_white_alpha(105)),
            );
        }
    }

    let knob = egui::pos2(knob_x, center_y);
    painter.circle_filled(knob, 12.0, egui::Color32::from_rgb(18, 20, 24));
    painter.circle_filled(knob, 10.0, egui::Color32::from_rgb(248, 250, 252));
    painter.circle_stroke(knob, 10.0, egui::Stroke::new(2.5, theme::accent()));
    painter.circle_filled(knob, 4.0, theme::accent());

    painter.text(
        egui::pos2(track_left, rect.bottom() - 1.0),
        egui::Align2::LEFT_BOTTOM,
        "1 GB",
        egui::FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );
    painter.text(
        egui::pos2(track_right, rect.bottom() - 1.0),
        egui::Align2::RIGHT_BOTTOM,
        format!("{} GB", aligned_maximum / 1024),
        egui::FontId::proportional(11.0),
        theme::TEXT_MUTED,
    );

    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    response.on_hover_text(format!("{} MB", *value_mb));
    *value_mb != previous_value
}

fn memory_settings(ui: &mut egui::Ui, state: &mut State) {
    let max_memory = max_instance_memory_mb();
    let previous_memory = state.editor.draft.memory_mb;
    state.editor.draft.memory_mb = previous_memory.clamp(1024, max_memory);
    if state.editor.memory_input.is_empty() || state.editor.draft.memory_mb != previous_memory {
        state.editor.memory_input = state.editor.draft.memory_mb.to_string();
    }
    ui.label(egui::RichText::new(crate::i18n::tr("editor.allocated_ram")).strong());
    // Put the slider and exact MB input on one horizontal line. The slider is
    // slightly narrower to reserve a stable column for manual memory entry.
    ui.horizontal(|row| {
        row.spacing_mut().item_spacing.x = 12.0;
        let input_group_width = 124.0;
        let slider_width = (row.available_width() - input_group_width - 12.0).max(140.0);

        row.allocate_ui_with_layout(
            egui::vec2(slider_width, 54.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |slider| {
                if draw_instance_memory_slider(
                    slider,
                    &mut state.editor.draft.memory_mb,
                    max_memory,
                ) {
                    state.editor.memory_input = state.editor.draft.memory_mb.to_string();
                }
            },
        );

        row.allocate_ui_with_layout(
            egui::vec2(input_group_width, 54.0),
            egui::Layout::top_down(egui::Align::Min),
            |field| {
                // Align the input's vertical center with the slider track itself;
                // the slider's GB end labels sit lower in its 54 px control area.
                field.add_space(2.0);
                field.horizontal(|line| {
                    line.spacing_mut().item_spacing.x = 6.0;
                    let response = line.add_sized(
                        egui::vec2(92.0, 30.0),
                        egui::TextEdit::singleline(&mut state.editor.memory_input)
                            .align(egui::Align2::LEFT_CENTER)
                            .hint_text("MB"),
                    );
                    line.label(egui::RichText::new("MB").weak().small());

                    if response.changed() {
                        let digits: String = state
                            .editor
                            .memory_input
                            .chars()
                            .filter(char::is_ascii_digit)
                            .collect();
                        state.editor.memory_input = digits;
                    }
                    if let Ok(value) = state.editor.memory_input.parse::<u32>() {
                        let clamped = value.clamp(1024, max_memory);
                        state.editor.draft.memory_mb = clamped;
                        if response.lost_focus() {
                            state.editor.memory_input = clamped.to_string();
                        }
                    }
                });
            },
        );
    });

    ui.label(
        egui::RichText::new(
            crate::i18n::tr("editor.max_memory_info")
                .replace("{max}", &max_memory.to_string())
                .replace("{reserved}", "2048"),
        )
        .weak()
        .size(11.5),
    );
}

fn java_settings(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let candidates = detected_java();
    let managed = core.installed_java_runtimes();

    ui.label(
        egui::RichText::new(crate::i18n::tr("editor.java_defaults_note"))
            .weak()
            .size(12.0),
    );
    ui.add_space(8.0);

    // 1. Java executable
    ui.label(egui::RichText::new(crate::i18n::tr("editor.java_executable")).strong());
    ui.horizontal(|row| {
        let default_label = crate::i18n::tr("editor.java_default");
        let selected_text = state
            .editor
            .draft
            .java_path
            .as_ref()
            .map(|p| {
                if let Some((comp, _)) = managed.iter().find(|(_, mp)| mp == p) {
                    stl_core::format_java_runtime_name(comp)
                } else {
                    p.display().to_string()
                }
            })
            .unwrap_or_else(|| default_label.to_owned());
        egui::ComboBox::from_id_salt("instance-java-path")
            .selected_text(selected_text)
            .width((row.available_width() - 110.0).max(180.0))
            .truncate()
            .show_ui(row, |menu| {
                if menu
                    .selectable_label(state.editor.draft.java_path.is_none(), default_label)
                    .clicked()
                {
                    state.editor.draft.java_path = None;
                }
                if !managed.is_empty() {
                    menu.separator();
                    menu.label(
                        egui::RichText::new(crate::i18n::tr("editor.java_downloaded_runtimes"))
                            .weak()
                            .small(),
                    );
                    for (comp, path) in &managed {
                        if ui::selectable_truncated(
                            menu,
                            state.editor.draft.java_path.as_ref() == Some(path),
                            stl_core::format_java_runtime_name(comp),
                        )
                        .on_hover_text(path.display().to_string())
                        .clicked()
                        {
                            state.editor.draft.java_path = Some(path.clone());
                        }
                    }
                }
                if !candidates.is_empty() {
                    menu.separator();
                    menu.label(
                        egui::RichText::new(crate::i18n::tr("editor.java_system"))
                            .weak()
                            .small(),
                    );
                    for candidate in candidates {
                        let path = candidate.display().to_string();
                        if ui::selectable_truncated(
                            menu,
                            state.editor.draft.java_path.as_ref() == Some(candidate),
                            path.clone(),
                        )
                        .on_hover_text(path)
                        .clicked()
                        {
                            state.editor.draft.java_path = Some(candidate.clone());
                        }
                    }
                }
            });
        if row.button(crate::i18n::tr("editor.browse")).clicked()
            && let Some(path) = rfd::FileDialog::new().pick_file()
        {
            state.editor.draft.java_path = Some(path);
        }
    });

    ui.add_space(10.0);

    // 2. Virtual Machine (VM)
    ui.label(egui::RichText::new(crate::i18n::tr("editor.java_vm")).strong());
    let vm_default_label =
        crate::i18n::tr("editor.default_value").replace("{name}", &state.settings.java_vm);
    let vm_selected_label = match state.editor.draft.java_vm.as_deref() {
        Some("hotspot") => "HotSpot".to_owned(),
        Some("openj9") => "OpenJ9".to_owned(),
        Some("graalvm") => "GraalVM".to_owned(),
        _ => vm_default_label.clone(),
    };
    egui::ComboBox::from_id_salt("instance-java-vm")
        .selected_text(vm_selected_label)
        .width(240.0)
        .truncate()
        .show_ui(ui, |menu| {
            menu.selectable_value(&mut state.editor.draft.java_vm, None, vm_default_label);
            menu.selectable_value(
                &mut state.editor.draft.java_vm,
                Some("hotspot".into()),
                "HotSpot",
            );
            menu.selectable_value(
                &mut state.editor.draft.java_vm,
                Some("openj9".into()),
                "OpenJ9",
            );
            menu.selectable_value(
                &mut state.editor.draft.java_vm,
                Some("graalvm".into()),
                "GraalVM",
            );
        });

    ui.add_space(10.0);

    // 3. Garbage Collector (GC) with Java version / VM compatibility checks
    let effective_vm = state
        .editor
        .draft
        .java_vm
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&state.settings.java_vm)
        .to_owned();
    let effective_java_ver = state
        .editor
        .draft
        .java_path
        .as_deref()
        .and_then(stl_core::infer_java_major_from_path)
        .or_else(|| {
            let s = state.settings.default_java_path.trim();
            (!s.is_empty())
                .then(|| std::path::Path::new(s))
                .and_then(stl_core::infer_java_major_from_path)
        })
        .unwrap_or(state.settings.java_version);
    let effective_gc = state
        .editor
        .draft
        .gc
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&state.settings.default_gc)
        .to_owned();
    let gc_compat =
        stl_core::check_gc_compatibility(&effective_gc, effective_java_ver, &effective_vm);

    ui.label(egui::RichText::new(crate::i18n::tr("editor.java_gc")).strong());
    let gc_default_label =
        crate::i18n::tr("editor.default_value").replace("{name}", &state.settings.default_gc);
    let gc_selected_label = match state.editor.draft.gc.as_deref() {
        Some(id) => stl_core::GC_OPTIONS
            .iter()
            .find(|(opt_id, _, _)| *opt_id == id)
            .map(|(opt_id, _, _)| crate::i18n::tr(gc_option_key(opt_id)))
            .unwrap_or_else(|| id.to_owned()),
        None => gc_default_label.clone(),
    };
    egui::ComboBox::from_id_salt("instance-gc")
        .selected_text(gc_selected_label)
        .width(260.0)
        .truncate()
        .show_ui(ui, |menu| {
            menu.selectable_value(&mut state.editor.draft.gc, None, gc_default_label);
            menu.separator();
            for (id, _, _) in stl_core::GC_OPTIONS {
                let compat =
                    stl_core::check_gc_compatibility(id, effective_java_ver, &effective_vm);
                let label = crate::i18n::tr(gc_option_key(id));
                if let Err(reason) = compat {
                    menu.add_enabled_ui(false, |m| {
                        let _ = m
                            .selectable_label(false, label)
                            .on_disabled_hover_text(reason);
                    });
                } else {
                    menu.selectable_value(
                        &mut state.editor.draft.gc,
                        Some((*id).to_owned()),
                        label,
                    );
                }
            }
        });
    if let Err(reason) = gc_compat {
        ui.label(
            egui::RichText::new(
                crate::i18n::tr("editor.gc_incompatible")
                    .replace("{version}", &effective_java_ver.to_string())
                    .replace("{vm}", &effective_vm)
                    .replace("{reason}", &reason),
            )
            .color(theme::WARNING)
            .size(11.5),
        );
    }

    ui.add_space(10.0);

    // 4. Runner / Wrapper command
    ui.label(egui::RichText::new(crate::i18n::tr("editor.java_runner")).strong());
    let mut wrapper_buf = state
        .editor
        .draft
        .wrapper_command
        .clone()
        .unwrap_or_default();
    let wrapper_hint = if !state.settings.default_wrapper_command.trim().is_empty() {
        format!(
            "{}: {}",
            crate::i18n::tr("editor.default"),
            state.settings.default_wrapper_command.trim()
        )
    } else {
        "gamemoderun / mangohud / prime-run".to_owned()
    };
    if ui
        .add(
            egui::TextEdit::singleline(&mut wrapper_buf)
                .align(egui::Align2::LEFT_CENTER)
                .hint_text(wrapper_hint)
                .desired_width(f32::INFINITY),
        )
        .changed()
    {
        state.editor.draft.wrapper_command = if wrapper_buf.trim().is_empty() {
            None
        } else {
            Some(wrapper_buf)
        };
    }

    ui.add_space(10.0);

    // 5. Extra JVM arguments
    ui.label(egui::RichText::new(crate::i18n::tr("editor.java_extra_args")).strong());
    ui.add(
        egui::TextEdit::singleline(&mut state.editor.draft.jvm_args)
            .align(egui::Align2::LEFT_CENTER)
            .hint_text("-Dsome.flag=true …")
            .desired_width(f32::INFINITY),
    );
}

fn window_settings(ui: &mut egui::Ui, state: &mut State) {
    ui.label(egui::RichText::new(crate::i18n::tr("editor.game_window")).strong());
    ui.horizontal(|row| {
        row.label(crate::i18n::tr("editor.resolution"));
        let width = row.add_sized(
            egui::vec2(90.0, 34.0),
            egui::TextEdit::singleline(&mut state.editor.width_input)
                .align(egui::Align2::LEFT_CENTER)
                .hint_text("1280"),
        );
        row.label("×");
        let height = row.add_sized(
            egui::vec2(90.0, 34.0),
            egui::TextEdit::singleline(&mut state.editor.height_input)
                .align(egui::Align2::LEFT_CENTER)
                .hint_text("720"),
        );
        if width.changed() {
            let digits: String = state
                .editor
                .width_input
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            state.editor.width_input = digits;
        }
        if let Ok(value) = state.editor.width_input.parse::<u32>() {
            let clamped = value.clamp(640, 7680);
            state.editor.draft.window_width = clamped;
            if width.lost_focus() {
                state.editor.width_input = clamped.to_string();
            }
        }
        if height.changed() {
            let digits: String = state
                .editor
                .height_input
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            state.editor.height_input = digits;
        }
        if let Ok(value) = state.editor.height_input.parse::<u32>() {
            let clamped = value.clamp(480, 4320);
            state.editor.draft.window_height = clamped;
            if height.lost_focus() {
                state.editor.height_input = clamped.to_string();
            }
        }
        row.checkbox(
            &mut state.editor.draft.fullscreen,
            crate::i18n::tr("editor.fullscreen"),
        );
    });
}

pub(super) fn detected_java() -> &'static [PathBuf] {
    static DETECTED: OnceLock<Vec<PathBuf>> = OnceLock::new();
    DETECTED.get_or_init(|| {
        let mut paths = Vec::new();
        let mut seen = HashSet::new();
        let mut push_unique = |candidate: PathBuf| {
            if candidate.is_file() {
                let identity = candidate
                    .canonicalize()
                    .unwrap_or_else(|_| candidate.clone());
                if seen.insert(identity) {
                    paths.push(candidate);
                }
            }
        };
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                push_unique(dir.join(if cfg!(windows) { "java.exe" } else { "java" }));
            }
        }
        #[cfg(target_os = "linux")]
        if let Ok(entries) = std::fs::read_dir("/usr/lib/jvm") {
            for entry in entries.flatten() {
                push_unique(entry.path().join("bin/java"));
            }
        }
        #[cfg(target_os = "macos")]
        {
            if let Ok(entries) = std::fs::read_dir("/Library/Java/JavaVirtualMachines") {
                for entry in entries.flatten() {
                    push_unique(entry.path().join("Contents/Home/bin/java"));
                }
            }
            for brew_root in ["/opt/homebrew/opt", "/usr/local/opt"] {
                if let Ok(entries) = std::fs::read_dir(brew_root) {
                    for entry in entries.flatten() {
                        if entry.file_name().to_string_lossy().starts_with("openjdk") {
                            push_unique(entry.path().join("bin/java"));
                        }
                    }
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            if let Some(program_files) = std::env::var_os("ProgramFiles").map(PathBuf::from) {
                for vendor in ["Java", "Eclipse Adoptium", "Microsoft"] {
                    let root = program_files.join(vendor);
                    if let Ok(entries) = std::fs::read_dir(root) {
                        for entry in entries.flatten() {
                            push_unique(entry.path().join("bin/java.exe"));
                        }
                    }
                }
            }
        }
        if let Some(home) = std::env::var_os("JAVA_HOME") {
            let executable = if cfg!(windows) { "java.exe" } else { "java" };
            push_unique(PathBuf::from(home).join("bin").join(executable));
        }
        paths
    })
}

pub(super) fn max_instance_memory_mb() -> u32 {
    static TOTAL_MEMORY_MB: OnceLock<u32> = OnceLock::new();
    let total = *TOTAL_MEMORY_MB.get_or_init(detect_total_memory_mb);
    // Keep the maximum aligned to the same 1024 MB increments as the slider.
    (total.saturating_sub(2048) / 1024 * 1024).max(1024)
}

fn detect_total_memory_mb() -> u32 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(contents) = std::fs::read_to_string("/proc/meminfo") {
            if let Some(kb) = contents.lines().find_map(|line| {
                line.strip_prefix("MemTotal:")
                    .and_then(|value| value.split_whitespace().next())
                    .and_then(|value| value.parse::<u64>().ok())
            }) {
                return (kb / 1024).min(u32::MAX as u64) as u32;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = ProcessCommand::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
        {
            if output.status.success() {
                if let Ok(bytes) = String::from_utf8_lossy(&output.stdout)
                    .trim()
                    .parse::<u64>()
                {
                    return (bytes / 1024 / 1024).min(u32::MAX as u64) as u32;
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        #[repr(C)]
        struct MemoryStatusEx {
            dw_length: u32,
            dw_memory_load: u32,
            ull_total_phys: u64,
            ull_avail_phys: u64,
            ull_total_page_file: u64,
            ull_avail_page_file: u64,
            ull_total_virtual: u64,
            ull_avail_virtual: u64,
            ull_avail_extended_virtual: u64,
        }

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
        }

        let mut status = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
        if ok != 0 && status.ull_total_phys > 0 {
            return (status.ull_total_phys / 1024 / 1024).min(u32::MAX as u64) as u32;
        }
    }
    8192
}

fn loader_brand_key(name: &str) -> &'static str {
    match name {
        "Fabric" => "fabric",
        "Forge" => "forge",
        "NeoForge" => "neoforge",
        "Horizon (Rust)" => "horizon",
        _ => "",
    }
}

fn gc_option_key(id: &str) -> &'static str {
    match id {
        "auto" => "editor.gc_auto",
        "g1gc" => "editor.gc_g1gc",
        "zgc" => "editor.gc_zgc",
        "zgc_gen" => "editor.gc_zgc_gen",
        "shenandoah" => "editor.gc_shenandoah",
        "parallel" => "editor.gc_parallel",
        "serial" => "editor.gc_serial",
        "cms" => "editor.gc_cms",
        _ => "editor.gc_auto",
    }
}

fn paint_loader_icon_at(
    ui: &egui::Ui,
    rect: egui::Rect,
    key: &str,
    icons: &std::collections::HashMap<String, egui::TextureHandle>,
) {
    let size = rect.width().min(rect.height());
    if key == "horizon" {
        let c = rect.center();
        let r = size * 0.42;
        let p = ui.painter();
        // Minimal rising-sun horizon emblem in Rust amber.
        p.circle_filled(
            egui::pos2(c.x, c.y + r * 0.15),
            r * 0.62,
            egui::Color32::from_rgb(245, 130, 50),
        );
        p.line_segment(
            [
                egui::pos2(c.x - r, c.y + r * 0.25),
                egui::pos2(c.x + r, c.y + r * 0.25),
            ],
            egui::Stroke::new(1.8, egui::Color32::from_rgb(255, 224, 150)),
        );
        p.line_segment(
            [
                egui::pos2(c.x - r * 0.65, c.y + r * 0.62),
                egui::pos2(c.x + r * 0.65, c.y + r * 0.62),
            ],
            egui::Stroke::new(1.2, egui::Color32::from_rgb(245, 130, 50)),
        );
        return;
    }
    if key.is_empty() || key == "vanilla" {
        ui.painter().circle_stroke(
            rect.center(),
            size * 0.34,
            egui::Stroke::new(1.2, theme::TEXT_MUTED),
        );
        return;
    }
    if let Some(texture) = icons.get(&format!("loader:{}", key.to_lowercase())) {
        egui::Image::new((texture.id(), rect.size()))
            .fit_to_exact_size(rect.size())
            .paint_at(ui, rect);
    }
}

fn discover_external_instances() -> (Vec<ExternalInstanceCandidate>, Option<String>) {
    let mut roots: Vec<(PathBuf, &'static str)> = Vec::new();
    let mut modrinth_app_dirs: Vec<PathBuf> = Vec::new();

    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
            roots.push((appdata.join("PrismLauncher/instances"), "Prism Launcher"));
            let current = appdata.join("ModrinthApp");
            roots.push((current.join("profiles"), "Modrinth App"));
            modrinth_app_dirs.push(current);
            let legacy = appdata.join("com.modrinth.theseus");
            roots.push((legacy.join("profiles"), "Modrinth App"));
            modrinth_app_dirs.push(legacy);
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            roots.push((local.join("PrismLauncher/instances"), "Prism Launcher"));
            // Some packaged Modrinth App builds keep the data directory under
            // LocalAppData even though the documented default is Roaming.
            for name in ["ModrinthApp", "com.modrinth.theseus"] {
                modrinth_app_dirs.push(local.join(name));
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            roots.push((
                home.join(".local/share/PrismLauncher/instances"),
                "Prism Launcher",
            ));
            roots.push((
                home.join(".var/app/org.prismlauncher.PrismLauncher/data/PrismLauncher/instances"),
                "Prism Launcher",
            ));
            roots.push((
                home.join(".local/share/MultiMC/instances"),
                "Prism Launcher",
            ));
            let data_dir = std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".local/share"));
            let current = data_dir.join("ModrinthApp");
            roots.push((current.join("profiles"), "Modrinth App"));
            modrinth_app_dirs.push(current);
            let legacy = data_dir.join("com.modrinth.theseus");
            roots.push((legacy.join("profiles"), "Modrinth App"));
            modrinth_app_dirs.push(legacy);

            // Flatpak installations store app data in the sandbox-specific
            // directory while retaining the same ModrinthApp/app.db layout.
            for flatpak_id in ["com.modrinth.ModrinthApp", "com.modrinth.ModrinthApp.Beta"] {
                let sandbox = home.join(".var/app").join(flatpak_id).join("data");
                for name in ["ModrinthApp", "com.modrinth.theseus"] {
                    let app_dir = sandbox.join(name);
                    roots.push((app_dir.join("profiles"), "Modrinth App"));
                    modrinth_app_dirs.push(app_dir);
                }
            }
        }
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
            roots.push((xdg.join("PrismLauncher/instances"), "Prism Launcher"));
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            roots.push((
                home.join("Library/Application Support/PrismLauncher/instances"),
                "Prism Launcher",
            ));
            let current = home.join("Library/Application Support/ModrinthApp");
            roots.push((current.join("profiles"), "Modrinth App"));
            modrinth_app_dirs.push(current);
            let legacy = home.join("Library/Application Support/com.modrinth.theseus");
            roots.push((legacy.join("profiles"), "Modrinth App"));
            modrinth_app_dirs.push(legacy);
        }
    }

    let mut candidates = Vec::new();
    let mut seen = HashSet::new();

    // Prism and legacy Modrinth profiles store metadata beside the game folder.
    for (root, platform) in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let folder = entry.path();
            if !folder.is_dir() {
                continue;
            }
            let parsed = if folder.join("mmc-pack.json").is_file() {
                parse_prism_instance(&folder)
            } else if folder.join("profile.json").is_file() {
                parse_modrinth_profile(&folder)
            } else {
                continue;
            };
            let Some((name, version, loader)) = parsed else {
                continue;
            };
            let game_dir = detect_external_game_dir(&folder);
            let Ok(canonical_game_dir) = game_dir.canonicalize() else {
                continue;
            };
            // Modrinth keeps profile art in the application-wide app.db cache,
            // not necessarily inside profiles/<id>. Use the app-data directory
            // as the allowed root for Modrinth profiles so the validated icon
            // can be copied from caches/icons; Prism remains scoped as before.
            let profile_root = if platform == "Prism Launcher" {
                folder.parent().and_then(Path::parent).unwrap_or(&folder)
            } else if platform == "Modrinth App" {
                folder.parent().unwrap_or(&folder)
            } else {
                &folder
            };
            let Ok(allowed_root) = profile_root.canonicalize() else {
                continue;
            };
            if !seen.insert(canonical_game_dir.clone()) {
                continue;
            }
            let database_icon = if platform == "Modrinth App" {
                lookup_modrinth_icon_for_profile(profile_root, &folder, &name)
            } else {
                None
            };
            let icon_path = find_external_instance_icon(
                &folder,
                &game_dir,
                &allowed_root,
                database_icon.as_deref(),
            );
            candidates.push(ExternalInstanceCandidate {
                source_path: canonical_game_dir,
                allowed_root,
                icon_path,
                name,
                game_version: version,
                loader,
                platform: platform.to_owned(),
            });
        }
    }

    // Current Modrinth App builds keep profile metadata in app.db, not profile.json.
    // Open the database read-only; never change the user's launcher database.
    for app_dir in modrinth_app_dirs {
        for (profile_path, name, game_version, loader, database_icon) in
            parse_modrinth_database(&app_dir)
        {
            let instance_root = if profile_path.is_absolute() {
                profile_path
            } else {
                let direct = app_dir.join(&profile_path);
                if direct.is_dir() {
                    direct
                } else {
                    app_dir.join("profiles").join(profile_path)
                }
            };
            if !instance_root.is_dir() {
                continue;
            }
            let game_dir = detect_external_game_dir(&instance_root);
            let Ok(canonical_game_dir) = game_dir.canonicalize() else {
                continue;
            };
            let Ok(allowed_root) = app_dir.canonicalize() else {
                continue;
            };
            if !seen.insert(canonical_game_dir.clone()) {
                continue;
            }
            let icon_path = find_external_instance_icon(
                &instance_root,
                &game_dir,
                &allowed_root,
                database_icon.as_deref(),
            );
            candidates.push(ExternalInstanceCandidate {
                source_path: canonical_game_dir,
                allowed_root,
                icon_path,
                name,
                game_version,
                loader,
                platform: "Modrinth App".to_owned(),
            });
        }
    }

    if let Some(custom_dir) = std::env::var_os("MODRINTH_APP_DIR").map(PathBuf::from) {
        if custom_dir.is_dir() {
            for (profile_path, name, game_version, loader, database_icon) in
                parse_modrinth_database(&custom_dir)
            {
                let instance_root = if profile_path.is_absolute() {
                    profile_path
                } else {
                    let direct = custom_dir.join(&profile_path);
                    if direct.is_dir() {
                        direct
                    } else {
                        custom_dir.join("profiles").join(profile_path)
                    }
                };
                if !instance_root.is_dir() {
                    continue;
                }
                let game_dir = detect_external_game_dir(&instance_root);
                let Ok(canonical_game_dir) = game_dir.canonicalize() else {
                    continue;
                };
                let Ok(allowed_root) = custom_dir.canonicalize() else {
                    continue;
                };
                if !seen.insert(canonical_game_dir.clone()) {
                    continue;
                }
                let icon_path = find_external_instance_icon(
                    &instance_root,
                    &game_dir,
                    &allowed_root,
                    database_icon.as_deref(),
                );
                candidates.push(ExternalInstanceCandidate {
                    source_path: canonical_game_dir,
                    allowed_root,
                    icon_path,
                    name,
                    game_version,
                    loader,
                    platform: "Modrinth App".to_owned(),
                });
            }
        }
    }

    candidates.sort_by_cached_key(|candidate| candidate.name.to_lowercase());
    let error = if candidates.is_empty() {
        Some(crate::i18n::tr("editor.no_compatible_instances"))
    } else {
        None
    };
    (candidates, error)
}

fn parse_modrinth_database(
    app_dir: &Path,
) -> Vec<(PathBuf, String, String, Loader, Option<PathBuf>)> {
    let database = app_dir.join("app.db");
    if !database.is_file() {
        return Vec::new();
    }
    let connection = match Connection::open_with_flags(
        &database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(connection) => connection,
        Err(_) => return Vec::new(),
    };
    let _ = connection.busy_timeout(std::time::Duration::from_secs(2));

    let instance_columns = match sqlite_table_columns(&connection, "instances") {
        Some(columns) => columns,
        None => return Vec::new(),
    };
    let content_columns = match sqlite_table_columns(&connection, "instance_content_sets") {
        Some(columns) => columns,
        None => return Vec::new(),
    };
    let required_instance = ["id", "path", "name", "applied_content_set_id"];
    let required_content = [
        "id",
        "instance_id",
        "game_version",
        "loader",
        "loader_version",
    ];
    if !required_instance
        .iter()
        .all(|column| instance_columns.contains(*column))
        || !required_content
            .iter()
            .all(|column| content_columns.contains(*column))
    {
        return Vec::new();
    }

    let mut statement = match connection.prepare(
        "SELECT i.path, i.name, cs.game_version, cs.loader, cs.loader_version \
         FROM instances AS i \
         LEFT JOIN instance_content_sets AS cs \
           ON cs.id = i.applied_content_set_id AND cs.instance_id = i.id \
         ORDER BY i.name COLLATE NOCASE",
    ) {
        Ok(statement) => statement,
        Err(_) => return Vec::new(),
    };
    let rows = match statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
        ))
    }) {
        Ok(rows) => rows,
        Err(_) => return Vec::new(),
    };

    let raw_profiles = rows.flatten().collect::<Vec<_>>();
    let mut profiles = Vec::new();
    for (path, name, game, loader_name, loader_version) in raw_profiles {
        let Some(game_version) = game.filter(|value| !value.trim().is_empty()) else {
            continue;
        };
        let Some(loader) = parse_modrinth_loader(
            loader_name.as_deref().unwrap_or("vanilla"),
            loader_version.unwrap_or_default(),
        ) else {
            continue;
        };
        // Recent Modrinth App builds store the profile artwork in app.db as
        // profiles.icon_path, usually under caches/icons. Read it without
        // modifying the database and validate the resulting path later.
        let database_icon =
            lookup_modrinth_database_icon(&connection, &path, &name).map(PathBuf::from);
        profiles.push((
            PathBuf::from(path),
            name,
            game_version,
            loader,
            database_icon,
        ));
    }
    profiles
}

fn lookup_modrinth_icon_for_profile(
    app_dir: &Path,
    profile_dir: &Path,
    profile_name: &str,
) -> Option<PathBuf> {
    let database = app_dir.join("app.db");
    let connection = Connection::open_with_flags(
        database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = connection.busy_timeout(std::time::Duration::from_secs(2));
    let relative_path = profile_dir
        .strip_prefix(app_dir)
        .unwrap_or(profile_dir)
        .to_string_lossy();
    lookup_modrinth_database_icon(&connection, &relative_path, profile_name).map(PathBuf::from)
}

fn lookup_modrinth_database_icon(
    connection: &Connection,
    profile_path: &str,
    profile_name: &str,
) -> Option<String> {
    // Modrinth App stores custom profile artwork in profiles.icon_path. Across
    // releases, profiles may be linked directly by name/path or indirectly by
    // instance_id, so inspect the known schema variants without modifying DB.
    let instance_id = lookup_modrinth_instance_id(connection, profile_path, profile_name);

    for table in ["profiles", "instances"] {
        let Some(columns) = sqlite_table_columns(connection, table) else {
            continue;
        };
        let icon_column = if columns.contains("icon_path") {
            "icon_path"
        } else if columns.contains("icon") {
            "icon"
        } else {
            continue;
        };

        let mut selectors = Vec::new();
        if columns.contains("path") {
            selectors.push(("path", profile_path.to_owned()));
        }
        if columns.contains("name") {
            selectors.push(("name", profile_name.to_owned()));
        }
        if table == "profiles" {
            if let Some(id) = instance_id.as_deref() {
                for column in ["instance_id", "instanceId", "profile_id", "profileId"] {
                    if columns.contains(column) {
                        selectors.push((column, id.to_owned()));
                    }
                }
            }
        }

        for (column, value) in selectors {
            let query = format!(
                "SELECT {icon_column} FROM {table} WHERE {column} = ?1 AND {icon_column} IS NOT NULL AND TRIM({icon_column}) <> '' LIMIT 1"
            );
            if let Ok(icon) = connection.query_row(&query, [&value], |row| row.get::<_, String>(0))
            {
                return Some(icon);
            }
        }
    }
    None
}

fn lookup_modrinth_instance_id(
    connection: &Connection,
    profile_path: &str,
    profile_name: &str,
) -> Option<String> {
    let columns = sqlite_table_columns(connection, "instances")?;
    if !columns.contains("id") {
        return None;
    }
    let mut selectors = Vec::new();
    if columns.contains("path") {
        selectors.push(("path", profile_path));
    }
    if columns.contains("name") {
        selectors.push(("name", profile_name));
    }
    for (column, value) in selectors {
        let query = format!("SELECT CAST(id AS TEXT) FROM instances WHERE {column} = ?1 LIMIT 1");
        if let Ok(id) = connection.query_row(&query, [value], |row| row.get::<_, String>(0)) {
            return Some(id);
        }
    }
    None
}

fn sqlite_table_columns(connection: &Connection, table: &str) -> Option<HashSet<String>> {
    // `table` is always one of the two hard-coded identifiers above.
    let mut statement = connection
        .prepare(&format!("PRAGMA table_info({table})"))
        .ok()?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(1))
        .ok()?;
    Some(rows.flatten().collect())
}

fn parse_modrinth_loader(name: &str, version: String) -> Option<Loader> {
    let normalized = name.to_ascii_lowercase().replace(['-', '_'], "");
    match normalized.as_str() {
        _ if normalized.contains("quilt") => None,
        _ if normalized.contains("fabric") => Some(Loader::Fabric { version }),
        _ if normalized.contains("neoforge") => Some(Loader::NeoForge { version }),
        _ if normalized.contains("forge") => Some(Loader::Forge { version }),
        "" | "none" => Some(Loader::Vanilla),
        _ if normalized.contains("vanilla") => Some(Loader::Vanilla),
        _ => None,
    }
}

fn detect_external_game_dir(root: &Path) -> PathBuf {
    for name in ["minecraft", ".minecraft", "game", "content"] {
        let candidate = root.join(name);
        if candidate.is_dir()
            && ([
                "mods",
                "config",
                "resourcepacks",
                "shaderpacks",
                "datapacks",
                "saves",
                "options.txt",
            ])
            .iter()
            .any(|child| candidate.join(child).exists())
        {
            return candidate;
        }
    }
    root.to_path_buf()
}

fn find_external_instance_icon(
    root: &Path,
    game_dir: &Path,
    allowed_root: &Path,
    database_icon: Option<&Path>,
) -> Option<PathBuf> {
    // Modrinth App's database points at cached artwork (app.db profiles.icon_path).
    // The icon can be outside the profile folder but must remain inside the
    // canonical Modrinth application directory.
    if let Some(icon) = database_icon {
        let icon_value = icon.to_string_lossy().trim().to_owned();
        let raw_path = if icon_value.starts_with("file://") {
            reqwest::Url::parse(&icon_value)
                .ok()
                .and_then(|url| url.to_file_path().ok())
        } else {
            Some(PathBuf::from(&icon_value))
        };
        if let Some(raw_path) = raw_path {
            let mut candidates = Vec::new();
            if raw_path.is_absolute() {
                candidates.push(raw_path.clone());
            } else {
                candidates.push(allowed_root.join(&raw_path));
                candidates.push(allowed_root.join("caches").join("icons").join(&raw_path));
            }
            // A profile may have been migrated from another Modrinth App data
            // directory. Keep the cache lookup constrained to this app root,
            // but retry by basename even when the database stored an absolute
            // path into the previous directory.
            if let Some(file_name) = raw_path.file_name() {
                candidates.push(allowed_root.join("caches").join("icons").join(file_name));
                candidates.push(allowed_root.join("cache").join("icons").join(file_name));
            }
            for candidate in candidates {
                let Ok(canonical) = candidate.canonicalize() else {
                    continue;
                };
                // App cache icons must resolve inside the selected Modrinth
                // data directory. This also rejects stale absolute paths from
                // another profile location unless the same file is present
                // under this app directory's caches/icons folder.
                let inside_app_root = canonical.starts_with(allowed_root);
                if !inside_app_root || !canonical.is_file() {
                    continue;
                }
                let Ok(metadata) = std::fs::metadata(&canonical) else {
                    continue;
                };
                if metadata.len() == 0 || metadata.len() > 16 * 1024 * 1024 {
                    continue;
                }
                // Modrinth App versions have used both extension-bearing and
                // extensionless cache names. Trust the file signature instead
                // of requiring a particular suffix.
                let Ok(bytes) = std::fs::read(&canonical) else {
                    continue;
                };
                if image::guess_format(&bytes).is_ok_and(|format| {
                    matches!(
                        format,
                        image::ImageFormat::Png
                            | image::ImageFormat::Jpeg
                            | image::ImageFormat::WebP
                            | image::ImageFormat::Gif
                    )
                }) {
                    return Some(canonical);
                }
            }
        }
    }

    // Prefer launcher-provided artwork inside the profile itself. Only local
    // image files are imported; remote profile URLs are deliberately ignored.
    for base in [root, game_dir] {
        for file in [
            "icon.png",
            "icon.jpg",
            "icon.jpeg",
            "icon.webp",
            "instance.png",
            "instance.jpg",
            "pack.png",
        ] {
            let candidate = base.join(file);
            if candidate.is_file()
                && std::fs::metadata(&candidate).is_ok_and(|meta| meta.len() <= 16 * 1024 * 1024)
            {
                return candidate.canonicalize().ok();
            }
        }
        for file in ["icon.png", "icon.jpg", "icon.webp"] {
            let candidate = base.join(".minecraft").join(file);
            if candidate.is_file()
                && std::fs::metadata(&candidate).is_ok_and(|meta| meta.len() <= 16 * 1024 * 1024)
            {
                return candidate.canonicalize().ok();
            }
        }
    }

    // Some Modrinth App profiles store a relative local artwork path in
    // profile.json. Remote URLs and data URIs are ignored intentionally.
    if let Ok(bytes) = std::fs::read(root.join("profile.json"))
        && let Ok(profile) = serde_json::from_slice::<Value>(&bytes)
        && let Some(icon_value) = profile
            .get("icon")
            .and_then(Value::as_str)
            .or_else(|| {
                profile
                    .get("metadata")
                    .and_then(|metadata| metadata.get("icon"))
                    .and_then(Value::as_str)
            })
            .or_else(|| {
                profile
                    .get("metadata")
                    .and_then(|metadata| metadata.get("icon_path"))
                    .and_then(Value::as_str)
            })
        && icon_value.len() <= 1024
        && !icon_value.starts_with("http://")
        && !icon_value.starts_with("https://")
        && !icon_value.starts_with("data:")
    {
        let raw = if icon_value.starts_with("file://") {
            reqwest::Url::parse(icon_value)
                .ok()
                .and_then(|url| url.to_file_path().ok())
        } else {
            Some(PathBuf::from(icon_value))
        };
        if let Some(raw) = raw {
            let mut candidates = Vec::new();
            if raw.is_absolute() {
                candidates.push(raw.clone());
            } else {
                candidates.push(root.join(&raw));
                candidates.push(allowed_root.join(&raw));
            }
            if let Some(file_name) = raw.file_name() {
                candidates.push(allowed_root.join("caches").join("icons").join(file_name));
            }
            for candidate in candidates {
                let Ok(canonical) = candidate.canonicalize() else {
                    continue;
                };
                let inside_root = canonical.starts_with(allowed_root);
                if !inside_root || !canonical.is_file() {
                    continue;
                }
                if !std::fs::metadata(&canonical)
                    .is_ok_and(|meta| meta.len() > 0 && meta.len() <= 16 * 1024 * 1024)
                {
                    continue;
                }
                let Ok(bytes) = std::fs::read(&canonical) else {
                    continue;
                };
                if image::guess_format(&bytes).is_ok_and(|format| {
                    matches!(
                        format,
                        image::ImageFormat::Png
                            | image::ImageFormat::Jpeg
                            | image::ImageFormat::WebP
                            | image::ImageFormat::Gif
                    )
                }) {
                    return Some(canonical);
                }
            }
        }
    }

    // Prism Launcher stores custom instance icons in its shared `icons`
    // directory and records the icon key in instance.cfg.
    if let Ok(config) = std::fs::read_to_string(root.join("instance.cfg")) {
        let icon_key = config.lines().find_map(|line| {
            line.strip_prefix("iconKey=")
                .or_else(|| line.strip_prefix("IconKey="))
                .map(str::trim)
                .filter(|value| {
                    !value.is_empty()
                        && value.len() <= 96
                        && value
                            .chars()
                            .all(|ch| ch.is_ascii_alphanumeric() || "-_".contains(ch))
                })
        });
        if let Some(icon_key) = icon_key {
            for extension in ["png", "jpg", "jpeg", "webp"] {
                let candidate = allowed_root
                    .join("icons")
                    .join(format!("{icon_key}.{extension}"));
                if candidate.is_file()
                    && std::fs::metadata(&candidate)
                        .is_ok_and(|meta| meta.len() <= 16 * 1024 * 1024)
                {
                    return candidate.canonicalize().ok();
                }
            }
        }
    }
    None
}

fn parse_prism_instance(root: &Path) -> Option<(String, String, Loader)> {
    let pack: Value =
        serde_json::from_slice(&std::fs::read(root.join("mmc-pack.json")).ok()?).ok()?;
    let components = pack.get("components")?.as_array()?;
    let mut game = String::new();
    let mut loader = Loader::Vanilla;
    for component in components {
        // Prism pack components can contain optional entries without a UID.
        // Ignore those instead of rejecting an otherwise valid instance.
        let Some(uid) = component.get("uid").and_then(Value::as_str) else {
            continue;
        };
        let version = component
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("");
        match uid {
            "net.minecraft" => game = version.to_owned(),
            "net.fabricmc.fabric-loader" => {
                loader = Loader::Fabric {
                    version: version.to_owned(),
                }
            }
            "net.minecraftforge" => {
                loader = Loader::Forge {
                    version: version.to_owned(),
                }
            }
            "net.neoforged" => {
                loader = Loader::NeoForge {
                    version: version.to_owned(),
                }
            }
            "org.quiltmc.quilt-loader" => return None,
            _ => {}
        }
    }
    if game.is_empty() {
        return None;
    }
    let mut name = root.file_name()?.to_string_lossy().to_string();
    if let Ok(config) = std::fs::read_to_string(root.join("instance.cfg")) {
        for line in config.lines() {
            if let Some(value) = line
                .strip_prefix("name=")
                .or_else(|| line.strip_prefix("Name="))
            {
                if !value.trim().is_empty() {
                    name = value.trim().to_owned();
                }
            }
        }
    }
    Some((name, game, loader))
}

fn parse_modrinth_profile(root: &Path) -> Option<(String, String, Loader)> {
    let profile: Value =
        serde_json::from_slice(&std::fs::read(root.join("profile.json")).ok()?).ok()?;
    let default_name = crate::i18n::tr("editor.modrinth_instance_default");
    let name = profile
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| profile.get("title").and_then(Value::as_str))
        .unwrap_or_else(|| {
            root.file_name()
                .and_then(|v| v.to_str())
                .unwrap_or(default_name.as_str())
        })
        .to_owned();
    let game = [
        "gameVersion",
        "game_version",
        "minecraftVersion",
        "minecraft_version",
    ]
    .iter()
    .find_map(|key| profile.get(*key).and_then(Value::as_str))
    .or_else(|| {
        profile
            .get("game")
            .and_then(|value| value.get("version"))
            .and_then(Value::as_str)
    })?
    .to_owned();
    let loader_value = profile.get("loader").cloned().unwrap_or(Value::Null);
    let loader_name = loader_value
        .as_str()
        .or_else(|| loader_value.get("type").and_then(Value::as_str))
        .or_else(|| loader_value.get("name").and_then(Value::as_str))
        .unwrap_or("vanilla")
        .to_lowercase();
    let loader_version = loader_value
        .get("version")
        .and_then(Value::as_str)
        .or_else(|| profile.get("loaderVersion").and_then(Value::as_str))
        .unwrap_or("")
        .to_owned();
    if loader_name.contains("quilt") {
        return None;
    }
    let loader = match loader_name.as_str() {
        _ if loader_name.contains("fabric") => Loader::Fabric {
            version: loader_version,
        },
        _ if loader_name.contains("neoforge") => Loader::NeoForge {
            version: loader_version,
        },
        _ if loader_name.contains("forge") => Loader::Forge {
            version: loader_version,
        },
        _ => Loader::Vanilla,
    };
    Some((name, game, loader))
}

fn loader_description(loader: &Loader) -> String {
    match loader {
        Loader::Vanilla => "Vanilla".into(),
        Loader::Fabric { version } => format!("Fabric {version}"),
        Loader::Forge { version } => format!("Forge {version}"),
        Loader::NeoForge { version } => format!("NeoForge {version}"),
        Loader::Horizon => "Horizon (Rust)".into(),
    }
}

/// Legacy full-page fallback retained for old navigation states.
pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.heading(crate::i18n::tr("create.title"));
        ui.label(crate::i18n::tr("editor.fallback_desc"));
        if ui.button(crate::i18n::tr("editor.open_creator")).clicked() {
            open_chooser(state, core);
        }
    });
}

#[cfg(test)]
mod modrinth_import_tests {
    use super::lookup_modrinth_database_icon;
    use rusqlite::Connection;

    #[test]
    fn looks_up_modrinth_profile_icon_by_name_and_path() {
        let connection = Connection::open_in_memory().expect("in-memory SQLite");
        connection
            .execute_batch(
                "CREATE TABLE profiles (name TEXT NOT NULL, path TEXT, icon_path TEXT);
             INSERT INTO profiles (name, path, icon_path) VALUES
             ('Fabulously Optimized', 'profiles/profile-1', '/app/caches/icons/test-icon');",
            )
            .expect("create profile schema");

        assert_eq!(
            lookup_modrinth_database_icon(
                &connection,
                "profiles/profile-1",
                "Fabulously Optimized",
            )
            .as_deref(),
            Some("/app/caches/icons/test-icon"),
        );
    }

    #[test]
    fn looks_up_modrinth_profile_icon_through_instance_id() {
        let connection = Connection::open_in_memory().expect("in-memory SQLite");
        connection.execute_batch(
            "CREATE TABLE instances (id TEXT PRIMARY KEY, path TEXT, name TEXT);
             CREATE TABLE profiles (instance_id TEXT, icon_path TEXT);
             INSERT INTO instances (id, path, name) VALUES ('instance-1', 'profiles/profile-1', 'Fabulously Optimized');
             INSERT INTO profiles (instance_id, icon_path) VALUES ('instance-1', '/app/caches/icons/test-icon');",
        ).expect("create schema");

        assert_eq!(
            lookup_modrinth_database_icon(
                &connection,
                "profiles/profile-1",
                "Fabulously Optimized",
            )
            .as_deref(),
            Some("/app/caches/icons/test-icon"),
        );
    }

    #[test]
    fn legacy_modrinth_profile_import_finds_icon_in_app_cache() {
        use super::{find_external_instance_icon, lookup_modrinth_icon_for_profile};
        use std::fs;

        let temp_root = std::env::temp_dir().join(format!(
            "blaze-modrinth-icon-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock")
                .as_nanos(),
        ));
        let app_dir = temp_root.join("ModrinthApp");
        let profile_dir = app_dir.join("profiles/profile-1");
        let icon_dir = app_dir.join("caches/icons");
        fs::create_dir_all(&profile_dir).expect("profile dir");
        fs::create_dir_all(&icon_dir).expect("icon cache dir");
        let icon_file = icon_dir.join("profile-icon");
        fs::write(&icon_file, b"\x89PNG\r\n\x1a\n").expect("write icon signature");

        let database = Connection::open(app_dir.join("app.db")).expect("open app db");
        database
            .execute_batch(
                "CREATE TABLE profiles (name TEXT, path TEXT, icon_path TEXT);
             INSERT INTO profiles (name, path, icon_path) VALUES
             ('Fabulously Optimized', 'profiles/profile-1', 'caches/icons/profile-icon');",
            )
            .expect("create profiles table");
        drop(database);

        let icon_from_db =
            lookup_modrinth_icon_for_profile(&app_dir, &profile_dir, "Fabulously Optimized")
                .expect("database icon path");
        let allowed_root = app_dir.canonicalize().expect("canonical app root");
        let imported_icon = find_external_instance_icon(
            &profile_dir,
            &profile_dir,
            &allowed_root,
            Some(&icon_from_db),
        )
        .expect("cached Modrinth icon");
        assert_eq!(
            imported_icon,
            icon_file.canonicalize().expect("canonical icon")
        );
        let _ = fs::remove_dir_all(&temp_root);
    }
}
