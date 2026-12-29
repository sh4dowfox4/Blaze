//! Live mod catalog browser for Modrinth and the server-side CurseForge proxy.

mod details;
mod parser;
mod versions;

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, RichText};
use stl_core::{
    CatalogAutoInstallRequest, CatalogDetailsRequest, CatalogInstallRequest, CatalogProject,
    CatalogProvider, CatalogVersion, Command, Core, Instance, InstanceFile, Loader, LoaderKind,
};

use crate::screens::editor;
use crate::state::{Account, Screen, ShareFlow, State};
use crate::theme;
use crate::ui;

use details::{draw_project_details, draw_project_page};
pub(crate) use parser::{
    DescriptionBlock, normalize_description_image_url, parse_description_blocks,
};
use versions::{loader_category_name, loader_display, normalized_loader};

pub(super) const TYPE_FILTERS: [(&str, &str); 5] = [
    ("mods", "Mods"),
    ("modpacks", "Modpacks"),
    ("resourcepacks", "Resource Packs"),
    ("datapacks", "Data Packs"),
    ("shaders", "Shaders"),
];

fn normalize_catalog_state(state: &mut State) {
    if state.catalog_provider.is_empty() {
        state.catalog_provider = "modrinth".to_owned();
    }
    if normalized_loader(&state.catalog_loader) == "quilt" {
        state.catalog_loader.clear();
    }
    if normalized_loader(&state.catalog_versions_loader_filter) == "quilt" {
        state.catalog_versions_loader_filter.clear();
    }
    if state.catalog_kind.is_empty() {
        state.catalog_kind = "mods".to_owned();
    }
    if state.catalog_page_size == 0 {
        state.catalog_page_size = 20;
    }
    if state.catalog_sort.is_empty() {
        state.catalog_sort = "relevance".to_owned();
    }
    if matches!(state.catalog_provider.as_str(), "custom" | "custom-mine")
        && state.catalog_kind != "modpacks"
    {
        state.catalog_kind = "modpacks".to_owned();
        state.catalog_page = 0;
    }
    if state.catalog_provider == "horizon" && state.catalog_kind != "mods" {
        state.catalog_kind = "mods".to_owned();
        state.catalog_page = 0;
    }
    // Modpacks are always installed as new instances, so a target instance
    // filter does not apply to them.
    if state.catalog_kind == "modpacks" && state.catalog_target_instance.is_some() {
        state.catalog_target_instance = None;
        state.catalog_page = 0;
    }
    if state.catalog_provider == "horizon" {
        let invalid_target = state
            .catalog_target_instance
            .as_deref()
            .is_some_and(|target_id| {
                !state.instances.iter().any(|instance| {
                    instance.id == target_id && instance.loader.kind() == LoaderKind::Horizon
                })
            });
        if invalid_target {
            state.catalog_target_instance = None;
            state.catalog_page = 0;
        }
    }
}

pub fn show(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    icons: &HashMap<String, egui::TextureHandle>,
    description_blocks: &[DescriptionBlock],
) {
    normalize_catalog_state(state);

    if state.catalog_selected_project.is_some() {
        draw_project_page(ui, state, core, icons, description_blocks);
    } else {
        draw_header(ui);

        let available = ui.available_size();
        let filters_width = 248.0_f32.min((available.x * 0.34).max(200.0));
        let column_gap = 16.0;
        let right_pad = 6.0;
        let results_width = (available.x - filters_width - column_gap - right_pad).max(240.0);

        ui.allocate_ui_with_layout(
            egui::vec2(available.x, available.y),
            Layout::left_to_right(Align::Min),
            |content| {
                // Zero horizontal item spacing so global 12px spacing doesn't push
                // the right-hand Filters panel off-screen on Windows DPI scaling.
                content.spacing_mut().item_spacing.x = 0.0;
                content.allocate_ui_with_layout(
                    egui::vec2(results_width, available.y),
                    Layout::top_down(Align::Min),
                    |results| {
                        draw_catalog_toolbar(results, state);
                        draw_search(results, state);
                        draw_results(results, state, core, icons);
                    },
                );

                content.add_space(column_gap);
                content.allocate_ui_with_layout(
                    egui::vec2(filters_width, available.y),
                    Layout::top_down(Align::Min),
                    |filters| draw_filter_panel(filters, state, filters_width, icons),
                );
            },
        );
    }

    schedule_search(state);
    if state.catalog_search_due.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
}

/// Prism-style Content view: project list on the left, description on the
/// right, mod loader + search at the top, compact filter bar at the bottom.
pub fn show_prism(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    icons: &HashMap<String, egui::TextureHandle>,
    description_blocks: &[DescriptionBlock],
) {
    normalize_catalog_state(state);
    draw_prism_toolbar(ui, state, icons);

    let available = ui.available_size();
    const FILTERS_HEIGHT: f32 = 104.0;
    const COLUMN_GAP: f32 = 12.0;
    let main_height = (available.y - FILTERS_HEIGHT - 10.0).max(160.0);
    let left_width = (available.x * 0.32).clamp(240.0, 400.0);
    let right_width = (available.x - left_width - COLUMN_GAP).max(240.0);

    ui.allocate_ui_with_layout(
        egui::vec2(available.x, main_height),
        Layout::left_to_right(Align::Min),
        |split| {
            split.spacing_mut().item_spacing.x = 0.0;
            split.allocate_ui_with_layout(
                egui::vec2(left_width, main_height),
                Layout::top_down(Align::Min),
                |left| {
                    egui::Frame::new()
                        .fill(theme::SURFACE)
                        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                        .corner_radius(egui::CornerRadius::same(10))
                        .inner_margin(egui::Margin::same(8))
                        .show(left, |panel| {
                            panel.set_min_size(egui::vec2(
                                (left_width - 16.0).max(100.0),
                                (main_height - 16.0).max(100.0),
                            ));
                            draw_prism_results(panel, state, core, icons);
                        });
                },
            );
            split.add_space(COLUMN_GAP);
            split.allocate_ui_with_layout(
                egui::vec2(right_width, main_height),
                Layout::top_down(Align::Min),
                |right| {
                    egui::Frame::new()
                        .fill(theme::SURFACE)
                        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                        .corner_radius(egui::CornerRadius::same(10))
                        .inner_margin(egui::Margin::same(14))
                        .show(right, |panel| {
                            let inner_width = (right_width - 28.0).max(120.0);
                            panel.set_min_size(egui::vec2(
                                inner_width,
                                (main_height - 28.0).max(120.0),
                            ));
                            panel.set_max_width(inner_width);
                            draw_prism_project_panel(panel, state, core, icons, description_blocks);
                        });
                },
            );
        },
    );

    ui.add_space(10.0);
    draw_prism_filters(ui, state);

    schedule_search(state);
    if state.catalog_search_due.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
}

fn draw_prism_toolbar(
    ui: &mut egui::Ui,
    state: &mut State,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    ui.horizontal(|row| {
        row.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        let right_reserve = 292.0_f32.min(row.available_width() * 0.42);
        let left_width = (row.available_width() - right_reserve - 8.0).max(200.0);
        row.allocate_ui_with_layout(
            egui::vec2(left_width, 40.0),
            Layout::left_to_right(Align::Center),
            |left| {
                egui::ScrollArea::horizontal()
                    .id_salt("prism-content-providers")
                    .auto_shrink([false, true])
                    .max_height(40.0)
                    .show(left, |scroll| {
                        scroll.horizontal(|inner| {
                            inner.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                            egui::Frame::new()
                                .fill(theme::SURFACE)
                                .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                                .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
                                .inner_margin(egui::Margin::symmetric(5, 4))
                                .show(inner, |group| {
                                    group.spacing_mut().item_spacing.x = 4.0;
                                    provider_button(
                                        group,
                                        state,
                                        "modrinth",
                                        &crate::i18n::tr("content.provider_modrinth"),
                                    );
                                    provider_button(
                                        group,
                                        state,
                                        "curseforge",
                                        &crate::i18n::tr("content.provider_curseforge"),
                                    );
                                    provider_button(
                                        group,
                                        state,
                                        "horizon",
                                        &crate::i18n::tr("content.provider_horizon"),
                                    );
                                });

                            if !matches!(state.catalog_provider.as_str(), "custom" | "custom-mine")
                            {
                                egui::Frame::new()
                                    .fill(theme::SURFACE)
                                    .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
                                    .inner_margin(egui::Margin::symmetric(5, 4))
                                    .show(inner, |group| {
                                        group.spacing_mut().item_spacing.x = 4.0;
                                        let available_filters: Vec<(&str, &str)> =
                                            match state.catalog_provider.as_str() {
                                                "horizon" => vec![("mods", "Mods")],
                                                _ => TYPE_FILTERS.iter().copied().collect(),
                                            };
                                        for (key, english) in available_filters {
                                            let label = crate::i18n::tr(match key {
                                                "mods" => "content.mods",
                                                "modpacks" => "content.modpacks",
                                                "resourcepacks" => "content.resourcepacks",
                                                "datapacks" => "content.datapacks",
                                                "shaders" => "content.shaders",
                                                _ => english,
                                            });
                                            let active = state.catalog_kind == key;
                                            if toolbar_pill(group, &label, active, theme::accent())
                                                .clicked()
                                            {
                                                state.catalog_kind = key.to_owned();
                                                state.catalog_loader.clear();
                                                state.catalog_environment.clear();
                                                if key == "modpacks" {
                                                    state.catalog_target_instance = None;
                                                }
                                                state.catalog_page = 0;
                                            }
                                        }
                                    });
                            }
                        });
                    });
            },
        );
        row.with_layout(Layout::right_to_left(Align::Center), |right| {
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
                .inner_margin(egui::Margin::symmetric(5, 4))
                .show(right, |group| {
                    group.spacing_mut().item_spacing.x = 4.0;
                    provider_button(
                        group,
                        state,
                        "custom-mine",
                        &crate::i18n::tr("content.provider_custom_mine"),
                    );
                    provider_button(
                        group,
                        state,
                        "custom",
                        &crate::i18n::tr("content.provider_custom"),
                    );
                });
        });
    });
    ui.add_space(8.0);

    ui.horizontal(|row| {
        row.spacing_mut().item_spacing.x = 8.0;
        row.spacing_mut().interact_size.y = 32.0;
        if state.catalog_provider != "horizon" {
            let any_label = crate::i18n::tr("content.any");
            let loader_options: Vec<&str> = match state.catalog_kind.as_str() {
                "shaders" => vec!["", "Iris", "OptiFine", "Vanilla", "Canvas"],
                _ => vec!["", "Fabric", "Forge", "NeoForge"],
            };
            let options: Vec<(&str, &str)> = loader_options
                .iter()
                .map(|&loader| {
                    let label = if loader.is_empty() {
                        any_label.as_str()
                    } else {
                        loader
                    };
                    (loader, label)
                })
                .collect();
            draw_loader_dropdown(
                row,
                "prism-content-loader",
                &mut state.catalog_loader,
                &options,
                &any_label,
                176.0,
                icons,
            );
        } else {
            ui::truncated_label(
                row,
                &crate::i18n::tr("content.provider_horizon"),
                13.0,
                true,
                Some(theme::TEXT_MUTED),
                176.0,
            );
        }

        let search_width = (row.available_width() - 4.0).max(160.0);
        row.add_sized(
            [search_width, 32.0],
            egui::TextEdit::singleline(&mut state.catalog_search)
                .align(egui::Align2::LEFT_CENTER)
                .margin(egui::Margin::symmetric(10, 5))
                .hint_text(match state.catalog_provider.as_str() {
                    "custom" => crate::i18n::tr("content.search_shared_modpacks"),
                    "custom-mine" => crate::i18n::tr("content.search_my_modpacks"),
                    "horizon" => crate::i18n::tr("content.search_horizon_mods"),
                    _ => crate::i18n::tr("content.search_hint"),
                }),
        );
    });
    ui.add_space(8.0);
}

fn draw_prism_results(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    if state.catalog_loading {
        ui.vertical_centered(|loading| {
            loading.add_space(38.0);
            loading.spinner();
            loading.label(crate::i18n::tr("content.loading_catalog"));
        });
        return;
    }
    if let Some(error) = state.catalog_error.as_ref() {
        ui.vertical_centered(|message| {
            message.add_space(26.0);
            message.colored_label(theme::ERROR, crate::i18n::tr("content.load_failed"));
            message.label(RichText::new(error).weak().size(12.5));
            if message.button(crate::i18n::tr("common.retry")).clicked() {
                state.catalog_search_key.clear();
            }
        });
        return;
    }
    if state.catalog_results.is_empty() {
        ui.vertical_centered(|empty| {
            empty.add_space(40.0);
            let message = if state.catalog_provider == "custom-mine"
                && state.catalog_search.trim().is_empty()
            {
                crate::i18n::tr("content.empty_custom_mine")
            } else {
                crate::i18n::tr("content.empty_results")
            };
            empty.label(RichText::new(message).weak());
        });
        return;
    }

    let projects = state.catalog_results.clone();
    egui::ScrollArea::vertical()
        .id_salt("prism-catalog-list")
        .auto_shrink([false, false])
        .show(ui, |list| {
            for project in &projects {
                draw_prism_result_row(list, state, core, project, icons);
                list.add_space(4.0);
            }
        });
}

fn draw_prism_result_row(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    item: &CatalogProject,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    const ROW_HEIGHT: f32 = 62.0;
    let width = ui.available_width().max(120.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, ROW_HEIGHT), egui::Sense::click());
    let selected = state
        .catalog_selected_project
        .as_ref()
        .is_some_and(|project| {
            project.provider == item.provider && project.project_id == item.project_id
        });
    let fill = if selected {
        theme::accent().gamma_multiply(0.16)
    } else if response.hovered() {
        theme::SURFACE_HI
    } else {
        egui::Color32::TRANSPARENT
    };
    let rounding = egui::CornerRadius::same(8);
    ui.painter().rect_filled(rect, rounding, fill);
    if selected {
        ui.painter().rect_stroke(
            rect,
            rounding,
            egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.6)),
            egui::StrokeKind::Inside,
        );
    }

    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 28.0, rect.center().y),
        egui::vec2(40.0, 40.0),
    );
    let icon_key = format!("{}:{}", item.provider.as_str(), item.project_id);
    if let Some(texture) = icons.get(&icon_key) {
        egui::Image::new((texture.id(), icon_rect.size()))
            .fit_to_exact_size(icon_rect.size())
            .corner_radius(egui::CornerRadius::same(10))
            .paint_at(ui, icon_rect);
    } else {
        let initials = item
            .title
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        let color = match item.provider {
            CatalogProvider::Modrinth => egui::Color32::from_rgb(75, 145, 104),
            CatalogProvider::CurseForge => egui::Color32::from_rgb(191, 119, 62),
            CatalogProvider::Custom | CatalogProvider::CustomMine => {
                egui::Color32::from_rgb(124, 86, 190)
            }
            CatalogProvider::Horizon => egui::Color32::from_rgb(48, 111, 196),
        };
        ui.painter()
            .rect_filled(icon_rect, egui::CornerRadius::same(10), color);
        ui.painter().text(
            icon_rect.center(),
            egui::Align2::CENTER_CENTER,
            initials,
            egui::FontId::proportional(20.0),
            egui::Color32::WHITE,
        );
    }

    let text_left = rect.left() + 58.0;
    let text_width = (rect.right() - text_left - 8.0).max(60.0);
    let text_clip = egui::Rect::from_min_max(
        egui::pos2(text_left, rect.top() + 4.0),
        egui::pos2(text_left + text_width, rect.bottom() - 4.0),
    );
    let title_color = egui::Color32::from_rgb(245, 247, 250);
    let title_galley = ui::wrap_galley(
        ui,
        &item.title,
        14.0,
        true,
        Some(title_color),
        text_width,
        1,
    );
    let author = crate::i18n::tr("content.by_author").replace("{author}", &item.author);
    let author_galley = ui::wrap_galley(
        ui,
        &author,
        11.5,
        false,
        Some(theme::TEXT_MUTED),
        text_width,
        1,
    );
    let description_color = egui::Color32::from_rgb(174, 182, 194);
    let description_galley = ui::wrap_galley(
        ui,
        &item.description,
        11.5,
        false,
        Some(description_color),
        text_width,
        1,
    );
    let painter = ui.painter().with_clip_rect(text_clip);
    painter.galley(
        egui::pos2(text_left, rect.top() + 7.0),
        title_galley,
        title_color,
    );
    painter.galley(
        egui::pos2(text_left, rect.top() + 26.0),
        author_galley,
        theme::TEXT_MUTED,
    );
    painter.galley(
        egui::pos2(text_left, rect.top() + 43.0),
        description_galley,
        description_color,
    );

    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(crate::i18n::tr("content.open_project"))
        .clicked()
    {
        open_project(state, core, item);
    }
}

fn draw_prism_project_panel(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    icons: &HashMap<String, egui::TextureHandle>,
    description_blocks: &[DescriptionBlock],
) {
    if state.catalog_return_screen.is_some()
        && ui
            .add(
                theme::soft(RichText::new(crate::i18n::tr("content.back_to_instance")).strong())
                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                    .min_size(egui::vec2(0.0, 32.0)),
            )
            .clicked()
    {
        state.catalog_selected_project = None;
        state.catalog_local_icon_path = None;
        if let Some(return_screen) = state.catalog_return_screen.take() {
            state.screen = return_screen;
        }
        return;
    }

    if state.catalog_selected_project.is_none() {
        ui.vertical_centered(|empty| {
            empty.add_space(60.0);
            empty.label(
                RichText::new(crate::i18n::tr("prism.select_project"))
                    .strong()
                    .size(16.0),
            );
            empty.label(
                RichText::new(crate::i18n::tr("prism.select_project_hint"))
                    .weak()
                    .size(12.5),
            );
        });
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("prism-project-details")
        .auto_shrink([false, false])
        .show(ui, |scroll| {
            draw_project_details(scroll, state, core, icons, description_blocks, true);
        });
}

fn draw_prism_filters(ui: &mut egui::Ui, state: &mut State) {
    let horizon_provider = state.catalog_provider == "horizon";
    let show_instance_filter = state.catalog_kind != "modpacks";
    let any_active = (show_instance_filter && state.catalog_target_instance.is_some())
        || !state.catalog_game_version.trim().is_empty()
        || !state.catalog_loader.is_empty()
        || !state.catalog_environment.is_empty();

    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |panel| {
            panel.set_min_width(panel.available_width());
            panel.horizontal_wrapped(|row| {
                row.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                row.spacing_mut().interact_size.y = 30.0;
                row.label(
                    RichText::new(crate::i18n::tr("content.filters"))
                        .strong()
                        .size(13.0),
                );

                if show_instance_filter {
                    let instances: Vec<Instance> = state
                        .instances
                        .iter()
                        .filter(|inst| {
                            !horizon_provider || inst.loader.kind() == LoaderKind::Horizon
                        })
                        .cloned()
                        .collect();
                    let target_summary = state
                        .catalog_target_instance
                        .as_deref()
                        .and_then(|id| instances.iter().find(|inst| inst.id == id))
                        .map(|inst| {
                            format!(
                                "{} · {} · {}",
                                inst.name,
                                loader_kind_label(inst.loader.kind()),
                                inst.version
                            )
                        })
                        .unwrap_or_else(|| crate::i18n::tr("content.any_instance"));
                    egui::ComboBox::from_id_salt("prism-filter-instance")
                        .selected_text(target_summary)
                        .width(200.0)
                        .truncate()
                        .show_ui(row, |menu| {
                            if menu
                                .selectable_label(
                                    state.catalog_target_instance.is_none(),
                                    crate::i18n::tr("content.any_instance"),
                                )
                                .clicked()
                            {
                                state.catalog_target_instance = None;
                                state.catalog_page = 0;
                                menu.close();
                            }
                            menu.separator();
                            if instances.is_empty() {
                                let empty_text = if horizon_provider {
                                    crate::i18n::tr("content.no_horizon_instances")
                                } else {
                                    crate::i18n::tr("content.no_instances")
                                };
                                menu.label(RichText::new(empty_text).weak().size(12.0));
                            }
                            for inst in &instances {
                                let is_selected = state.catalog_target_instance.as_deref()
                                    == Some(inst.id.as_str());
                                if menu.selectable_label(is_selected, &inst.name).clicked() {
                                    state.catalog_target_instance = Some(inst.id.clone());
                                    state.catalog_game_version = inst.version.clone();
                                    state.catalog_loader = match inst.loader.kind() {
                                        LoaderKind::Fabric => "Fabric".to_owned(),
                                        LoaderKind::Forge => "Forge".to_owned(),
                                        LoaderKind::NeoForge => "NeoForge".to_owned(),
                                        _ => String::new(),
                                    };
                                    state.catalog_page = 0;
                                    menu.close();
                                }
                            }
                        });
                }

                let before_version = state.catalog_game_version.clone();
                row.add_sized(
                    [126.0, 30.0],
                    egui::TextEdit::singleline(&mut state.catalog_game_version)
                        .align(egui::Align2::LEFT_CENTER)
                        .margin(egui::Margin::symmetric(8, 4))
                        .hint_text(crate::i18n::tr("content.game_version")),
                );
                if state.catalog_game_version != before_version {
                    state.catalog_page = 0;
                }

                if state.catalog_kind == "mods" && !horizon_provider {
                    let env_options = [
                        ("", crate::i18n::tr("content.any_env")),
                        ("Client", crate::i18n::tr("content.env_client_only")),
                        ("Server", crate::i18n::tr("content.env_server_only")),
                        ("Client and Server", crate::i18n::tr("content.env_both")),
                    ];
                    let current_env = env_options
                        .iter()
                        .find(|(value, _)| *value == state.catalog_environment.as_str())
                        .map(|(_, label)| label.clone())
                        .unwrap_or_else(|| crate::i18n::tr("content.any_env"));
                    egui::ComboBox::from_id_salt("prism-filter-environment")
                        .selected_text(current_env)
                        .width(170.0)
                        .truncate()
                        .show_ui(row, |menu| {
                            for (value, label) in &env_options {
                                if menu
                                    .selectable_label(
                                        state.catalog_environment.as_str() == *value,
                                        label,
                                    )
                                    .clicked()
                                {
                                    state.catalog_environment = (*value).to_owned();
                                    state.catalog_page = 0;
                                    menu.close();
                                }
                            }
                        });
                }

                let clear_btn = theme::tonal(
                    RichText::new(crate::i18n::tr("content.clear_filters"))
                        .strong()
                        .size(12.5)
                        .color(if any_active {
                            theme::accent()
                        } else {
                            theme::TEXT_MUTED
                        }),
                    any_active,
                    theme::BG,
                    theme::accent(),
                )
                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                .min_size(egui::vec2(0.0, 30.0));
                if row
                    .add_enabled(any_active, clear_btn)
                    .on_hover_text(crate::i18n::tr("content.clear_filters"))
                    .clicked()
                {
                    state.catalog_target_instance = None;
                    state.catalog_game_version.clear();
                    state.catalog_loader.clear();
                    state.catalog_environment.clear();
                    state.catalog_page = 0;
                }
            });

            panel.add_space(4.0);
            panel.horizontal(|row| {
                row.spacing_mut().item_spacing.x = 8.0;
                row.spacing_mut().interact_size.y = 28.0;
                let previous_size = state.catalog_page_size;
                let previous_sort = state.catalog_sort.clone();
                if state.catalog_sort == "published" {
                    state.catalog_sort = "relevance".into();
                }
                egui::ComboBox::from_id_salt("prism-page-size")
                    .selected_text(format!(
                        "{}: {}",
                        crate::i18n::tr("content.per_page"),
                        state.catalog_page_size
                    ))
                    .width(130.0)
                    .truncate()
                    .show_ui(row, |menu| {
                        for amount in [5_usize, 10, 15, 20, 50, 100] {
                            menu.selectable_value(
                                &mut state.catalog_page_size,
                                amount,
                                amount.to_string(),
                            );
                        }
                    });
                egui::ComboBox::from_id_salt("prism-sort")
                    .selected_text(format!(
                        "{}: {}",
                        crate::i18n::tr("content.sort_by"),
                        match state.catalog_sort.as_str() {
                            "downloads" => crate::i18n::tr("content.sort_downloads"),
                            "updated" => crate::i18n::tr("content.sort_updated"),
                            _ => crate::i18n::tr("content.sort_relevance"),
                        }
                    ))
                    .width(200.0)
                    .truncate()
                    .show_ui(row, |menu| {
                        menu.selectable_value(
                            &mut state.catalog_sort,
                            "relevance".into(),
                            crate::i18n::tr("content.sort_relevance"),
                        );
                        menu.selectable_value(
                            &mut state.catalog_sort,
                            "downloads".into(),
                            crate::i18n::tr("content.sort_downloads"),
                        );
                        menu.selectable_value(
                            &mut state.catalog_sort,
                            "updated".into(),
                            crate::i18n::tr("content.sort_updated"),
                        );
                    });
                if previous_size != state.catalog_page_size || previous_sort != state.catalog_sort {
                    state.catalog_page = 0;
                }

                row.with_layout(Layout::right_to_left(Align::Center), |right| {
                    let page_size = state.catalog_page_size.max(1);
                    let total_available = state.catalog_total_hits.map(|total| {
                        if state.catalog_provider == "curseforge" {
                            total.min(10_000)
                        } else {
                            total
                        }
                    });
                    let provider_window_allows_next = state.catalog_provider != "curseforge"
                        || (state.catalog_page + 1).saturating_mul(page_size) < 10_000;
                    let fallback_has_next =
                        state.catalog_results.len() >= page_size && provider_window_allows_next;
                    let page_count = total_available
                        .map(|total| total.div_ceil(page_size).max(1))
                        .unwrap_or_else(|| {
                            state.catalog_page + if fallback_has_next { 2 } else { 1 }
                        });
                    let current_page = state.catalog_page + 1;
                    let can_previous = state.catalog_page > 0;
                    let can_next = total_available
                        .map(|total| (state.catalog_page + 1) * page_size < total)
                        .unwrap_or(fallback_has_next);
                    if draw_chevron_button(right, false, can_next).clicked() {
                        state.catalog_page = state.catalog_page.saturating_add(1);
                    }
                    right.add_space(4.0);
                    right.label(
                        RichText::new(
                            crate::i18n::tr("content.page_of")
                                .replace("{current}", &current_page.to_string())
                                .replace("{total}", &page_count.to_string()),
                        )
                        .size(12.5)
                        .color(theme::TEXT_MUTED),
                    );
                    right.add_space(4.0);
                    if draw_chevron_button(right, true, can_previous).clicked() {
                        state.catalog_page = state.catalog_page.saturating_sub(1);
                    }
                });
            });
        });
}

fn draw_header(ui: &mut egui::Ui) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(
            RichText::new(crate::i18n::tr("content.title"))
                .strong()
                .size(24.0),
        );
        ui.label(
            RichText::new(crate::i18n::tr("content.subtitle"))
                .weak()
                .size(13.0),
        );
    });
    ui.add_space(16.0);
}

fn draw_catalog_toolbar(ui: &mut egui::Ui, state: &mut State) {
    egui::ScrollArea::horizontal()
        .id_salt("content-catalog-toolbar")
        .auto_shrink([false, true])
        .show(ui, |toolbar| {
            toolbar.vertical(|rows| {
                rows.spacing_mut().item_spacing.y = 6.0;

                // First row: catalog sources on the left, custom modpack tabs
                // pinned to the right edge.
                rows.horizontal(|row| {
                    row.spacing_mut().item_spacing.x = 6.0;
                    egui::Frame::new()
                        .fill(theme::SURFACE)
                        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                        .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
                        .inner_margin(egui::Margin::symmetric(5, 4))
                        .show(row, |group| {
                            group.spacing_mut().item_spacing.x = 4.0;
                            provider_button(
                                group,
                                state,
                                "modrinth",
                                &crate::i18n::tr("content.provider_modrinth"),
                            );
                            provider_button(
                                group,
                                state,
                                "curseforge",
                                &crate::i18n::tr("content.provider_curseforge"),
                            );
                            provider_button(
                                group,
                                state,
                                "horizon",
                                &crate::i18n::tr("content.provider_horizon"),
                            );
                        });

                    row.with_layout(Layout::right_to_left(Align::Center), |right| {
                        egui::Frame::new()
                            .fill(theme::SURFACE)
                            .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
                            .inner_margin(egui::Margin::symmetric(5, 4))
                            .show(right, |group| {
                                group.spacing_mut().item_spacing.x = 4.0;
                                provider_button(
                                    group,
                                    state,
                                    "custom-mine",
                                    &crate::i18n::tr("content.provider_custom_mine"),
                                );
                                provider_button(
                                    group,
                                    state,
                                    "custom",
                                    &crate::i18n::tr("content.provider_custom"),
                                );
                            });
                    });
                });

                // Second row: content type filter pills (custom tabs are
                // fixed to modpacks, so the row is hidden there).
                if !matches!(state.catalog_provider.as_str(), "custom" | "custom-mine") {
                    rows.horizontal(|row| {
                        egui::Frame::new()
                            .fill(theme::SURFACE)
                            .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
                            .inner_margin(egui::Margin::symmetric(5, 4))
                            .show(row, |group| {
                                group.spacing_mut().item_spacing.x = 4.0;
                                let available_filters: Vec<(&str, &str)> =
                                    match state.catalog_provider.as_str() {
                                        "horizon" => vec![("mods", "Mods")],
                                        _ => TYPE_FILTERS.iter().copied().collect(),
                                    };
                                for (key, english) in available_filters {
                                    let label = crate::i18n::tr(match key {
                                        "mods" => "content.mods",
                                        "modpacks" => "content.modpacks",
                                        "resourcepacks" => "content.resourcepacks",
                                        "datapacks" => "content.datapacks",
                                        "shaders" => "content.shaders",
                                        _ => english,
                                    });
                                    let active = state.catalog_kind == key;
                                    if toolbar_pill(group, &label, active, theme::accent())
                                        .clicked()
                                    {
                                        state.catalog_kind = key.to_owned();
                                        // Each content type has its own loader semantics.
                                        state.catalog_loader.clear();
                                        state.catalog_environment.clear();
                                        if key == "modpacks" {
                                            state.catalog_target_instance = None;
                                        }
                                        state.catalog_page = 0;
                                    }
                                }
                            });
                    });
                }
            });
        });
    ui.add_space(12.0);
}

fn toolbar_pill(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    accent: egui::Color32,
) -> egui::Response {
    // Custom fixed-size pill (like sidebar Home/Content): hover and active states
    // never alter widget expansion or stroke geometry, so labels never shift.
    let font = egui::FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), theme::TEXT_MUTED);
    let size = egui::vec2((galley.size().x + 24.0).ceil(), 30.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let hover_t = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.14,
    );
    let sel_t = theme::anim_bool(ui.ctx(), response.id.with("sel"), active, 0.16);
    let fill = if sel_t > 0.01 {
        accent.gamma_multiply(0.18 * sel_t)
    } else if hover_t > 0.01 {
        theme::SURFACE_HI.gamma_multiply(hover_t)
    } else {
        egui::Color32::TRANSPARENT
    };
    let active_t = hover_t.max(sel_t);
    let text_color = egui::Color32::from_rgb(
        (theme::TEXT_MUTED.r() as f32
            + (accent.r() as f32 - theme::TEXT_MUTED.r() as f32) * active_t) as u8,
        (theme::TEXT_MUTED.g() as f32
            + (accent.g() as f32 - theme::TEXT_MUTED.g() as f32) * active_t) as u8,
        (theme::TEXT_MUTED.b() as f32
            + (accent.b() as f32 - theme::TEXT_MUTED.b() as f32) * active_t) as u8,
    );
    let rounding = egui::CornerRadius::same(theme::RADIUS_CONTROL);
    ui.painter().rect_filled(rect, rounding, fill);
    if sel_t > 0.01 {
        ui.painter().rect_stroke(
            rect,
            rounding,
            egui::Stroke::new(1.0, accent.gamma_multiply(0.55 * sel_t)),
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        text_color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn draw_filter_panel(
    ui: &mut egui::Ui,
    state: &mut State,
    width: f32,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    let horizon_provider = state.catalog_provider == "horizon";
    let show_instance_filter = state.catalog_kind != "modpacks";
    let any_active = (show_instance_filter && state.catalog_target_instance.is_some())
        || !state.catalog_game_version.trim().is_empty()
        || !state.catalog_loader.is_empty()
        || !state.catalog_environment.is_empty();

    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
        .inner_margin(egui::Margin::symmetric(16, 16))
        .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
        .show(ui, |panel| {
            let inner_width = (width - 32.0).max(140.0);
            panel.set_min_width(inner_width);
            panel.set_max_width(inner_width);

            panel.horizontal(|header| {
                header.label(
                    RichText::new(crate::i18n::tr("content.filters"))
                        .strong()
                        .size(16.0),
                );
                if any_active {
                    header.with_layout(Layout::right_to_left(Align::Center), |right| {
                        draw_tag(right, &crate::i18n::tr("content.active"), theme::accent());
                    });
                }
            });
            panel.add_space(10.0);
            panel.separator();
            panel.add_space(12.0);

            if show_instance_filter {
                // 0. Target Instance dropdown (icon · name · loader · version)
                panel.label(
                    RichText::new(crate::i18n::tr("content.target_instance"))
                        .strong()
                        .size(13.0),
                );
                panel.add_space(4.0);
                let target_instance = state
                    .catalog_target_instance
                    .as_deref()
                    .and_then(|tid| state.instances.iter().find(|i| i.id == tid))
                    .cloned();
                let target_summary = target_instance
                    .as_ref()
                    .map(|inst| {
                        let loader = loader_kind_label(inst.loader.kind());
                        format!("{}  ·  {}  ·  {}", inst.name, loader, inst.version)
                    })
                    .unwrap_or_else(|| crate::i18n::tr("content.any_instance"));
                let inst_btn = panel.add_sized(
                    [inner_width, 30.0],
                    theme::outline("")
                        .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
                );
                let ir = inst_btn.rect;
                let fg = panel.visuals().text_color();
                let galley = panel.painter().layout_no_wrap(
                    target_summary,
                    egui::FontId::proportional(12.5),
                    fg,
                );
                let mut text_left = ir.left() + 12.0;
                if let Some(inst) = target_instance.as_ref()
                    && let Some(texture) = instance_picker_texture(panel, inst, 18.0)
                {
                    let icon_rect = egui::Rect::from_center_size(
                        egui::pos2(ir.left() + 19.0, ir.center().y),
                        egui::vec2(18.0, 18.0),
                    );
                    panel.painter().image(
                        texture.id(),
                        icon_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                    text_left = ir.left() + 34.0;
                }
                let clip = egui::Rect::from_min_max(
                    egui::pos2(text_left - 2.0, ir.top()),
                    egui::pos2(ir.right() - 24.0, ir.bottom()),
                );
                panel.painter().with_clip_rect(clip).galley(
                    egui::pos2(text_left, ir.center().y - galley.size().y * 0.5),
                    galley,
                    fg,
                );
                let icx = ir.right() - 14.0;
                let icy = ir.center().y;
                let chev = egui::Stroke::new(1.5, theme::TEXT_MUTED);
                panel.painter().line_segment(
                    [egui::pos2(icx - 4.0, icy - 2.0), egui::pos2(icx, icy + 2.5)],
                    chev,
                );
                panel.painter().line_segment(
                    [egui::pos2(icx, icy + 2.5), egui::pos2(icx + 4.0, icy - 2.0)],
                    chev,
                );
                egui::Popup::menu(&inst_btn).show(|menu| {
                    menu.set_min_width(inner_width.max(240.0));
                    if menu
                        .selectable_label(
                            state.catalog_target_instance.is_none(),
                            crate::i18n::tr("content.any_instance"),
                        )
                        .clicked()
                    {
                        state.catalog_target_instance = None;
                        state.catalog_page = 0;
                        menu.close();
                    }
                    let instances: Vec<Instance> = state
                        .instances
                        .iter()
                        .filter(|inst| {
                            !horizon_provider || inst.loader.kind() == LoaderKind::Horizon
                        })
                        .cloned()
                        .collect();
                    menu.separator();
                    if instances.is_empty() {
                        let empty_text = if horizon_provider {
                            crate::i18n::tr("content.no_horizon_instances")
                        } else {
                            crate::i18n::tr("content.no_instances")
                        };
                        menu.label(RichText::new(empty_text).weak().size(12.0));
                    } else {
                        for inst in &instances {
                            let loader = loader_kind_label(inst.loader.kind());
                            let is_selected =
                                state.catalog_target_instance.as_deref() == Some(inst.id.as_str());
                            if draw_instance_picker_row(menu, inst, loader, is_selected, true)
                                .clicked()
                            {
                                state.catalog_target_instance = Some(inst.id.clone());
                                state.catalog_game_version = inst.version.clone();
                                state.catalog_loader = match inst.loader.kind() {
                                    LoaderKind::Fabric => "Fabric".to_owned(),
                                    LoaderKind::Forge => "Forge".to_owned(),
                                    LoaderKind::NeoForge => "NeoForge".to_owned(),
                                    _ => String::new(),
                                };
                                state.catalog_page = 0;
                                menu.close();
                            }
                        }
                    }
                });
                panel.add_space(14.0);
            }

            // 1. Game Version — bordered input + compact dropdown arrow
            panel.label(
                RichText::new(crate::i18n::tr("content.game_version"))
                    .strong()
                    .size(13.0),
            );
            panel.add_space(4.0);
            let typed_version = state.catalog_game_version.trim().to_ascii_lowercase();
            let dropdown_width = 40.0;
            let clear_width = if typed_version.is_empty() { 0.0 } else { 28.0 };
            let input_gap = 6.0;
            let text_width = (inner_width
                - dropdown_width
                - clear_width
                - if clear_width > 0.0 {
                    input_gap * 2.0
                } else {
                    input_gap
                })
            .max(60.0);

            panel.horizontal(|row| {
                row.spacing_mut().item_spacing.x = input_gap;
                row.spacing_mut().interact_size.y = 30.0;
                row.add_sized(
                    [text_width, 30.0],
                    egui::TextEdit::singleline(&mut state.catalog_game_version)
                        .align(egui::Align2::LEFT_CENTER)
                        .margin(egui::Margin::symmetric(10, 4))
                        .hint_text(if horizon_provider {
                            crate::i18n::tr("content.any_version_hint")
                        } else {
                            crate::i18n::tr("content.any_version")
                        }),
                );

                if !typed_version.is_empty()
                    && row
                        .add_sized(
                            [28.0, 30.0],
                            theme::soft(egui::RichText::new("×"))
                                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
                        )
                        .on_hover_text(crate::i18n::tr("content.clear_version"))
                        .clicked()
                {
                    state.catalog_game_version.clear();
                    state.catalog_page = 0;
                }

                let arrow_resp = row.add_sized(
                    [dropdown_width, 30.0],
                    theme::soft("").corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
                );
                let ar = arrow_resp.rect;
                let tri = vec![
                    egui::pos2(ar.center().x - 4.5, ar.center().y - 2.0),
                    egui::pos2(ar.center().x + 4.5, ar.center().y - 2.0),
                    egui::pos2(ar.center().x, ar.center().y + 3.0),
                ];
                row.painter().add(egui::Shape::convex_polygon(
                    tri,
                    if arrow_resp.hovered() {
                        egui::Color32::WHITE
                    } else {
                        theme::TEXT_MUTED
                    },
                    egui::Stroke::NONE,
                ));
                let menu_width = 180.0;
                egui::Popup::menu(&arrow_resp).show(|menu| {
                    menu.set_min_width(menu_width);
                    menu.set_max_width(menu_width);
                    if draw_filter_menu_row(
                        menu,
                        state.catalog_game_version.trim().is_empty(),
                        &crate::i18n::tr("content.any_version_option"),
                        None,
                    )
                    .clicked()
                    {
                        state.catalog_game_version.clear();
                        state.catalog_page = 0;
                        menu.close();
                    }
                    menu.separator();
                    let releases: Vec<String> = if horizon_provider {
                        let mut list = if state.catalog_available_versions.is_empty() {
                            state
                                .catalog_results
                                .iter()
                                .flat_map(|project| project.game_versions.iter().cloned())
                                .collect::<Vec<String>>()
                        } else {
                            state.catalog_available_versions.clone()
                        };
                        list.sort_by(|left, right| {
                            versions::compare_game_versions_desc(left, right)
                        });
                        list.dedup();
                        list.into_iter()
                            .filter(|version| {
                                typed_version.is_empty()
                                    || version.to_ascii_lowercase().contains(&typed_version)
                            })
                            .collect()
                    } else {
                        state
                            .versions
                            .iter()
                            .filter(|v| {
                                v.kind == stl_core::VersionKind::Release
                                    && (typed_version.is_empty()
                                        || v.id.to_ascii_lowercase().contains(&typed_version))
                            })
                            .map(|v| v.id.clone())
                            .collect()
                    };
                    if releases.is_empty() {
                        menu.label(
                            RichText::new(crate::i18n::tr("content.no_matches"))
                                .weak()
                                .size(12.0),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .max_height(240.0)
                            .show(menu, |scroll| {
                                for ver in releases {
                                    let selected = state.catalog_game_version.trim() == ver;
                                    if draw_filter_menu_row(scroll, selected, &ver, None).clicked()
                                    {
                                        state.catalog_game_version = ver;
                                        state.catalog_page = 0;
                                        scroll.close();
                                    }
                                }
                            });
                    }
                });
            });

            // 2. Loader dropdown (Horizon mods have no Java mod loader)
            if state.catalog_provider != "horizon" {
                match state.catalog_kind.as_str() {
                    "mods" | "modpacks" => {
                        panel.add_space(14.0);
                        panel.label(
                            RichText::new(crate::i18n::tr("content.mod_loader"))
                                .strong()
                                .size(13.0),
                        );
                        panel.add_space(4.0);
                        let loader_options = ["", "Fabric", "Forge", "NeoForge"];
                        let any_label = crate::i18n::tr("content.any");
                        let loader_labels: Vec<(&str, &str)> = loader_options
                            .iter()
                            .map(|&l| {
                                let lbl = if l.is_empty() { any_label.as_str() } else { l };
                                (l, lbl)
                            })
                            .collect();
                        draw_loader_dropdown(
                            panel,
                            "catalog-loader-filter",
                            &mut state.catalog_loader,
                            &loader_labels,
                            &any_label,
                            inner_width,
                            icons,
                        );

                        if state.catalog_kind == "mods" {
                            panel.add_space(14.0);
                            panel.label(
                                RichText::new(crate::i18n::tr("content.environment"))
                                    .strong()
                                    .size(13.0),
                            );
                            panel.add_space(4.0);
                            let env_options = [
                                ("", crate::i18n::tr("content.any_env")),
                                ("Client", crate::i18n::tr("content.env_client_only")),
                                ("Server", crate::i18n::tr("content.env_server_only")),
                                ("Client and Server", crate::i18n::tr("content.env_both")),
                            ];
                            let env_options: Vec<(&str, &str)> = env_options
                                .iter()
                                .map(|(value, label)| (*value, label.as_str()))
                                .collect();
                            let before_env = state.catalog_environment.clone();
                            draw_simple_dropdown(
                                panel,
                                "catalog-environment-filter",
                                &mut state.catalog_environment,
                                &env_options,
                                &crate::i18n::tr("content.any_env"),
                                inner_width,
                            );
                            if state.catalog_environment != before_env {
                                state.catalog_page = 0;
                            }
                        }
                    }
                    "shaders" => {
                        panel.add_space(14.0);
                        panel.label(
                            RichText::new(crate::i18n::tr("content.shader_loader"))
                                .strong()
                                .size(13.0),
                        );
                        panel.add_space(4.0);
                        let loader_options = ["", "Iris", "OptiFine", "Vanilla", "Canvas"];
                        let any_label = crate::i18n::tr("content.any");
                        let loader_labels: Vec<(&str, &str)> = loader_options
                            .iter()
                            .map(|&l| {
                                let lbl = if l.is_empty() { any_label.as_str() } else { l };
                                (l, lbl)
                            })
                            .collect();
                        draw_loader_dropdown(
                            panel,
                            "catalog-shader-loader-filter",
                            &mut state.catalog_loader,
                            &loader_labels,
                            &any_label,
                            inner_width,
                            icons,
                        );
                    }
                    "resourcepacks" | "datapacks" => {}
                    _ => {}
                }
            }

            panel.add_space(16.0);
            panel.separator();
            panel.add_space(12.0);
            let clear_btn = theme::tonal(
                RichText::new(crate::i18n::tr("content.clear_filters"))
                    .strong()
                    .color(if any_active {
                        theme::accent()
                    } else {
                        theme::TEXT_MUTED
                    }),
                any_active,
                theme::BG,
                theme::accent(),
            )
            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
            .min_size(egui::vec2(inner_width, 34.0));
            let clear_clicked = panel
                .allocate_ui_with_layout(
                    egui::vec2(inner_width, 34.0),
                    Layout::centered_and_justified(egui::Direction::LeftToRight),
                    |slot| slot.add_enabled(any_active, clear_btn).clicked(),
                )
                .inner;
            if clear_clicked {
                state.catalog_target_instance = None;
                state.catalog_game_version.clear();
                state.catalog_loader.clear();
                state.catalog_environment.clear();
                state.catalog_page = 0;
            }
        });
}

fn provider_button(ui: &mut egui::Ui, state: &mut State, provider: &str, label: &str) {
    let selected = state.catalog_provider == provider;
    let accent = match provider {
        "curseforge" => egui::Color32::from_rgb(241, 134, 64),
        "custom" | "custom-mine" => egui::Color32::from_rgb(168, 120, 240),
        "horizon" => egui::Color32::from_rgb(88, 166, 255),
        _ => egui::Color32::from_rgb(27, 217, 106),
    };
    if toolbar_pill(ui, label, selected, accent).clicked() {
        state.catalog_provider = provider.to_owned();
        state.catalog_page = 0;
        state.catalog_available_versions.clear();
        match provider {
            "custom" | "custom-mine" => {
                state.catalog_kind = "modpacks".to_owned();
                state.catalog_loader.clear();
                state.catalog_environment.clear();
                state.catalog_target_instance = None;
                state.catalog_game_version.clear();
                if provider == "custom-mine" {
                    state.catalog_sort = "updated".to_owned();
                }
            }
            "horizon" => {
                state.catalog_kind = "mods".to_owned();
                state.catalog_loader.clear();
                state.catalog_environment.clear();
                state.catalog_target_instance = None;
                state.catalog_game_version.clear();
            }
            _ => {}
        }
    }
}

fn draw_search(ui: &mut egui::Ui, state: &mut State) {
    let previous_size = state.catalog_page_size;
    let previous_sort = state.catalog_sort.clone();
    let previous_query = state.catalog_search.clone();
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 32.0),
        Layout::left_to_right(Align::Center),
        |bar| {
            bar.spacing_mut().item_spacing.x = 8.0;
            bar.spacing_mut().interact_size.y = 30.0;
            let available = bar.available_width();
            let control_width = 112.0 + 224.0 + 24.0;
            let search_width = (available - control_width).max(140.0);
            bar.add_sized(
                [search_width, 30.0],
                egui::TextEdit::singleline(&mut state.catalog_search)
                    .align(egui::Align2::LEFT_CENTER)
                    .font(egui::TextStyle::Body)
                    .margin(egui::Margin::symmetric(10, 4))
                    .hint_text(match state.catalog_provider.as_str() {
                        "custom" => crate::i18n::tr("content.search_shared_modpacks"),
                        "custom-mine" => crate::i18n::tr("content.search_my_modpacks"),
                        "horizon" => crate::i18n::tr("content.search_horizon_mods"),
                        _ => crate::i18n::tr("content.search_hint"),
                    }),
            );

            egui::ComboBox::from_id_salt("catalog-page-size")
                .selected_text(format!(
                    "{} / {}",
                    crate::i18n::tr("content.per_page"),
                    state.catalog_page_size
                ))
                .width(112.0)
                .truncate()
                .show_ui(bar, |menu| {
                    for amount in [5_usize, 10, 15, 20, 50, 100] {
                        menu.selectable_value(
                            &mut state.catalog_page_size,
                            amount,
                            amount.to_string(),
                        );
                    }
                });

            if state.catalog_sort == "published" {
                state.catalog_sort = "relevance".into();
            }
            egui::ComboBox::from_id_salt("catalog-sort")
                .selected_text(format!(
                    "{}: {}",
                    crate::i18n::tr("content.sort_by"),
                    match state.catalog_sort.as_str() {
                        "downloads" => crate::i18n::tr("content.sort_downloads"),
                        "updated" => crate::i18n::tr("content.sort_updated"),
                        _ => crate::i18n::tr("content.sort_relevance"),
                    }
                ))
                .width(224.0)
                .truncate()
                .show_ui(bar, |menu| {
                    menu.selectable_value(
                        &mut state.catalog_sort,
                        "relevance".into(),
                        crate::i18n::tr("content.sort_relevance"),
                    );
                    menu.selectable_value(
                        &mut state.catalog_sort,
                        "downloads".into(),
                        crate::i18n::tr("content.sort_downloads"),
                    );
                    menu.selectable_value(
                        &mut state.catalog_sort,
                        "updated".into(),
                        crate::i18n::tr("content.sort_updated"),
                    );
                });
        },
    );
    if previous_size != state.catalog_page_size
        || previous_sort != state.catalog_sort
        || previous_query != state.catalog_search
    {
        state.catalog_page = 0;
    }
    ui.add_space(12.0);
}

fn draw_results(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    if state.catalog_loading {
        ui.vertical_centered(|loading| {
            loading.add_space(38.0);
            loading.spinner();
            loading.label(crate::i18n::tr("content.loading_catalog"));
        });
        return;
    }

    if let Some(error) = state.catalog_error.as_ref() {
        ui.vertical_centered(|message| {
            message.add_space(26.0);
            message.colored_label(theme::ERROR, crate::i18n::tr("content.load_failed"));
            message.label(RichText::new(error).weak().size(12.5));
            if message.button(crate::i18n::tr("common.retry")).clicked() {
                state.catalog_search_key.clear();
            }
        });
        return;
    }

    if state.catalog_results.is_empty() {
        ui.vertical_centered(|empty| {
            empty.add_space(40.0);
            let message = if state.catalog_provider == "custom-mine"
                && state.catalog_search.trim().is_empty()
            {
                crate::i18n::tr("content.empty_custom_mine")
            } else {
                crate::i18n::tr("content.empty_results")
            };
            empty.label(RichText::new(message).weak());
        });
        return;
    }

    let projects = state.catalog_results.clone();
    // Reserve a dedicated rectangle at the very bottom of the results column for
    // pagination. The pager is positioned from the column's actual bounds, not
    // placed after the scroll area's content, so it cannot be pushed below view.
    const PAGER_FOOTER_HEIGHT: f32 = 56.0;
    const LIST_FOOTER_GAP: f32 = 8.0;
    const PAGER_BOTTOM_INSET: f32 = 14.0;
    let region_size = ui.available_size();
    ui.allocate_ui_with_layout(region_size, Layout::top_down(Align::Min), |panel| {
        let bounds = panel.max_rect();
        let pager_bottom = (bounds.bottom() - PAGER_BOTTOM_INSET).max(bounds.top());
        let pager_top = (pager_bottom - PAGER_FOOTER_HEIGHT).max(bounds.top());
        let list_bottom = (pager_top - LIST_FOOTER_GAP).max(bounds.top());
        let list_rect =
            egui::Rect::from_min_max(bounds.min, egui::pos2(bounds.right(), list_bottom));
        let pager_rect = egui::Rect::from_min_max(
            egui::pos2(bounds.left(), pager_top),
            egui::pos2(bounds.right(), pager_bottom),
        );

        panel.scope_builder(
            egui::UiBuilder::new()
                .max_rect(list_rect)
                .layout(Layout::top_down(Align::Min)),
            |list_ui| {
                list_ui.set_min_size(list_rect.size());
                egui::ScrollArea::both()
                    .id_salt("content-catalog-list")
                    .auto_shrink([false, false])
                    .max_height(list_rect.height().max(1.0))
                    .show(list_ui, |list| {
                        for project in &projects {
                            draw_item(list, state, core, project, icons);
                            list.add_space(10.0);
                        }
                    });
            },
        );

        panel.scope_builder(
            egui::UiBuilder::new()
                .max_rect(pager_rect)
                .layout(Layout::top_down(Align::Center)),
            |footer| {
                footer.set_min_size(pager_rect.size());
                draw_catalog_pagination(footer, state);
            },
        );
    });
}

fn draw_catalog_pagination(ui: &mut egui::Ui, state: &mut State) {
    let page_size = state.catalog_page_size.max(1);
    // CurseForge caps the searchable window at index + pageSize <= 10,000.
    let total_available = state.catalog_total_hits.map(|total| {
        if state.catalog_provider == "curseforge" {
            total.min(10_000)
        } else {
            total
        }
    });
    let provider_window_allows_next = state.catalog_provider != "curseforge"
        || (state.catalog_page + 1).saturating_mul(page_size) < 10_000;
    let fallback_has_next = state.catalog_results.len() >= page_size && provider_window_allows_next;
    let page_count = total_available
        .map(|total| total.div_ceil(page_size).max(1))
        .unwrap_or_else(|| state.catalog_page + if fallback_has_next { 2 } else { 1 });
    let current_page = state.catalog_page + 1;
    let can_previous = state.catalog_page > 0;
    let can_next = total_available
        .map(|total| (state.catalog_page + 1) * page_size < total)
        .unwrap_or(fallback_has_next);

    egui::Frame::new()
        .fill(theme::SURFACE_HI)
        .stroke(egui::Stroke::new(
            1.0,
            theme::SURFACE_HI.gamma_multiply(1.8),
        ))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 6))
        .show(ui, |footer| {
            footer.set_min_width(footer.available_width());
            footer.set_min_height(38.0);
            footer.horizontal(|pager| {
                pager.label(
                    RichText::new(
                        crate::i18n::tr("content.page_of")
                            .replace("{current}", &current_page.to_string())
                            .replace("{total}", &page_count.to_string()),
                    )
                    .strong()
                    .size(13.5)
                    .color(theme::TEXT_MUTED),
                );
                pager.with_layout(Layout::right_to_left(Align::Center), |right| {
                    if draw_chevron_button(right, false, can_next).clicked() {
                        state.catalog_page = state.catalog_page.saturating_add(1);
                    }
                    right.add_space(6.0);
                    if draw_chevron_button(right, true, can_previous).clicked() {
                        state.catalog_page = state.catalog_page.saturating_sub(1);
                    }
                });
            });
        });
}

fn draw_chevron_button(ui: &mut egui::Ui, left: bool, enabled: bool) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 32.0), sense);
    let visuals = ui.visuals();
    let fill = if !enabled {
        theme::SURFACE
    } else if response.hovered() {
        theme::SURFACE_HI
    } else {
        theme::SURFACE
    };
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(8), fill);
    let border = if !enabled {
        theme::TEXT_MUTED.gamma_multiply(0.30)
    } else if response.hovered() {
        theme::SURFACE_HI
    } else {
        theme::TEXT_MUTED.gamma_multiply(0.45)
    };
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(8),
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    let color = if enabled {
        visuals.text_color()
    } else {
        theme::TEXT_MUTED
    };
    let center = rect.center();
    // The previous-page control must visibly point left; next-page points right.
    let (tip_x, tail_x) = if left {
        (center.x - 3.5, center.x + 3.5)
    } else {
        (center.x + 3.5, center.x - 3.5)
    };
    let stroke = egui::Stroke::new(1.8, color);
    let tip = egui::pos2(tip_x, center.y);
    ui.painter()
        .line_segment([egui::pos2(tail_x, center.y - 5.0), tip], stroke);
    ui.painter()
        .line_segment([tip, egui::pos2(tail_x, center.y + 5.0)], stroke);
    response.on_hover_cursor(if enabled {
        egui::CursorIcon::PointingHand
    } else {
        egui::CursorIcon::NotAllowed
    })
}

fn draw_item(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    item: &CatalogProject,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    const AVATAR_SIZE: f32 = 92.0;
    const CARD_HEIGHT: f32 = MOD_CARD_HEIGHT;
    const ACTIONS_WIDTH: f32 = 198.0;
    const CUSTOM_ACTIONS_WIDTH: f32 = 236.0;
    const ROW_GAP: f32 = 16.0;

    let offers_like = matches!(
        item.provider,
        CatalogProvider::Custom | CatalogProvider::CustomMine
    );
    let actions_width = if offers_like {
        CUSTOM_ACTIONS_WIDTH
    } else {
        ACTIONS_WIDTH
    };

    let mut open_clicked = false;
    let card_id = ui.make_persistent_id((
        "catalog-project-tile",
        item.provider.as_str(),
        item.project_id.as_str(),
    ));
    let hovered_prev = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(card_id))
        .unwrap_or(false);
    let hover_t = theme::anim_bool(ui.ctx(), card_id.with("hover"), hovered_prev, 0.14);
    let border_color = egui::Color32::from_rgb(
        (theme::SURFACE_HI.r() as f32
            + (theme::accent().r() as f32 - theme::SURFACE_HI.r() as f32) * 0.55 * hover_t)
            as u8,
        (theme::SURFACE_HI.g() as f32
            + (theme::accent().g() as f32 - theme::SURFACE_HI.g() as f32) * 0.55 * hover_t)
            as u8,
        (theme::SURFACE_HI.b() as f32
            + (theme::accent().b() as f32 - theme::SURFACE_HI.b() as f32) * 0.55 * hover_t)
            as u8,
    );

    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(egui::Stroke::new(1.0, border_color))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .corner_radius(egui::CornerRadius::same(12))
        .show(ui, |card| {
            let min_card_width = AVATAR_SIZE + actions_width + 140.0 + ROW_GAP * 2.0;
            let card_width = card.available_width().max(min_card_width);
            card.set_min_width(card_width);
            card.set_max_width(card_width);

            card.allocate_ui_with_layout(
                egui::vec2(card_width, CARD_HEIGHT),
                Layout::left_to_right(Align::Center),
                |row| {
                    row.set_min_width(card_width);
                    row.set_max_width(card_width);

                    let row_rect = row.max_rect();
                    let tile_response = row
                        .interact(row_rect, card_id, egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(crate::i18n::tr("content.open_project"));
                    open_clicked = tile_response.clicked();
                    let hovered_now = tile_response.hovered()
                        || row.ctx().pointer_latest_pos().is_some_and(|pos| {
                            row_rect.contains(pos) && row.clip_rect().contains(pos)
                        });
                    row.ctx()
                        .data_mut(|data| data.insert_temp(card_id, hovered_now));

                    let avatar_top = row_rect.center().y - AVATAR_SIZE * 0.5;
                    let avatar_rect = egui::Rect::from_min_size(
                        egui::pos2(row_rect.left(), avatar_top),
                        egui::vec2(AVATAR_SIZE, AVATAR_SIZE),
                    );
                    let action_rect = egui::Rect::from_min_size(
                        egui::pos2(row_rect.right() - actions_width, row_rect.top()),
                        egui::vec2(actions_width, CARD_HEIGHT),
                    );
                    let info_left = avatar_rect.right() + ROW_GAP;
                    let info_right = action_rect.left() - ROW_GAP;
                    let info_width = (info_right - info_left).max(140.0);
                    let info_rect = egui::Rect::from_min_size(
                        egui::pos2(info_left, row_rect.top()),
                        egui::vec2(info_width, CARD_HEIGHT),
                    );

                    row.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(avatar_rect)
                            .layout(Layout::top_down(Align::Min)),
                        |avatar| draw_item_avatar(avatar, item, icons, AVATAR_SIZE),
                    );
                    let mut tags_top = 79.0;
                    row.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(info_rect)
                            .layout(Layout::top_down(Align::Min)),
                        |info| {
                            info.set_min_width(info_width);
                            info.set_max_width(info_width);
                            info.shrink_clip_rect(info_rect);
                            tags_top = draw_item_info(info, item, icons);
                        },
                    );
                    // Info text widgets are hover-only and would swallow clicks
                    // meant for the card, so add an explicit click target over
                    // the whole info column after drawing it.
                    let info_click = row
                        .interact(info_rect, card_id.with("info-click"), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(crate::i18n::tr("content.open_project"));
                    if info_click.clicked() {
                        open_clicked = true;
                    }
                    row.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(action_rect)
                            .layout(Layout::top_down(Align::Max)),
                        |actions| {
                            actions.set_min_width(actions_width);
                            actions.set_max_width(actions_width);

                            let button_rect = egui::Rect::from_min_size(
                                action_rect.min,
                                egui::vec2(actions_width, 42.0),
                            );
                            actions.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(button_rect)
                                    .layout(Layout::right_to_left(Align::Center)),
                                |button_row| {
                                    if state.catalog_provider == "custom-mine"
                                        && item.provider == CatalogProvider::Custom
                                    {
                                        button_row.spacing_mut().item_spacing.x = 6.0;
                                        let delete_clicked = button_row
                                            .add(
                                                theme::danger_soft(
                                                    RichText::new(crate::i18n::tr(
                                                        "content.delete",
                                                    ))
                                                    .strong()
                                                    .size(13.0),
                                                )
                                                .corner_radius(egui::CornerRadius::same(
                                                    theme::RADIUS_CONTROL,
                                                ))
                                                .min_size(egui::vec2(94.0, 36.0)),
                                            )
                                            .clicked();
                                        let update_clicked = button_row
                                            .add(
                                                theme::primary_sized(
                                                    &crate::i18n::tr("content.update"),
                                                    13.0,
                                                )
                                                .corner_radius(egui::CornerRadius::same(
                                                    theme::RADIUS_CONTROL,
                                                ))
                                                .min_size(egui::vec2(94.0, 36.0)),
                                            )
                                            .clicked();
                                        if delete_clicked {
                                            state.confirm_delete_custom_pack = Some(item.clone());
                                        }
                                        if update_clicked {
                                            state.select_update_instance_for = Some(item.clone());
                                        }
                                        if offers_like {
                                            button_row.spacing_mut().item_spacing.x = 6.0;
                                            draw_like_icon_button(
                                                button_row, state, core, item, 36.0,
                                            );
                                        }
                                    } else {
                                        if offers_like {
                                            button_row.spacing_mut().item_spacing.x = 6.0;
                                        }
                                        draw_add_to_instance_button(
                                            button_row, state, core, item, 188.0, 40.0,
                                        );
                                        if offers_like {
                                            draw_like_icon_button(
                                                button_row, state, core, item, 36.0,
                                            );
                                        }
                                    }
                                },
                            );

                            const STATS_HEIGHT: f32 = 22.0;
                            // Align the metrics row with the category chips on the
                            // left side of the card.
                            let stats_rect = egui::Rect::from_min_size(
                                egui::pos2(
                                    action_rect.right() - actions_width,
                                    action_rect.top() + tags_top,
                                ),
                                egui::vec2(actions_width, STATS_HEIGHT),
                            );
                            actions.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(stats_rect)
                                    .layout(Layout::right_to_left(Align::Center)),
                                |stats| draw_project_stats(stats, state, core, item),
                            );
                        },
                    );
                },
            );
        });

    if open_clicked {
        open_project(state, core, item);
    }
}

const MOD_CARD_HEIGHT: f32 = 112.0;

/// Draws title, author, description and tags. Returns the top offset of the
/// category chip row (relative to the start of the info column) so the action
/// column can align its metrics row with it.
fn draw_item_info(
    ui: &mut egui::Ui,
    item: &CatalogProject,
    icons: &HashMap<String, egui::TextureHandle>,
) -> f32 {
    let start_top = ui.cursor().top();
    ui.spacing_mut().item_spacing.y = 3.0;
    let meta_width = ui.available_width();
    ui::truncated_label(
        ui,
        &item.title,
        16.5,
        true,
        Some(egui::Color32::from_rgb(245, 247, 250)),
        meta_width,
    );
    let author = crate::i18n::tr("content.by_author").replace("{author}", &item.author);
    ui::truncated_label(
        ui,
        &author,
        12.0,
        false,
        Some(theme::TEXT_MUTED),
        meta_width,
    );
    // Reserve a fixed two-line description slot so the category chips keep a
    // consistent vertical position across cards regardless of summary length.
    ui.add_space(2.0);
    ui.allocate_ui_with_layout(
        egui::vec2(meta_width, 30.0),
        Layout::top_down(Align::Min),
        |description| {
            description.set_min_size(egui::vec2(meta_width, 30.0));
            if !item.description.is_empty() {
                ui::wrap_elided_label(
                    description,
                    &item.description,
                    12.8,
                    false,
                    Some(egui::Color32::from_rgb(190, 196, 206)),
                    meta_width,
                    2,
                );
            }
        },
    );
    ui.add_space(4.0);

    let tags = ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 24.0),
        Layout::left_to_right(Align::Center),
        |tags_row| {
            tags_row.shrink_clip_rect(tags_row.max_rect());
            tags_row.spacing_mut().item_spacing.x = 6.0;
            // Add tag widgets directly to this row. A nested `horizontal()` would
            // impose the default 36 px row height inside a 24 px row and push
            // the chips below the clip rect, cutting off their bottom edge.
            let environment = if item.environment == "Client" {
                crate::i18n::tr("content.env_client")
            } else if item.environment == "Server" {
                crate::i18n::tr("content.env_server")
            } else if item.environment == "Client and Server" {
                crate::i18n::tr("content.env_both")
            } else {
                "—".to_owned()
            };
            if environment != "—" {
                draw_tag(tags_row, &environment, theme::accent());
            }

            let mut shown_loaders = Vec::new();
            let mut shown_categories = 0usize;
            for category in &item.categories {
                if let Some(loader) = loader_category_name(category) {
                    if loader != "quilt"
                        && !shown_loaders.contains(&loader)
                        && shown_loaders.len() < 3
                    {
                        draw_loader_tag(tags_row, &loader, icons);
                        shown_loaders.push(loader);
                    }
                } else if shown_categories < 2 {
                    let pretty = format_category_label(category);
                    draw_tag(tags_row, &pretty, theme::TEXT_MUTED);
                    shown_categories += 1;
                }
            }
            for loader in &item.loaders {
                let normalized = normalized_loader(loader);
                if normalized != "quilt"
                    && !shown_loaders.contains(&normalized)
                    && shown_loaders.len() < 3
                {
                    draw_loader_tag(tags_row, &normalized, icons);
                    shown_loaders.push(normalized);
                }
            }
        },
    );
    // Chips are 22 px tall and centered in the 24 px row.
    tags.response.rect.top() - start_top + 1.0
}

pub(super) fn format_category_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for part in raw.split(['-', '_']).filter(|part| !part.is_empty()) {
        let mut chars = part.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(first.to_uppercase());
        out.push_str(chars.as_str());
    }
    if out.is_empty() { raw.to_owned() } else { out }
}

pub(super) fn draw_item_avatar(
    ui: &mut egui::Ui,
    item: &CatalogProject,
    icons: &HashMap<String, egui::TextureHandle>,
    avatar_size: f32,
) {
    let size = egui::vec2(avatar_size, avatar_size);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let icon_key = format!("{}:{}", item.provider.as_str(), item.project_id);
    if let Some(texture) = icons.get(&icon_key) {
        egui::Image::new((texture.id(), size))
            .fit_to_exact_size(size)
            .corner_radius(egui::CornerRadius::same(12))
            .paint_at(ui, rect);
    } else {
        let initials = item
            .title
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        let color = match item.provider {
            CatalogProvider::Modrinth => egui::Color32::from_rgb(75, 145, 104),
            CatalogProvider::CurseForge => egui::Color32::from_rgb(191, 119, 62),
            CatalogProvider::Custom | CatalogProvider::CustomMine => {
                egui::Color32::from_rgb(124, 86, 190)
            }
            CatalogProvider::Horizon => egui::Color32::from_rgb(48, 111, 196),
        };
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(12), color);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            initials,
            egui::FontId::proportional(28.0),
            egui::Color32::WHITE,
        );
    }
}

pub(super) fn draw_installed_mod_avatar(ui: &mut egui::Ui, path: &std::path::Path, size: f32) {
    let size_vec = egui::vec2(size, size);
    let (rect, _) = ui.allocate_exact_size(size_vec, egui::Sense::hover());
    let key = path.to_string_lossy().to_string();
    let id = egui::Id::unique(("installed-mod-detail-avatar", key.as_str()));
    let texture = match ui
        .ctx()
        .data_mut(|data| data.get_temp::<Option<egui::TextureHandle>>(id))
    {
        Some(entry) => entry,
        None => {
            let loaded = (|| {
                let bytes = std::fs::read(path).ok()?;
                let image = image::load_from_memory(&bytes).ok()?.to_rgba8();
                let color = egui::ColorImage::from_rgba_unmultiplied(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                );
                Some(ui.ctx().load_texture(
                    format!("installed-mod-detail:{key}"),
                    color,
                    egui::TextureOptions::LINEAR,
                ))
            })();
            ui.ctx()
                .data_mut(|data| data.insert_temp(id, loaded.clone()));
            loaded
        }
    };
    if let Some(texture) = texture {
        egui::Image::new((texture.id(), size_vec))
            .fit_to_exact_size(size_vec)
            .corner_radius(egui::CornerRadius::same(12))
            .paint_at(ui, rect);
    } else {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(12), theme::SURFACE_HI);
    }
}

pub(super) fn send_like_toggle(state: &mut State, core: &Core, project: &CatalogProject) {
    if !matches!(
        project.provider,
        CatalogProvider::Custom | CatalogProvider::CustomMine
    ) {
        return;
    }
    state.catalog_next_install_request_id =
        state.catalog_next_install_request_id.wrapping_add(1).max(1);
    core.send(Command::ToggleCustomModpackLike {
        request_id: state.catalog_next_install_request_id,
        project_id: project.project_id.clone(),
    });
}

pub(super) fn draw_project_stats(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
) {
    // Keep the three metrics inside the fixed action column. Each metric gets
    // one third of the row, truncates its value when needed, and is right-aligned
    // within that cell so large values can never escape the tile bounds.
    let like_clickable = matches!(
        project.provider,
        CatalogProvider::Custom | CatalogProvider::CustomMine
    );
    let metrics = [
        (MetricIcon::Update, format_days_ago(&project.updated)),
        (
            MetricIcon::Like,
            if project.follows > 0 || like_clickable {
                format_count(project.follows)
            } else {
                "—".to_owned()
            },
        ),
        (MetricIcon::Download, format_count(project.downloads)),
    ];
    let color = theme::TEXT_MUTED;
    let like_color = if project.liked {
        egui::Color32::from_rgb(236, 90, 120)
    } else {
        theme::TEXT_MUTED
    };
    let font_id = egui::FontId::proportional(11.5);
    let icon_width = 12.0;
    let icon_gap = 3.0;
    let bounds = ui.max_rect();
    let cell_width = (bounds.width() / metrics.len() as f32).max(0.0);
    let center_y = bounds.center().y;
    let painter = ui.painter().with_clip_rect(bounds);
    let mut like_clicked = false;

    for (index, (icon, value)) in metrics.iter().enumerate() {
        let cell_left = bounds.left() + cell_width * index as f32;
        let cell_right = if index + 1 == metrics.len() {
            bounds.right()
        } else {
            cell_left + cell_width
        };
        let is_like = matches!(icon, MetricIcon::Like);
        let value_color = if is_like && project.liked {
            like_color
        } else {
            color
        };
        let text_max_width = (cell_right - cell_left - icon_width - icon_gap - 3.0).max(0.0);
        let fitted_value = fit_metric_text(ui, value, &font_id, value_color, text_max_width);
        let galley = painter.layout_no_wrap(fitted_value.clone(), font_id.clone(), value_color);
        let group_width = icon_width + icon_gap + galley.size().x;
        let x = (cell_right - group_width).max(cell_left);
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(x, center_y - icon_width * 0.5),
            egui::vec2(icon_width, icon_width),
        );
        let icon_color = if is_like && like_clickable {
            like_color
        } else if is_like {
            egui::Color32::from_rgb(222, 92, 112)
        } else {
            color
        };
        paint_project_metric_icon(&painter, icon_rect, *icon, icon_color);
        let (hit_rect, sense) = if is_like && like_clickable {
            (
                egui::Rect::from_min_max(
                    egui::pos2(cell_left, bounds.top()),
                    egui::pos2(cell_right, bounds.bottom()),
                ),
                egui::Sense::click(),
            )
        } else {
            (icon_rect, egui::Sense::hover())
        };
        let mut response = ui.interact(
            hit_rect,
            ui.scope_id().with(("project-metric", index)),
            sense,
        );
        if is_like && like_clickable {
            response = response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(if project.liked {
                    crate::i18n::tr("content.unlike")
                } else {
                    crate::i18n::tr("content.like")
                });
            if response.clicked() {
                like_clicked = true;
            }
        } else {
            response.on_hover_text(match icon {
                MetricIcon::Download => {
                    crate::i18n::tr("content.tooltip_downloads").replace("{value}", value)
                }
                MetricIcon::Like => {
                    crate::i18n::tr("content.tooltip_likes").replace("{value}", value)
                }
                MetricIcon::Update => {
                    crate::i18n::tr("content.tooltip_updated").replace("{value}", value)
                }
            });
        }
        painter.text(
            egui::pos2(x + icon_width + icon_gap, center_y),
            egui::Align2::LEFT_CENTER,
            fitted_value,
            font_id.clone(),
            value_color,
        );
    }
    if like_clicked {
        send_like_toggle(state, core, project);
    }
}

/// Square heart button shown on custom modpack cards and project pages.
pub(super) fn draw_like_icon_button(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    size: f32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    let hovered = response.hovered();
    let liked = project.liked;
    let heart_red = egui::Color32::from_rgb(236, 90, 120);
    let fill = if liked {
        heart_red.gamma_multiply(if hovered { 0.32 } else { 0.22 })
    } else if hovered {
        theme::SURFACE_HI
    } else {
        theme::SURFACE
    };
    let stroke_color = if liked {
        heart_red.gamma_multiply(0.85)
    } else if hovered {
        heart_red.gamma_multiply(0.65)
    } else {
        theme::SURFACE_HI
    };
    let radius = egui::CornerRadius::same(theme::RADIUS_CONTROL);
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        egui::Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    let icon_size = (size * 0.42).clamp(12.0, 18.0);
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(icon_size, icon_size));
    paint_project_metric_icon(
        ui.painter(),
        icon_rect,
        MetricIcon::Like,
        if liked {
            egui::Color32::from_rgb(255, 110, 145)
        } else {
            egui::Color32::from_rgb(214, 84, 108)
        },
    );
    let count_text = format_count(project.follows);
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(
            if liked {
                crate::i18n::tr("content.unlike_with_count")
            } else {
                crate::i18n::tr("content.like_with_count")
            }
            .replace("{count}", &count_text),
        );
    if response.clicked() {
        send_like_toggle(state, core, project);
    }
    response
}

fn fit_metric_text(
    ui: &egui::Ui,
    value: &str,
    font_id: &egui::FontId,
    color: egui::Color32,
    max_width: f32,
) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    let fits = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font_id.clone(), color)
            .size()
            .x
            <= max_width
    };
    if fits(value) {
        return value.to_owned();
    }

    // Truncate one character at a time in place instead of rebuilding and
    // re-collecting the whole string on every iteration.
    let ellipsis = '…';
    let mut candidate = String::with_capacity(value.len() + ellipsis.len_utf8());
    candidate.push_str(value);
    candidate.push(ellipsis);
    loop {
        let body_len = candidate.len() - ellipsis.len_utf8();
        if body_len == 0 {
            return if fits("…") {
                ellipsis.to_string()
            } else {
                String::new()
            };
        }
        let new_body_len = candidate[..body_len]
            .char_indices()
            .next_back()
            .map(|(index, _)| index)
            .unwrap_or(0);
        candidate.truncate(new_body_len);
        candidate.push(ellipsis);
        if fits(&candidate) {
            return candidate;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum MetricIcon {
    Download,
    Like,
    Update,
}

pub(super) fn paint_project_metric_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    icon: MetricIcon,
    color: egui::Color32,
) {
    let stroke = egui::Stroke::new(1.3, color);
    let c = rect.center();
    match icon {
        MetricIcon::Download => {
            painter.line_segment(
                [
                    egui::pos2(c.x, rect.top() + 1.0),
                    egui::pos2(c.x, rect.bottom() - 5.0),
                ],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x - 3.5, c.y + 1.0), egui::pos2(c.x, c.y + 4.5)],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(c.x + 3.5, c.y + 1.0), egui::pos2(c.x, c.y + 4.5)],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(rect.left() + 1.0, rect.bottom() - 1.0),
                    egui::pos2(rect.right() - 1.0, rect.bottom() - 1.0),
                ],
                stroke,
            );
        }
        MetricIcon::Like => {
            let points = vec![
                egui::pos2(c.x, rect.bottom() - 1.0),
                egui::pos2(rect.left() + 1.2, c.y + 1.2),
                egui::pos2(rect.left() + 0.8, c.y - 2.0),
                egui::pos2(rect.left() + 2.2, rect.top() + 1.2),
                egui::pos2(c.x - 1.0, rect.top() + 3.6),
                egui::pos2(c.x + 1.0, rect.top() + 3.6),
                egui::pos2(rect.right() - 2.2, rect.top() + 1.2),
                egui::pos2(rect.right() - 0.8, c.y - 2.0),
                egui::pos2(rect.right() - 1.2, c.y + 1.2),
            ];
            painter.add(egui::Shape::convex_polygon(
                points,
                color,
                egui::Stroke::NONE,
            ));
        }
        MetricIcon::Update => {
            painter.circle_stroke(c, 6.0, stroke);
            painter.line_segment([c, egui::pos2(c.x, c.y - 3.5)], stroke);
            painter.line_segment([c, egui::pos2(c.x + 3.0, c.y + 1.5)], stroke);
        }
    }
}

pub(super) fn format_days_ago(timestamp: &str) -> String {
    let Some(date_days) = iso_date_days(timestamp) else {
        return "—".to_owned();
    };
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| (duration.as_secs() / 86_400) as i64)
        .unwrap_or(date_days);
    let days = today.saturating_sub(date_days).max(0);
    crate::i18n::tr("content.days_ago").replace("{days}", &days.to_string())
}

pub(super) fn iso_date_days(timestamp: &str) -> Option<i64> {
    let date = timestamp.trim().split('T').next()?;
    let mut parts = date.split('-');
    let year = parts.next()?.parse::<i64>().ok()?;
    let month = parts.next()?.parse::<i64>().ok()?;
    let day = parts.next()?.parse::<i64>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let adjusted_year = year - if month <= 2 { 1 } else { 0 };
    let era = if adjusted_year >= 0 {
        adjusted_year
    } else {
        adjusted_year - 399
    } / 400;
    let year_of_era = adjusted_year - era * 400;
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

fn modpack_provider_key(provider: CatalogProvider) -> &'static str {
    match provider {
        CatalogProvider::Modrinth => "modrinth",
        CatalogProvider::CurseForge => "curseforge",
        CatalogProvider::Custom | CatalogProvider::CustomMine => "custom",
        CatalogProvider::Horizon => "horizon",
    }
}

/// Finds an instance that already contains this catalog modpack.
pub(super) fn installed_modpack_instance<'a>(
    state: &'a State,
    project: &CatalogProject,
) -> Option<&'a Instance> {
    let provider_key = modpack_provider_key(project.provider);
    state
        .instances
        .iter()
        .find(|instance| {
            instance.modpack.as_ref().is_some_and(|origin| {
                origin.provider == provider_key && origin.project_id == project.project_id
            })
        })
        .or_else(|| {
            // Legacy installs created before modpack origin metadata was stored:
            // catalog installs name the instance after the pack title.
            let title = project.title.trim();
            (!title.is_empty()).then(|| {
                state.instances.iter().find(|instance| {
                    instance.modpack.is_none()
                        && instance.loader.kind() != LoaderKind::Horizon
                        && instance.name.trim().eq_ignore_ascii_case(title)
                })
            })?
        })
}

pub(super) fn draw_add_to_instance_button(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    min_width: f32,
    height: f32,
) {
    let label_text = crate::i18n::tr("content.add_to_instance");
    if project.kind == "modpacks" {
        if let Some(installed) = installed_modpack_instance(state, project).cloned() {
            let updating = state.is_catalog_installing(&project.title);
            let button_width = ((min_width - 6.0) / 2.0).max(60.0);
            let (update_clicked, delete_clicked) = ui
                .allocate_ui_with_layout(
                    egui::vec2(min_width, height),
                    Layout::left_to_right(Align::Center),
                    |row| {
                        row.spacing_mut().item_spacing.x = 6.0;
                        let delete = row
                            .add_enabled(
                                !updating,
                                theme::danger_soft(
                                    RichText::new(crate::i18n::tr("content.delete"))
                                        .strong()
                                        .size(13.0),
                                )
                                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                                .min_size(egui::vec2(button_width, height))
                                .truncate(),
                            )
                            .clicked();
                        let update = row
                            .add_enabled(
                                !updating,
                                theme::primary_sized(&crate::i18n::tr("content.update"), 13.0)
                                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                                    .min_size(egui::vec2(button_width, height))
                                    .truncate(),
                            )
                            .clicked();
                        (update, delete)
                    },
                )
                .inner;
            if update_clicked {
                state.catalog_next_install_request_id =
                    state.catalog_next_install_request_id.wrapping_add(1).max(1);
                core.send(Command::UpdateCatalogModpack {
                    request_id: state.catalog_next_install_request_id,
                    instance: installed.id.clone(),
                    request: CatalogAutoInstallRequest {
                        provider: project.provider,
                        project_id: project.project_id.clone(),
                        project_title: project.title.clone(),
                        kind: project.kind.clone(),
                        icon_url: project.icon_url.clone(),
                    },
                });
            }
            if delete_clicked {
                state.confirm_delete_content_instance = Some(installed.id.clone());
            }
            return;
        }
        let install_label = crate::i18n::tr("content.install_modpack");
        let installing = state.is_catalog_installing(&project.title);
        let clicked = ui
            .allocate_ui_with_layout(
                egui::vec2(min_width, height),
                Layout::centered_and_justified(egui::Direction::LeftToRight),
                |slot| {
                    slot.add_enabled(
                        !installing,
                        theme::primary_sized(&install_label, 13.5)
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                            .min_size(egui::vec2(min_width, height))
                            .truncate(),
                    )
                    .clicked()
                },
            )
            .inner;
        if clicked {
            state.catalog_next_install_request_id =
                state.catalog_next_install_request_id.wrapping_add(1).max(1);
            core.send(Command::InstallCatalogModpack {
                request_id: state.catalog_next_install_request_id,
                request: CatalogAutoInstallRequest {
                    provider: project.provider,
                    project_id: project.project_id.clone(),
                    project_title: project.title.clone(),
                    kind: project.kind.clone(),
                    icon_url: project.icon_url.clone(),
                },
            });
        }
        return;
    }
    if !matches!(project.kind.as_str(), "mods" | "shaders" | "resourcepacks") {
        ui.add_enabled(
            false,
            theme::neutral(label_text)
                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                .min_size(egui::vec2(min_width, height))
                .truncate(),
        );
        return;
    }

    let installing = state.is_catalog_installing(&project.title);
    let target_instance = state
        .catalog_target_instance
        .as_deref()
        .and_then(|tid| state.instances.iter().find(|i| i.id == tid).cloned());
    let response = ui
        .allocate_ui_with_layout(
            egui::vec2(min_width, height),
            Layout::centered_and_justified(egui::Direction::LeftToRight),
            |slot| {
                slot.add_enabled(
                    !installing,
                    theme::primary_sized(&label_text, 13.5)
                        .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                        .min_size(egui::vec2(min_width, height))
                        .truncate(),
                )
            },
        )
        .inner;
    if let Some(target) = target_instance {
        if response
            .on_hover_text(format!("→ {}", target.name))
            .clicked()
        {
            send_auto_install(state, core, project, &target.id);
        }
        return;
    }
    egui::Popup::menu(&response).show(|menu| {
        let menu_width = min_width.max(300.0).min(380.0);
        menu.set_min_width(menu_width);
        menu.set_max_width(menu_width);
        menu.label(RichText::new(crate::i18n::tr("content.choose_instance")).strong());
        let horizon_project = project.provider == CatalogProvider::Horizon;
        let instances: Vec<Instance> = state
            .instances
            .iter()
            .filter(|instance| !horizon_project || instance.loader.kind() == LoaderKind::Horizon)
            .cloned()
            .collect();
        if instances.is_empty() {
            let empty_text = if horizon_project {
                crate::i18n::tr("content.no_horizon_instances_dot")
            } else {
                crate::i18n::tr("content.no_instances")
            };
            menu.label(empty_text);
        }
        for instance in &instances {
            let loader = loader_kind_label(instance.loader.kind());
            let requires_mod_loader = project.kind == "mods" && !horizon_project;
            let supported_loader = if horizon_project {
                instance.loader.kind() == LoaderKind::Horizon
            } else {
                !requires_mod_loader
                    || !matches!(
                        instance.loader.kind(),
                        LoaderKind::Vanilla | LoaderKind::Horizon
                    )
            };
            let metadata_suggests_compatible = (project.game_versions.is_empty()
                || project
                    .game_versions
                    .iter()
                    .any(|version| version == &instance.version))
                && (!requires_mod_loader
                    || project.loaders.is_empty()
                    || project
                        .loaders
                        .iter()
                        .any(|loader| loader_matches(loader, instance.loader.kind())));
            let enabled = supported_loader && !instance.version.is_empty();
            if draw_instance_picker_row(menu, instance, loader, false, enabled).clicked() {
                send_auto_install(state, core, project, &instance.id);
                menu.close();
            }
            if !supported_loader {
                let note = if horizon_project {
                    crate::i18n::tr("content.note_horizon_requires_horizon")
                } else {
                    crate::i18n::tr("content.note_mods_require_loader")
                };
                menu.label(RichText::new(note).weak().small());
            } else if !metadata_suggests_compatible {
                let note = crate::i18n::tr("content.note_compatibility_verified")
                    .replace("{name}", &instance.name);
                ui::wrap_elided_label(
                    menu,
                    &note,
                    10.5,
                    false,
                    Some(theme::TEXT_MUTED.gamma_multiply(0.85)),
                    menu.available_width(),
                    2,
                );
            }
        }
        menu.separator();
        if menu
            .add(
                theme::neutral(crate::i18n::tr("content.create_instance_and_add"))
                    .truncate()
                    .min_size(egui::vec2(menu.available_width(), 30.0)),
            )
            .clicked()
        {
            state.catalog_pending_install = Some(CatalogAutoInstallRequest {
                provider: project.provider,
                project_id: project.project_id.clone(),
                project_title: project.title.clone(),
                kind: project.kind.clone(),
                icon_url: project.icon_url.clone(),
            });
            let mut draft = Instance::default();
            draft.name = format!("{} Instance", project.title);
            draft.version = project
                .game_versions
                .iter()
                .find(|supported| {
                    state.versions.iter().any(|version| {
                        version.id.as_str() == supported.as_str()
                            && version.kind == stl_core::VersionKind::Release
                    })
                })
                .cloned()
                .or_else(|| project.game_versions.first().cloned())
                .unwrap_or_default();
            draft.loader = preferred_instance_loader(project);
            editor::open(state, core, draft);
            menu.close();
        }
    });
}

fn preferred_instance_loader(project: &CatalogProject) -> Loader {
    if project.provider == CatalogProvider::Horizon {
        return Loader::Horizon;
    }
    for candidate in ["fabric", "forge", "neoforge"] {
        if project
            .loaders
            .iter()
            .any(|loader| normalized_loader(loader) == candidate)
        {
            return match candidate {
                "forge" => Loader::Forge {
                    version: String::new(),
                },
                "neoforge" => Loader::NeoForge {
                    version: String::new(),
                },
                _ => Loader::Fabric {
                    version: String::new(),
                },
            };
        }
    }
    // CurseForge search results do not always include loader metadata; Fabric
    // is a safe initial choice, and the instance editor lets the user change it.
    Loader::Fabric {
        version: String::new(),
    }
}

/// Open a matched installed mod or shaderpack in the launcher's native
/// project page. Returns false only when the installed-file record does not
/// contain a safe provider/project identifier (legacy cache entry).
pub(crate) fn open_installed_project_page(
    state: &mut State,
    core: &Core,
    file: &InstanceFile,
) -> bool {
    let provider = match file.provider.as_deref() {
        Some("Modrinth") => CatalogProvider::Modrinth,
        Some("CurseForge") => CatalogProvider::CurseForge,
        Some("Horizon") => CatalogProvider::Horizon,
        _ => return false,
    };
    let project_id = file.project_id.clone().or_else(|| {
        if provider == CatalogProvider::Modrinth {
            file.project_url
                .as_deref()
                .and_then(|url| url.split('/').filter(|part| !part.is_empty()).last())
                .filter(|slug| !slug.is_empty() && slug.len() <= 128)
                .map(str::to_owned)
        } else {
            None
        }
    });
    let Some(project_id) = project_id else {
        return false;
    };

    let kind = match file.category.as_str() {
        "mods" => "mods",
        "shaderpacks" => "shaders",
        _ => return false,
    };
    let project = CatalogProject {
        provider,
        project_id,
        kind: kind.to_owned(),
        title: file.name.clone(),
        author: file.author.clone().unwrap_or_else(|| {
            if provider == CatalogProvider::Horizon {
                "Horizon".to_owned()
            } else {
                "Unknown author".to_owned()
            }
        }),
        description: String::new(),
        icon_url: None,
        downloads: 0,
        follows: 0,
        liked: false,
        version: None,
        version_type: None,
        published: String::new(),
        updated: String::new(),
        categories: Vec::new(),
        game_versions: Vec::new(),
        loaders: Vec::new(),
        environment: "unknown".to_owned(),
    };

    state.catalog_return_screen = Some(Screen::InstanceDetails);
    state.catalog_local_icon_path = file.icon_path.clone();
    state.catalog_selected_project = Some(project.clone());
    state.catalog_detail_tab = "description".into();
    state.screen = Screen::Content;
    ensure_project_details_loaded(state, core, &project);
    true
}

fn open_project(state: &mut State, core: &Core, project: &CatalogProject) {
    state.catalog_return_screen = None;
    state.catalog_local_icon_path = None;
    state.catalog_selected_project = Some(project.clone());
    state.catalog_detail_tab = "description".into();
    ensure_project_details_loaded(state, core, project);
}

pub(super) fn ensure_project_details_loaded(
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
) {
    let request_key = format!("{}:{}", project.provider.as_str(), project.project_id);
    if state.catalog_detail_key.as_deref() == Some(request_key.as_str()) {
        return;
    }
    state.catalog_detail_key = Some(request_key.clone());
    state.catalog_detail = None;
    state.catalog_detail_loading = true;
    state.catalog_detail_error = None;
    state.catalog_versions_for = None;
    state.catalog_versions.clear();
    state.catalog_versions_error = None;
    state.catalog_versions_loading = false;
    core.send(Command::LoadCatalogDetails(CatalogDetailsRequest {
        request_key,
        provider: project.provider,
        project_id: project.project_id.clone(),
        kind: project.kind.clone(),
    }));
}

#[derive(Clone, Copy)]
pub(super) enum IconButtonKind {
    Back,
    External,
}

/// Draw a compact text button with a vector icon. The icon is painted from lines,
/// so it remains visible even when the system font has no arrow glyphs.
pub(super) fn draw_icon_text_button(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    height: f32,
    kind: IconButtonKind,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let visuals = if response.is_pointer_button_down_on() {
        &ui.visuals().widgets.active
    } else if response.hovered() {
        &ui.visuals().widgets.hovered
    } else {
        &ui.visuals().widgets.inactive
    };

    ui.painter()
        .rect_filled(rect, visuals.corner_radius, visuals.bg_fill);
    ui.painter().rect_stroke(
        rect,
        visuals.corner_radius,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );

    let center = egui::pos2(rect.left() + 17.0, rect.center().y);
    let stroke = egui::Stroke::new(1.7, visuals.text_color());
    match kind {
        IconButtonKind::Back => {
            let tip = egui::pos2(center.x - 6.0, center.y);
            ui.painter()
                .line_segment([egui::pos2(center.x + 6.0, center.y), tip], stroke);
            ui.painter()
                .line_segment([tip, tip + egui::vec2(5.0, -5.0)], stroke);
            ui.painter()
                .line_segment([tip, tip + egui::vec2(5.0, 5.0)], stroke);
        }
        IconButtonKind::External => {
            let left = center.x - 6.0;
            let right = center.x + 3.0;
            let top = center.y - 4.0;
            let bottom = center.y + 6.0;
            ui.painter().line_segment(
                [egui::pos2(left, top + 2.0), egui::pos2(left, bottom)],
                stroke,
            );
            ui.painter().line_segment(
                [egui::pos2(left, bottom), egui::pos2(right, bottom)],
                stroke,
            );
            ui.painter().line_segment(
                [egui::pos2(right, bottom), egui::pos2(right, center.y + 2.0)],
                stroke,
            );
            let tip = egui::pos2(center.x + 7.0, center.y - 7.0);
            ui.painter()
                .line_segment([egui::pos2(center.x - 1.0, center.y + 1.0), tip], stroke);
            ui.painter()
                .line_segment([tip, tip + egui::vec2(-6.0, 0.0)], stroke);
            ui.painter()
                .line_segment([tip, tip + egui::vec2(0.0, 6.0)], stroke);
        }
    }

    ui.painter().text(
        egui::pos2(rect.left() + 34.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.5),
        visuals.text_color(),
    );

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn send_auto_install(
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    instance_id: &str,
) {
    state.catalog_next_install_request_id =
        state.catalog_next_install_request_id.wrapping_add(1).max(1);
    core.send(Command::InstallCatalogAuto {
        request_id: state.catalog_next_install_request_id,
        instance: instance_id.to_owned(),
        request: CatalogAutoInstallRequest {
            provider: project.provider,
            project_id: project.project_id.clone(),
            project_title: project.title.clone(),
            kind: project.kind.clone(),
            icon_url: project.icon_url.clone(),
        },
    });
}

pub(super) fn send_manual_install(
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    version: &CatalogVersion,
    instance_id: &str,
) {
    state.catalog_next_install_request_id =
        state.catalog_next_install_request_id.wrapping_add(1).max(1);
    core.send(Command::InstallCatalogVersion {
        request_id: state.catalog_next_install_request_id,
        instance: instance_id.to_owned(),
        request: CatalogInstallRequest {
            provider: project.provider,
            project_id: project.project_id.clone(),
            project_title: project.title.clone(),
            kind: project.kind.clone(),
            version: version.clone(),
        },
    });
}

pub(crate) fn description_image_texture_key(project: &CatalogProject, url: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    format!(
        "gallery:{}:{}:{:016x}",
        project.provider.as_str(),
        project.project_id,
        hasher.finish(),
    )
}

pub(crate) fn draw_tag(ui: &mut egui::Ui, label: &str, color: egui::Color32) {
    const TAG_HEIGHT: f32 = 22.0;
    let font = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, color);
    let width = galley.size().x + 16.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, TAG_HEIGHT), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(theme::RADIUS_BADGE),
        color.gamma_multiply(0.16),
    );
    ui.painter().galley(
        egui::pos2(rect.left() + 8.0, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
}

pub(super) fn draw_loader_tag(
    ui: &mut egui::Ui,
    loader: &str,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    if normalized_loader(loader) == "quilt" {
        return;
    }
    const TAG_HEIGHT: f32 = 22.0;
    const ICON_SIZE: f32 = 13.0;
    let label = loader_display(loader);
    let color = theme::WARNING;
    let font = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(label, font, color);
    let width = 7.0 + ICON_SIZE + 5.0 + galley.size().x + 8.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, TAG_HEIGHT), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(6),
        color.gamma_multiply(0.14),
    );
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 7.0 + ICON_SIZE * 0.5, rect.center().y),
        egui::vec2(ICON_SIZE, ICON_SIZE),
    );
    paint_loader_icon_at(ui, icon_rect, loader, icons);
    ui.painter().galley(
        egui::pos2(
            icon_rect.right() + 5.0,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        color,
    );
}

/// Renders one instance choice as: `[icon]  Name   Loader   Version`.
fn instance_picker_texture(
    ui: &egui::Ui,
    instance: &Instance,
    draw_size: f32,
) -> Option<egui::TextureHandle> {
    let path = instance.icon_path.as_ref()?;
    let pixels = (draw_size * 2.0).round().clamp(16.0, 256.0) as u32;
    let id = egui::Id::unique((
        "content-instance-picker-icon",
        path.display().to_string(),
        pixels,
    ));
    if let Some(cached) = ui
        .ctx()
        .data_mut(|data| data.get_temp::<Option<egui::TextureHandle>>(id))
    {
        return cached;
    }
    let loaded = (|| {
        let bytes = std::fs::read(path).ok()?;
        let decoded = image::load_from_memory(&bytes).ok()?.to_rgba8();
        let side = decoded.width().min(decoded.height());
        if side == 0 {
            return None;
        }
        let crop_x = (decoded.width() - side) / 2;
        let crop_y = (decoded.height() - side) / 2;
        let square = image::imageops::crop_imm(&decoded, crop_x, crop_y, side, side).to_image();
        let mut icon = image::imageops::resize(
            &square,
            pixels,
            pixels,
            image::imageops::FilterType::Triangle,
        );
        crate::catalog_images::round_icon_corners(&mut icon);
        let color = egui::ColorImage::from_rgba_unmultiplied(
            [icon.width() as usize, icon.height() as usize],
            icon.as_raw(),
        );
        Some(ui.ctx().load_texture(
            format!("content-instance-picker-icon:{}:{pixels}", path.display()),
            color,
            egui::TextureOptions::LINEAR,
        ))
    })();
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, loaded.clone()));
    loaded
}

fn draw_instance_picker_row(
    ui: &mut egui::Ui,
    instance: &Instance,
    loader: &str,
    selected: bool,
    enabled: bool,
) -> egui::Response {
    let width = ui.available_width().max(220.0);
    let height = 30.0;
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), sense);
    let hover = enabled && response.hovered();
    let fill = if selected {
        theme::accent().gamma_multiply(0.20)
    } else if hover {
        theme::SURFACE_HI
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(theme::RADIUS_BADGE), fill);

    // Real instance icon when available, otherwise a compact colored initial.
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        egui::vec2(20.0, 20.0),
    );
    if let Some(texture) = instance_picker_texture(ui, instance, 20.0) {
        let color = if enabled {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_white_alpha(120)
        };
        ui.painter().image(
            texture.id(),
            icon_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            color,
        );
        if enabled {
            ui.painter().rect_stroke(
                icon_rect,
                egui::CornerRadius::same(5),
                egui::Stroke::new(1.0, theme::SURFACE_HI),
                egui::StrokeKind::Inside,
            );
        }
    } else {
        let badge_color = match instance.loader.kind() {
            LoaderKind::Fabric => egui::Color32::from_rgb(189, 169, 134),
            LoaderKind::Forge => egui::Color32::from_rgb(112, 130, 178),
            LoaderKind::NeoForge => egui::Color32::from_rgb(222, 128, 60),
            LoaderKind::Horizon => egui::Color32::from_rgb(76, 175, 255),
            LoaderKind::Vanilla => egui::Color32::from_rgb(92, 172, 92),
        };
        ui.painter().rect_filled(
            icon_rect,
            egui::CornerRadius::same(5),
            badge_color.gamma_multiply(if enabled { 0.28 } else { 0.14 }),
        );
        let initial = instance
            .name
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "M".to_owned());
        ui.painter().text(
            icon_rect.center(),
            egui::Align2::CENTER_CENTER,
            initial,
            egui::FontId::proportional(11.0),
            if enabled {
                badge_color
            } else {
                theme::TEXT_MUTED
            },
        );
    }

    let name_color = if !enabled {
        theme::TEXT_MUTED.gamma_multiply(0.55)
    } else if selected {
        theme::accent()
    } else {
        egui::Color32::WHITE
    };
    let meta_color = if enabled {
        theme::TEXT_MUTED
    } else {
        theme::TEXT_MUTED.gamma_multiply(0.5)
    };
    let text_x = icon_rect.right() + 8.0;
    let ver_galley = ui.painter().layout_no_wrap(
        instance.version.clone(),
        egui::FontId::proportional(11.5),
        meta_color,
    );
    let loader_galley = ui.painter().layout_no_wrap(
        loader.to_owned(),
        egui::FontId::proportional(11.5),
        meta_color,
    );
    let ver_x = rect.right() - 8.0 - ver_galley.size().x;
    let loader_x = ver_x - 8.0 - loader_galley.size().x;
    let name_clip = egui::Rect::from_min_max(
        egui::pos2(text_x, rect.top()),
        egui::pos2((loader_x - 8.0).max(text_x), rect.bottom()),
    );
    let name_galley = ui.painter().layout_no_wrap(
        instance.name.clone(),
        egui::FontId::proportional(12.5),
        name_color,
    );
    ui.painter().with_clip_rect(name_clip).galley(
        egui::pos2(text_x, rect.center().y - name_galley.size().y * 0.5),
        name_galley,
        name_color,
    );
    ui.painter().galley(
        egui::pos2(loader_x, rect.center().y - loader_galley.size().y * 0.5),
        loader_galley,
        meta_color,
    );
    ui.painter().galley(
        egui::pos2(ver_x, rect.center().y - ver_galley.size().y * 0.5),
        ver_galley,
        meta_color,
    );

    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

/// Renders a full-width dropdown button with the selected loader's icon drawn
/// directly INSIDE the trigger box right next to the loader name.
pub(super) fn draw_loader_dropdown(
    ui: &mut egui::Ui,
    _id_salt: &str,
    selected: &mut String,
    options: &[(&str, &str)],
    any_label: &str,
    width: f32,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    let current_label = options
        .iter()
        .find(|(val, _)| *val == selected.as_str())
        .map(|(_, lbl)| (*lbl).to_owned())
        .unwrap_or_else(|| {
            if selected.is_empty() {
                any_label.to_owned()
            } else {
                selected.clone()
            }
        });
    let current_key = if selected.is_empty() {
        "any".to_owned()
    } else {
        selected.clone()
    };
    let height = 30.0;
    let response = ui.add_sized(
        [width, height],
        theme::outline("").corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
    );
    let r = response.rect;
    let fg = if response.hovered() {
        egui::Color32::from_rgb(245, 247, 250)
    } else {
        ui.visuals().text_color()
    };
    let has_icon = !current_key.is_empty() && current_key != "any";
    let text_left = if has_icon {
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(r.left() + 18.0, r.center().y),
            egui::vec2(16.0, 16.0),
        );
        paint_loader_icon_at(ui, icon_rect, &current_key, icons);
        icon_rect.right() + 8.0
    } else {
        r.left() + 12.0
    };
    let galley = ui
        .painter()
        .layout_no_wrap(current_label, egui::FontId::proportional(13.0), fg);
    let text_clip = egui::Rect::from_min_max(
        egui::pos2(text_left - 2.0, r.top()),
        egui::pos2(r.right() - 24.0, r.bottom()),
    );
    ui.painter().with_clip_rect(text_clip).galley(
        egui::pos2(text_left, r.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    // Small chevron indicator on the right edge inside the dropdown button.
    let cx = r.right() - 14.0;
    let cy = r.center().y;
    let chev = egui::Stroke::new(
        1.5,
        if response.hovered() {
            egui::Color32::from_rgb(245, 247, 250)
        } else {
            theme::TEXT_MUTED
        },
    );
    ui.painter().line_segment(
        [egui::pos2(cx - 4.0, cy - 2.0), egui::pos2(cx, cy + 2.5)],
        chev,
    );
    ui.painter().line_segment(
        [egui::pos2(cx, cy + 2.5), egui::pos2(cx + 4.0, cy - 2.0)],
        chev,
    );

    let menu_width = width.max(170.0);
    egui::Popup::menu(&response).show(|menu| {
        menu.set_min_width(menu_width);
        menu.set_max_width(menu_width);
        for (val, lbl) in options {
            let before = selected.clone();
            draw_loader_filter_option(menu, selected, val, lbl, icons);
            if *selected != before {
                menu.close();
            }
        }
    });
}

fn draw_simple_dropdown(
    ui: &mut egui::Ui,
    _id_salt: &str,
    selected: &mut String,
    options: &[(&str, &str)],
    any_label: &str,
    width: f32,
) {
    let current_label = options
        .iter()
        .find(|(val, _)| *val == selected.as_str())
        .map(|(_, lbl)| *lbl)
        .unwrap_or(if selected.is_empty() {
            any_label
        } else {
            selected.as_str()
        });
    let height = 30.0;
    let response = ui.add_sized(
        [width, height],
        theme::outline("").corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
    );
    let r = response.rect;
    let fg = if response.hovered() {
        egui::Color32::from_rgb(245, 247, 250)
    } else {
        ui.visuals().text_color()
    };
    let galley = ui.painter().layout_no_wrap(
        current_label.to_owned(),
        egui::FontId::proportional(13.0),
        fg,
    );
    let text_clip = egui::Rect::from_min_max(
        egui::pos2(r.left() + 10.0, r.top()),
        egui::pos2(r.right() - 24.0, r.bottom()),
    );
    ui.painter().with_clip_rect(text_clip).galley(
        egui::pos2(r.left() + 12.0, r.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    let cx = r.right() - 14.0;
    let cy = r.center().y;
    let chev = egui::Stroke::new(
        1.5,
        if response.hovered() {
            egui::Color32::from_rgb(245, 247, 250)
        } else {
            theme::TEXT_MUTED
        },
    );
    ui.painter().line_segment(
        [egui::pos2(cx - 4.0, cy - 2.0), egui::pos2(cx, cy + 2.5)],
        chev,
    );
    ui.painter().line_segment(
        [egui::pos2(cx, cy + 2.5), egui::pos2(cx + 4.0, cy - 2.0)],
        chev,
    );

    let menu_width = width.max(170.0);
    egui::Popup::menu(&response).show(|menu| {
        menu.set_min_width(menu_width);
        menu.set_max_width(menu_width);
        for (val, lbl) in options {
            if draw_filter_menu_row(menu, selected.as_str() == *val, lbl, None).clicked() {
                *selected = (*val).to_owned();
                menu.close();
            }
        }
    });
}

fn paint_loader_icon_at(
    ui: &egui::Ui,
    rect: egui::Rect,
    loader: &str,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    let key = normalized_loader(loader);
    if let Some(texture) = icons.get(&format!("loader:{key}")) {
        egui::Image::new((texture.id(), rect.size()))
            .fit_to_exact_size(rect.size())
            .paint_at(ui, rect);
        return;
    }
    let color = match key.as_str() {
        "fabric" => egui::Color32::from_rgb(206, 178, 134),
        "forge" => egui::Color32::from_rgb(138, 164, 212),
        "neoforge" => egui::Color32::from_rgb(228, 146, 76),
        "iris" => egui::Color32::from_rgb(138, 180, 248),
        "optifine" => egui::Color32::from_rgb(235, 118, 102),
        "canvas" => egui::Color32::from_rgb(156, 204, 101),
        "vanilla" => theme::accent(),
        _ => theme::TEXT_MUTED,
    };
    let letter = match key.as_str() {
        "fabric" => "F",
        "forge" => "G",
        "neoforge" => "N",
        "iris" => "I",
        "optifine" => "O",
        "canvas" => "C",
        "vanilla" => "V",
        _ => "•",
    };
    ui.painter().circle_filled(
        rect.center(),
        rect.width() * 0.46,
        color.gamma_multiply(0.22),
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        egui::FontId::proportional((rect.height() * 0.62).max(8.0)),
        color,
    );
}

pub(super) fn draw_loader_filter_option(
    ui: &mut egui::Ui,
    selected: &mut String,
    value: &str,
    label: &str,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    let leading = if value.is_empty() {
        None
    } else {
        Some((value, icons))
    };
    if draw_filter_menu_row(ui, selected.as_str() == value, label, leading).clicked() {
        *selected = value.to_owned();
    }
}

/// Full-width clickable row used by the filter dropdown menus. The whole row
/// (including the loader icon gutter) reacts to hover and clicks.
fn draw_filter_menu_row(
    ui: &mut egui::Ui,
    selected: bool,
    label: &str,
    leading_loader: Option<(&str, &HashMap<String, egui::TextureHandle>)>,
) -> egui::Response {
    const ROW_HEIGHT: f32 = 30.0;
    const ICON_SIZE: f32 = 17.0;
    let width = ui.available_width().max(120.0);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, ROW_HEIGHT), egui::Sense::click());
    let hovered = response.hovered();
    let fill = if selected {
        theme::accent().gamma_multiply(0.20)
    } else if hovered {
        theme::SURFACE_HI
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(theme::RADIUS_BADGE), fill);
    let text_left = if let Some((loader, icons)) = leading_loader {
        let icon_rect = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 14.0, rect.center().y),
            egui::vec2(ICON_SIZE, ICON_SIZE),
        );
        paint_loader_icon_at(ui, icon_rect, loader, icons);
        icon_rect.right() + 8.0
    } else {
        rect.left() + 10.0
    };
    let color = if selected {
        theme::accent()
    } else if hovered {
        egui::Color32::WHITE
    } else {
        ui.visuals().text_color()
    };
    let galley =
        ui.painter()
            .layout_no_wrap(label.to_owned(), egui::FontId::proportional(13.0), color);
    let text_clip = egui::Rect::from_min_max(
        egui::pos2(text_left, rect.top()),
        egui::pos2((rect.right() - 8.0).max(text_left), rect.bottom()),
    );
    ui.painter().with_clip_rect(text_clip).galley(
        egui::pos2(text_left, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Draws the loader's official project mark when available, with a compact
/// branded fallback so category chips never show an empty or missing-glyph box.
pub(super) fn draw_loader_icon(
    ui: &mut egui::Ui,
    loader: &str,
    size: f32,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let key = normalized_loader(loader);
    if let Some(texture) = icons.get(&format!("loader:{key}")) {
        egui::Image::new((texture.id(), egui::vec2(size, size)))
            .fit_to_exact_size(egui::vec2(size, size))
            .paint_at(ui, rect);
        return;
    }

    // Keep loader categories visibly marked even before the remote logo is
    // downloaded, or when a provider's logo endpoint is temporarily unavailable.
    let (letter, color) = match key.as_str() {
        "fabric" => ("F", egui::Color32::from_rgb(48, 171, 157)),
        "forge" => ("F", egui::Color32::from_rgb(190, 104, 54)),
        "neoforge" => ("N", egui::Color32::from_rgb(76, 132, 204)),
        "iris" => ("I", egui::Color32::from_rgb(105, 129, 208)),
        "optifine" => ("O", egui::Color32::from_rgb(208, 155, 62)),
        "canvas" => ("C", egui::Color32::from_rgb(126, 111, 188)),
        "minecraft" | "vanilla" => ("M", egui::Color32::from_rgb(110, 110, 110)),
        _ => ("•", theme::TEXT_MUTED),
    };
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(4), color);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        egui::FontId::proportional((size * 0.68).max(8.0)),
        egui::Color32::WHITE,
    );
}

pub(super) fn format_count(value: u64) -> String {
    if value >= 1_000_000_000 {
        format!("{:.1}B", value as f64 / 1_000_000_000.0)
    } else if value >= 1_000_000 {
        format!("{:.1}M", value as f64 / 1_000_000.0)
    } else if value >= 10_000 {
        format!("{:.1}k", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

pub(crate) fn loader_kind_label(loader: LoaderKind) -> &'static str {
    match loader {
        LoaderKind::Vanilla => "Vanilla",
        LoaderKind::Fabric => "Fabric",
        LoaderKind::Forge => "Forge",
        LoaderKind::NeoForge => "NeoForge",
        LoaderKind::Horizon => "Horizon",
    }
}

pub(super) fn loader_matches(name: &str, loader: LoaderKind) -> bool {
    if name.eq_ignore_ascii_case("any") {
        return loader != LoaderKind::Vanilla;
    }
    match loader {
        LoaderKind::Vanilla => {
            name.eq_ignore_ascii_case("minecraft") || name.eq_ignore_ascii_case("vanilla")
        }
        LoaderKind::Fabric => name.eq_ignore_ascii_case("fabric"),
        LoaderKind::Forge => name.eq_ignore_ascii_case("forge"),
        LoaderKind::NeoForge => name.eq_ignore_ascii_case("neoforge"),
        LoaderKind::Horizon => name.eq_ignore_ascii_case("horizon"),
    }
}

/// Confirmation dialog for deleting an installed modpack instance from Content.
pub(crate) fn show_delete_instance_modal(ctx: &egui::Context, state: &mut State, core: &Core) {
    let Some(id) = state.confirm_delete_content_instance.clone() else {
        return;
    };
    let name = state.instance_name(&id).to_owned();
    let mut delete = false;
    let mut cancel = false;
    let response =
        egui::Modal::new(egui::Id::unique("blaze-delete-content-instance")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.label(
                RichText::new(
                    crate::i18n::tr("content.delete_instance_title").replace("{name}", &name),
                )
                .strong()
                .size(17.0),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(crate::i18n::tr("content.delete_instance_body"))
                    .weak()
                    .size(13.0),
            );
            ui.add_space(12.0);
            ui.horizontal(|row| {
                row.spacing_mut().item_spacing.x = 8.0;
                if row
                    .add(
                        theme::danger(crate::i18n::tr("content.delete"))
                            .min_size(egui::vec2(100.0, 34.0)),
                    )
                    .clicked()
                {
                    delete = true;
                }
                if row
                    .add(
                        theme::neutral(crate::i18n::tr("common.cancel"))
                            .min_size(egui::vec2(100.0, 34.0)),
                    )
                    .clicked()
                {
                    cancel = true;
                }
            });
        });
    if delete {
        core.send(Command::DeleteInstance(id));
        state.confirm_delete_content_instance = None;
    } else if cancel || response.should_close() {
        state.confirm_delete_content_instance = None;
    }
}

/// Suggests the next patch version for an update: `1.0.0` → `1.0.1`.
fn next_custom_version_label(current: &str) -> String {
    let trimmed = current.trim();
    let mut parts: Vec<String> = trimmed.split('.').map(str::to_owned).collect();
    if parts.len() == 3
        && let Some(last) = parts.last_mut()
        && let Ok(patch) = last.parse::<u64>()
    {
        *last = (patch + 1).to_string();
        return parts.join(".");
    }
    if let Some(trailing) = trimmed
        .rsplit_once(|character: char| !character.is_ascii_digit())
        .map(|(_, digits)| digits)
        .filter(|digits| !digits.is_empty())
        && let Ok(number) = trailing.parse::<u64>()
    {
        let prefix = &trimmed[..trimmed.len() - trailing.len()];
        return format!("{prefix}{}", number + 1);
    }
    "1.0.1".to_owned()
}

/// Asks which local instance the update of an uploaded modpack should be built from.
pub(crate) fn show_update_pack_modal(ctx: &egui::Context, state: &mut State, core: &Core) {
    let Some(project) = state.select_update_instance_for.clone() else {
        return;
    };
    let instances: Vec<Instance> = state
        .instances
        .iter()
        .filter(|instance| !matches!(instance.loader, Loader::Horizon))
        .cloned()
        .collect();
    let mut choose: Option<(String, String)> = None;
    let mut cancel = false;
    let response =
        egui::Modal::new(egui::Id::unique("blaze-update-custom-modpack")).show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label(
                RichText::new(
                    crate::i18n::tr("content.update_pack_title").replace("{name}", &project.title),
                )
                .strong()
                .size(17.0),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(crate::i18n::tr("content.update_pack_body"))
                    .weak()
                    .size(13.0),
            );
            ui.add_space(10.0);
            if instances.is_empty() {
                ui.label(
                    RichText::new(crate::i18n::tr("content.update_pack_no_instances"))
                        .weak()
                        .size(13.0),
                );
            } else {
                egui::ScrollArea::vertical()
                    .id_salt("update-modpack-instance-list")
                    .max_height(280.0)
                    .show(ui, |list| {
                        for instance in &instances {
                            let loader_suffix = instance
                                .loader
                                .version()
                                .filter(|version| !version.is_empty())
                                .map(|version| format!(" · {version}"))
                                .unwrap_or_default();
                            let label = crate::i18n::tr("content.update_pack_instance_option")
                                .replace("{name}", &instance.name)
                                .replace("{version}", &instance.version)
                                .replace("{loader}", &loader_suffix);
                            if list
                                .add_sized(
                                    [list.available_width(), 34.0],
                                    egui::Button::new(RichText::new(label).size(13.5)).frame(true),
                                )
                                .clicked()
                            {
                                choose = Some((instance.id.clone(), instance.name.clone()));
                            }
                        }
                    });
            }
            ui.add_space(12.0);
            ui.horizontal(|row| {
                if row
                    .add(
                        theme::neutral(crate::i18n::tr("common.cancel"))
                            .min_size(egui::vec2(100.0, 34.0)),
                    )
                    .clicked()
                {
                    cancel = true;
                }
            });
        });
    if let Some((instance_id, _)) = choose {
        let author = match &state.account {
            Account::SignedIn { name, .. } | Account::Offline { name, .. } => name.clone(),
            _ => crate::i18n::tr("content.blaze_user"),
        };
        let version = project
            .version
            .as_deref()
            .map(|current| next_custom_version_label(current))
            .unwrap_or_else(|| "1.0.0".to_owned());
        state.share_flow = Some(ShareFlow {
            instance_id: instance_id.clone(),
            name: project.title.clone(),
            description: project.description.clone(),
            author,
            tree: Vec::new(),
            tree_loading: true,
            tree_error: None,
            current_dir: String::new(),
            selected: HashSet::new(),
            busy: false,
            request_id: 0,
            error: None,
            version,
            version_type: project
                .version_type
                .clone()
                .unwrap_or_else(|| "release".to_owned()),
            update_pack_id: Some(project.project_id.clone()),
        });
        state.select_update_instance_for = None;
        core.send(Command::LoadInstanceTree {
            instance: instance_id,
        });
    } else if cancel || response.should_close() {
        state.select_update_instance_for = None;
    }
}

/// Confirmation dialog for deleting one of the user's own shared modpacks.
pub(crate) fn show_delete_modal(ctx: &egui::Context, state: &mut State, core: &Core) {
    let Some(project) = state.confirm_delete_custom_pack.clone() else {
        return;
    };
    let mut delete = false;
    let mut cancel = false;
    let response =
        egui::Modal::new(egui::Id::unique("blaze-delete-custom-modpack")).show(ctx, |ui| {
            ui.set_max_width(360.0);
            ui.label(
                RichText::new(
                    crate::i18n::tr("content.delete_pack_title").replace("{name}", &project.title),
                )
                .strong()
                .size(17.0),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(crate::i18n::tr("content.delete_pack_body"))
                    .weak()
                    .size(13.0),
            );
            ui.add_space(12.0);
            ui.horizontal(|row| {
                row.spacing_mut().item_spacing.x = 8.0;
                if row
                    .add(
                        theme::danger(crate::i18n::tr("content.delete"))
                            .min_size(egui::vec2(100.0, 34.0)),
                    )
                    .clicked()
                {
                    delete = true;
                }
                if row
                    .add(
                        theme::neutral(crate::i18n::tr("common.cancel"))
                            .min_size(egui::vec2(100.0, 34.0)),
                    )
                    .clicked()
                {
                    cancel = true;
                }
            });
        });
    if delete {
        state.catalog_next_install_request_id =
            state.catalog_next_install_request_id.wrapping_add(1).max(1);
        let request_id = state.catalog_next_install_request_id;
        core.send(Command::DeleteCustomModpack {
            request_id,
            pack_id: project.project_id.clone(),
        });
        state.confirm_delete_custom_pack = None;
    } else if cancel || response.should_close() {
        state.confirm_delete_custom_pack = None;
    }
}

fn schedule_search(state: &mut State) {
    let filter_key = format!(
        "{}|{}|{}|{}|{}|{}",
        state.catalog_provider,
        state.catalog_kind,
        state.catalog_search.trim(),
        state.catalog_game_version.trim(),
        state.catalog_loader,
        state.catalog_environment,
    );
    if state.catalog_filter_key != filter_key {
        state.catalog_filter_key = filter_key;
        state.catalog_page = 0;
    }
    let key = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}",
        state.catalog_provider,
        state.catalog_kind,
        state.catalog_search.trim(),
        state.catalog_game_version.trim(),
        state.catalog_loader,
        state.catalog_environment,
        state.catalog_page,
        state.catalog_page_size,
        state.catalog_sort,
    );
    if state.catalog_search_key != key {
        state.catalog_search_key = key;
        state.catalog_search_due = Some(Instant::now() + Duration::from_millis(400));
        state.catalog_loading = true;
        state.catalog_error = None;
        state.catalog_results.clear();
        state.catalog_total_hits = None;
        state.catalog_active_request_id = 0;
        state.catalog_versions_for = None;
        state.catalog_versions.clear();
        state.catalog_versions_error = None;
        state.catalog_versions_loading = false;
    }
}

#[cfg(test)]
mod tests {
    use super::versions::loader_category_name;
    use super::*;

    #[test]
    fn detects_installed_modpack_by_origin_and_legacy_name() {
        let mut state = State::default();
        let mut project = CatalogProject {
            provider: CatalogProvider::Custom,
            project_id: "abc-1".into(),
            kind: "modpacks".into(),
            title: "My Pack".into(),
            author: "User".into(),
            description: String::new(),
            icon_url: None,
            downloads: 0,
            follows: 0,
            liked: false,
            version: None,
            version_type: None,
            published: String::new(),
            updated: String::new(),
            categories: Vec::new(),
            game_versions: Vec::new(),
            loaders: Vec::new(),
            environment: "unknown".into(),
        };
        let mut installed = Instance::default();
        installed.id = "renamed-instance".into();
        installed.name = "Renamed".into();
        installed.modpack = Some(stl_core::ModpackOrigin {
            provider: "custom".into(),
            project_id: "abc-1".into(),
            title: "My Pack".into(),
        });
        state.instances.push(installed);
        assert_eq!(
            installed_modpack_instance(&state, &project).map(|item| item.id.as_str()),
            Some("renamed-instance")
        );

        let mut legacy = Instance::default();
        legacy.id = "legacy".into();
        legacy.name = "Legacy Pack".into();
        legacy.loader = Loader::Fabric {
            version: "0.19.0".into(),
        };
        state.instances.push(legacy);
        project.project_id = "other".into();
        project.title = "Legacy Pack".into();
        assert_eq!(
            installed_modpack_instance(&state, &project).map(|item| item.id.as_str()),
            Some("legacy")
        );
    }

    #[test]
    fn mod_card_info_fits_and_category_tags_are_not_clipped() {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(crate::theme::configure);
        let item = CatalogProject {
            provider: CatalogProvider::Modrinth,
            project_id: "test".into(),
            kind: "mods".into(),
            title: "Very long mod title that wraps to lines".into(),
            author: "Some Author".into(),
            description:
                "This is a fairly long description that should wrap into two lines inside the card."
                    .into(),
            icon_url: None,
            downloads: 1234,
            follows: 12,
            liked: false,
            version: None,
            version_type: None,
            published: "2025-01-01".into(),
            updated: "2025-01-02".into(),
            categories: vec!["fabric".into(), "adventure".into(), "magic".into()],
            game_versions: vec![],
            loaders: vec!["fabric".into()],
            environment: "Client and Server".into(),
        };
        let mut empty_description = item.clone();
        empty_description.description.clear();
        let icons = HashMap::new();
        let mut offsets = Vec::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            for (project, width) in [
                (&item, 300.0_f32),
                (&empty_description, 300.0),
                (&item, 220.0),
            ] {
                let mut tags_top = 0.0_f32;
                let resp = ui.allocate_ui_with_layout(
                    egui::vec2(width, 0.0),
                    Layout::top_down(Align::Min),
                    |info| {
                        info.set_min_width(width);
                        info.set_max_width(width);
                        tags_top = draw_item_info(info, project, &icons);
                    },
                );
                assert!(
                    resp.response.rect.height() <= MOD_CARD_HEIGHT,
                    "card info height {} exceeds {MOD_CARD_HEIGHT} at width {width}",
                    resp.response.rect.height()
                );
                offsets.push(tags_top);
            }
        });
        output.textures_delta.clear();
        assert!(
            (offsets[0] - offsets[1]).abs() < 0.5,
            "description height must not move tags"
        );
        let mut saw_tag = false;
        for clipped in &output.shapes {
            if let egui::Shape::Rect(rect) = &clipped.shape
                && (rect.rect.height() - 22.0).abs() < 0.5
                && rect.rect.top() > 60.0
            {
                saw_tag = true;
                assert!(clipped.clip_rect.top() <= rect.rect.top() + 0.01);
                assert!(clipped.clip_rect.bottom() >= rect.rect.bottom() - 0.01);
            }
        }
        assert!(saw_tag, "expected category chip rectangles");
    }

    #[test]
    fn formats_download_counts_for_cards() {
        assert_eq!(format_count(950), "950");
        assert_eq!(format_count(12_500), "12.5k");
        assert_eq!(format_count(2_400_000), "2.4M");
    }

    #[test]
    fn parses_project_updated_days_from_iso_date() {
        assert_eq!(iso_date_days("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_date_days("not-a-date"), None);
    }

    #[test]
    fn recognizes_loader_names_in_project_category_tags() {
        assert_eq!(loader_category_name("fabric"), Some("fabric".to_owned()));
        assert_eq!(loader_category_name("Forge"), Some("forge".to_owned()));
        assert_eq!(
            loader_category_name("NeoForge"),
            Some("neoforge".to_owned())
        );
        assert_eq!(loader_category_name("Technology"), None);
    }

    #[test]
    fn universal_mod_loader_is_compatible_with_non_vanilla_instances() {
        assert!(loader_matches("any", stl_core::LoaderKind::Fabric));
        assert!(loader_matches("Any", stl_core::LoaderKind::Forge));
        assert!(!loader_matches("any", stl_core::LoaderKind::Vanilla));
    }

    #[test]
    fn prettifies_category_slugs() {
        assert_eq!(format_category_label("game-mechanics"), "Game Mechanics");
        assert_eq!(format_category_label("world_gen"), "World Gen");
        assert_eq!(format_category_label("optimization"), "Optimization");
    }
}
