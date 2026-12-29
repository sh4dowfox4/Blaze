//! Project versions tab, shaderpack version table, and version comparison helpers.

use std::collections::HashMap;

use eframe::egui::{self, Align, Layout, RichText};
use stl_core::{
    CatalogProject, CatalogProvider, CatalogVersion, CatalogVersionsRequest, Command, Core,
    Instance, LoaderKind,
};

use crate::state::State;
use crate::theme;
use crate::ui;

use super::{
    draw_loader_dropdown, draw_loader_icon, format_count, loader_matches, send_manual_install,
};

pub(super) fn draw_project_versions(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    let request_key = format!(
        "detail:{}:{}",
        project.provider.as_str(),
        project.project_id
    );
    if state.catalog_versions_for.as_deref() != Some(request_key.as_str()) {
        state.catalog_versions_for = Some(request_key.clone());
        state.catalog_versions.clear();
        state.catalog_versions_error = None;
        state.catalog_versions_loading = true;
        state.catalog_versions_game_filter.clear();
        state.catalog_versions_loader_filter.clear();
        state.catalog_versions_sort = "published".into();
        state.catalog_versions_page = 0;
        core.send(Command::LoadCatalogVersions(CatalogVersionsRequest {
            request_key,
            provider: project.provider,
            project_id: project.project_id.clone(),
            kind: project.kind.clone(),
            // Fetch the complete version history. Filters are applied locally.
            game_version: String::new(),
            loader: String::new(),
        }));
    }

    ui.add_space(4.0);

    if state.catalog_versions_loading {
        ui.horizontal(|row| {
            row.spinner();
            row.label(crate::i18n::tr("versions.loading_versions"));
        });
        return;
    }
    if let Some(error) = state.catalog_versions_error.as_ref() {
        ui.colored_label(theme::ERROR, error);
        if ui.button(crate::i18n::tr("common.retry")).clicked() {
            state.catalog_versions_for = None;
        }
        return;
    }
    if state.catalog_versions.is_empty() {
        ui.label(crate::i18n::tr("versions.no_versions"));
        return;
    }

    let versions = state.catalog_versions.clone();
    let mut game_versions: Vec<String> = versions
        .iter()
        .flat_map(|version| version.game_versions.iter().cloned())
        .collect();
    game_versions.sort_by(|left, right| compare_game_versions_desc(left, right));
    game_versions.dedup();
    let mut loaders: Vec<String> = versions
        .iter()
        .flat_map(|version| version.loaders.iter().cloned())
        .filter(|loader| normalized_loader(loader) != "quilt")
        .collect();
    loaders.sort();
    loaders.dedup();

    let filters_before = (
        state.catalog_versions_game_filter.clone(),
        state.catalog_versions_loader_filter.clone(),
    );
    ui.horizontal(|toolbar| {
        egui::ComboBox::from_id_salt("catalog-version-sort")
            .truncate()
            .selected_text(match state.catalog_versions_sort.as_str() {
                "downloads" => crate::i18n::tr("versions.sort_downloads"),
                "name" => crate::i18n::tr("versions.sort_name"),
                _ => crate::i18n::tr("versions.sort_updated_published"),
            })
            .show_ui(toolbar, |menu| {
                menu.selectable_value(
                    &mut state.catalog_versions_sort,
                    "published".into(),
                    crate::i18n::tr("versions.sort_updated_published"),
                );
                menu.selectable_value(
                    &mut state.catalog_versions_sort,
                    "downloads".into(),
                    crate::i18n::tr("versions.sort_downloads"),
                );
                menu.selectable_value(
                    &mut state.catalog_versions_sort,
                    "name".into(),
                    crate::i18n::tr("versions.sort_name"),
                );
            });

        toolbar.add_space(10.0);
        let response = toolbar.add_sized(
            [36.0, 34.0],
            theme::neutral("").corner_radius(egui::CornerRadius::same(8)),
        );
        let refresh_rect = response.rect;
        let refresh_hovered = response.hovered();
        let refresh_clicked = response.clicked();
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(crate::i18n::tr("versions.refresh_versions"));
        let icon_color = if refresh_hovered {
            theme::accent()
        } else {
            toolbar.visuals().widgets.inactive.fg_stroke.color
        };
        paint_refresh_icon(toolbar.painter(), refresh_rect, icon_color);
        if refresh_clicked {
            state.catalog_versions_for = None;
        }
    });

    ui.horizontal(|filters| {
        let game_filter_label = if state.catalog_versions_game_filter.trim().is_empty() {
            crate::i18n::tr("versions.all_game_versions")
        } else {
            state.catalog_versions_game_filter.clone()
        };
        egui::ComboBox::from_id_salt("catalog-version-game-filter")
            .selected_text(game_filter_label)
            .width(230.0)
            .truncate()
            .show_ui(filters, |menu| {
                menu.add(
                    egui::TextEdit::singleline(&mut state.catalog_versions_game_filter)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text(crate::i18n::tr("versions.search_game_version_hint"))
                        .desired_width(210.0),
                );
                let game_query = state
                    .catalog_versions_game_filter
                    .trim()
                    .to_ascii_lowercase();
                menu.selectable_value(
                    &mut state.catalog_versions_game_filter,
                    String::new(),
                    crate::i18n::tr("versions.all_game_versions"),
                );
                for version in &game_versions {
                    if game_query.is_empty() || version.to_ascii_lowercase().contains(&game_query) {
                        menu.selectable_value(
                            &mut state.catalog_versions_game_filter,
                            version.clone(),
                            version,
                        );
                    }
                }
            });

        if project.provider != CatalogProvider::Horizon {
            let all_loaders_label = if project.kind == "shaders" {
                crate::i18n::tr("versions.all_shader_loaders")
            } else {
                crate::i18n::tr("versions.all_mod_loaders")
            };
            let owned_labels: Vec<(String, String)> =
                std::iter::once((String::new(), all_loaders_label.to_owned()))
                    .chain(loaders.iter().map(|l| (l.clone(), loader_display(l))))
                    .collect();
            let borrowed_options: Vec<(&str, &str)> = owned_labels
                .iter()
                .map(|(v, l)| (v.as_str(), l.as_str()))
                .collect();
            draw_loader_dropdown(
                filters,
                "catalog-version-loader-filter",
                &mut state.catalog_versions_loader_filter,
                &borrowed_options,
                &all_loaders_label,
                210.0,
                icons,
            );
        }
        filters.with_layout(Layout::right_to_left(Align::Center), |right| {
            right.label(
                RichText::new(crate::i18n::tr("versions.channel_legend"))
                    .weak()
                    .size(13.5),
            );
        });
    });
    if filters_before
        != (
            state.catalog_versions_game_filter.clone(),
            state.catalog_versions_loader_filter.clone(),
        )
    {
        state.catalog_versions_page = 0;
    }
    ui.add_space(8.0);

    let game_filter = state
        .catalog_versions_game_filter
        .trim()
        .to_ascii_lowercase();
    let loader_filter = state.catalog_versions_loader_filter.clone();
    let mut filtered: Vec<&CatalogVersion> = versions
        .iter()
        .filter(|version| {
            let matches_game = game_filter.is_empty()
                || version
                    .game_versions
                    .iter()
                    .any(|value| value.to_ascii_lowercase().contains(&game_filter));
            let matches_loader = loader_filter.is_empty()
                || version
                    .loaders
                    .iter()
                    .any(|value| normalized_loader(value) == normalized_loader(&loader_filter));
            matches_game && matches_loader
        })
        .collect();
    match state.catalog_versions_sort.as_str() {
        "downloads" => filtered.sort_by(|left, right| {
            right
                .downloads
                .cmp(&left.downloads)
                .then_with(|| right.updated.cmp(&left.updated))
        }),
        "name" => filtered.sort_by(|left, right| {
            left.name
                .to_ascii_lowercase()
                .cmp(&right.name.to_ascii_lowercase())
        }),
        _ => filtered.sort_by(|left, right| right.updated.cmp(&left.updated)),
    }

    const PAGE_SIZE: usize = 20;
    let total = filtered.len();
    let page_count = total.div_ceil(PAGE_SIZE).max(1);
    state.catalog_versions_page = state.catalog_versions_page.min(page_count - 1);
    let page = state.catalog_versions_page;
    let start = page * PAGE_SIZE;
    let end = (start + PAGE_SIZE).min(total);
    ui.horizontal(|summary| {
        let first_shown = if total == 0 { 0 } else { start + 1 };
        summary.label(
            RichText::new(
                crate::i18n::tr("versions.showing_range")
                    .replace("{start}", &first_shown.to_string())
                    .replace("{end}", &end.to_string())
                    .replace("{total}", &total.to_string()),
            )
            .weak()
            .size(13.0),
        );
        summary.with_layout(Layout::right_to_left(Align::Center), |right| {
            let arrow_radius = egui::CornerRadius::same(theme::RADIUS_CONTROL);
            if right
                .add_enabled(
                    page + 1 < page_count,
                    theme::neutral("›")
                        .corner_radius(arrow_radius)
                        .min_size(egui::vec2(30.0, 28.0)),
                )
                .clicked()
            {
                state.catalog_versions_page += 1;
            }
            let mut page_targets = Vec::new();
            if page_count <= 6 {
                page_targets.extend(0..page_count);
            } else {
                page_targets.push(0);
                let middle_start = page.saturating_sub(1).max(1);
                let middle_end = (page + 1).min(page_count - 2);
                if middle_start > 1 {
                    page_targets.push(usize::MAX);
                }
                page_targets.extend(middle_start..=middle_end);
                if middle_end < page_count - 2 {
                    page_targets.push(usize::MAX - 1);
                }
                page_targets.push(page_count - 1);
            }
            for target in page_targets.into_iter().rev() {
                if target == usize::MAX || target == usize::MAX - 1 {
                    right.label("…");
                    continue;
                }
                let number = (target + 1).to_string();
                if right
                    .add(
                        theme::tonal(
                            RichText::new(number).strong().color(if target == page {
                                theme::accent()
                            } else {
                                theme::TEXT_MUTED
                            }),
                            target == page,
                            theme::SURFACE,
                            theme::accent(),
                        )
                        .corner_radius(arrow_radius)
                        .min_size(egui::vec2(30.0, 28.0)),
                    )
                    .clicked()
                {
                    state.catalog_versions_page = target;
                }
            }
            if right
                .add_enabled(
                    page > 0,
                    theme::neutral("‹")
                        .corner_radius(arrow_radius)
                        .min_size(egui::vec2(30.0, 28.0)),
                )
                .clicked()
            {
                state.catalog_versions_page -= 1;
            }
        });
    });

    let horizon_project = project.provider == CatalogProvider::Horizon;
    let instances: Vec<Instance> = state
        .instances
        .iter()
        .filter(|instance| !horizon_project || instance.loader.kind() == LoaderKind::Horizon)
        .cloned()
        .collect();
    let installing = state.is_catalog_installing(&project.title);
    if project.kind == "shaders" {
        if total == 0 {
            ui.label(RichText::new(crate::i18n::tr("versions.no_match_filters")).weak());
        } else {
            draw_shader_versions_table(
                ui, state, core, project, icons, &filtered, start, PAGE_SIZE, &instances,
                installing,
            );
        }
        return;
    }
    egui::ScrollArea::horizontal()
        .id_salt((
            "catalog-versions-horizontal",
            project.provider.as_str(),
            project.project_id.as_str(),
        ))
        .auto_shrink([false, false])
        .show(ui, |table| {
            const CELL_GAP: f32 = 8.0;
            const ACTION_WIDTH: f32 = 42.0;
            let table_width = table.available_width().max(900.0);
            let inner_width = (table_width - 20.0).max(840.0);
            let flexible_width = (inner_width - ACTION_WIDTH - CELL_GAP * 6.0).max(600.0);
            let widths = [
                flexible_width * 0.29, // version
                flexible_width * 0.17, // game version
                flexible_width * 0.17, // loader
                flexible_width * 0.20, // date
                flexible_width * 0.09, // size
                flexible_width * 0.08, // downloads
                ACTION_WIDTH,          // action
            ];

            // Header and data cells use the same absolute column rectangles.
            // This prevents each row's text/icon content from changing column positions.
            egui::Frame::new()
                .fill(theme::SURFACE_HI)
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 10))
                .show(table, |header| {
                    header.set_min_width(inner_width);
                    header.set_max_width(inner_width);
                    let (header_rect, _) = header
                        .allocate_exact_size(egui::vec2(inner_width, 30.0), egui::Sense::hover());
                    let headings = [
                        crate::i18n::tr("game_content.version"),
                        crate::i18n::tr("content.game_version"),
                        if project.kind == "shaders" {
                            crate::i18n::tr("content.shader_loader")
                        } else {
                            crate::i18n::tr("versions.col_loader")
                        },
                        crate::i18n::tr("versions.col_published_updated"),
                        crate::i18n::tr("versions.col_size"),
                        crate::i18n::tr("versions.col_downloads"),
                        String::new(),
                    ];
                    for index in 0..7 {
                        let rect = version_cell_rect(header_rect, &widths, CELL_GAP, index);
                        header.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(rect)
                                .layout(Layout::left_to_right(Align::Center)),
                            |cell| {
                                let width = cell.available_width();
                                ui::truncated_label(
                                    cell,
                                    &headings[index],
                                    14.5,
                                    true,
                                    None,
                                    width,
                                );
                            },
                        );
                    }
                });

            egui::ScrollArea::vertical()
                .id_salt((
                    "catalog-versions",
                    project.provider.as_str(),
                    project.project_id.as_str(),
                ))
                .auto_shrink([false, false])
                .show(table, |list| {
                    for version in filtered.iter().skip(start).take(PAGE_SIZE) {
                        egui::Frame::new()
                            .fill(theme::SURFACE)
                            .stroke(egui::Stroke::new(0.6, theme::SURFACE_HI))
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(list, |card| {
                                card.set_min_width(inner_width);
                                card.set_max_width(inner_width);
                                let (row_rect, _) = card.allocate_exact_size(
                                    egui::vec2(inner_width, 52.0),
                                    egui::Sense::hover(),
                                );

                                // Version / channel
                                let rect = version_cell_rect(row_rect, &widths, CELL_GAP, 0);
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        cell.spacing_mut().item_spacing.x = 4.0;
                                        draw_version_channel(cell, &version.version_type);
                                        let name_width = (widths[0] - 40.0).max(40.0);
                                        ui::wrap_elided_label(
                                            cell,
                                            &version.name,
                                            16.0,
                                            true,
                                            None,
                                            name_width,
                                            2,
                                        );
                                    },
                                );

                                // Minecraft version
                                let rect = version_cell_rect(row_rect, &widths, CELL_GAP, 1);
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        let game_versions = if version.game_versions.is_empty() {
                                            "—".to_owned()
                                        } else {
                                            version.game_versions.join(", ")
                                        };
                                        let width = cell.available_width();
                                        ui::truncated_label(
                                            cell,
                                            &game_versions,
                                            15.0,
                                            false,
                                            None,
                                            width,
                                        );
                                    },
                                );

                                // Loader: each mark is the loader's actual logo asset.
                                let rect = version_cell_rect(row_rect, &widths, CELL_GAP, 2);
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        cell.horizontal_wrapped(|badges| {
                                            badges.spacing_mut().item_spacing.x = 4.0;
                                            let visible_loaders: Vec<&String> = version
                                                .loaders
                                                .iter()
                                                .filter(|loader| {
                                                    normalized_loader(loader) != "quilt"
                                                })
                                                .collect();
                                            if visible_loaders.is_empty() {
                                                badges.label(RichText::new("—").size(14.5));
                                            } else {
                                                for loader in visible_loaders.iter().take(2) {
                                                    draw_loader_icon(badges, loader, 17.0, icons);
                                                    badges.label(
                                                        RichText::new(loader_display(loader))
                                                            .size(14.0),
                                                    );
                                                }
                                                if visible_loaders.len() > 2 {
                                                    badges.label(
                                                        RichText::new(format!(
                                                            "+{}",
                                                            visible_loaders.len() - 2
                                                        ))
                                                        .weak()
                                                        .size(13.0),
                                                    );
                                                }
                                            }
                                        });
                                    },
                                );

                                // Published / updated
                                let rect = version_cell_rect(row_rect, &widths, CELL_GAP, 3);
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        let width = cell.available_width();
                                        ui::wrap_elided_label(
                                            cell,
                                            &format_publish_date(
                                                &version.published,
                                                &version.updated,
                                            ),
                                            14.5,
                                            false,
                                            Some(theme::TEXT_MUTED),
                                            width,
                                            2,
                                        );
                                    },
                                );

                                // File size
                                let rect = version_cell_rect(row_rect, &widths, CELL_GAP, 4);
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        cell.label(
                                            RichText::new(format_file_size(version.size))
                                                .weak()
                                                .size(14.5),
                                        );
                                    },
                                );

                                // Downloads
                                let rect = version_cell_rect(row_rect, &widths, CELL_GAP, 5);
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        let downloads = if version.downloads > 0 {
                                            format_count(version.downloads)
                                        } else {
                                            "—".into()
                                        };
                                        cell.label(RichText::new(downloads).weak().size(14.5));
                                    },
                                );

                                // Per-version download menu. The main Add to instance
                                // action remains only in the project header.
                                let rect = version_cell_rect(row_rect, &widths, CELL_GAP, 6);
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(rect)
                                        .layout(Layout::right_to_left(Align::Center)),
                                    |cell| {
                                        cell.spacing_mut().interact_size = egui::vec2(36.0, 34.0);
                                        cell.spacing_mut().button_padding = egui::vec2(4.0, 2.0);
                                        if project.kind == "shaders" {
                                            // Shaderpacks are currently metadata/detail-only in this
                                            // launcher. Do not expose the mod-JAR install menu for ZIPs.
                                            cell.label(RichText::new("—").weak());
                                        } else {
                                            let (button_rect, response) = cell.allocate_exact_size(
                                                egui::vec2(34.0, 34.0),
                                                egui::Sense::click(),
                                            );
                                            let dl_hovered = response.hovered();
                                            let bg = if dl_hovered {
                                                theme::accent().gamma_multiply(0.18)
                                            } else {
                                                theme::SURFACE
                                            };
                                            let border = if dl_hovered {
                                                theme::accent().gamma_multiply(0.75)
                                            } else {
                                                theme::SURFACE_HI
                                            };
                                            let fg = if dl_hovered {
                                                theme::accent()
                                            } else {
                                                cell.visuals().widgets.inactive.fg_stroke.color
                                            };
                                            cell.painter().circle_filled(
                                                button_rect.center(),
                                                17.0,
                                                bg,
                                            );
                                            cell.painter().circle_stroke(
                                                button_rect.center(),
                                                16.5,
                                                egui::Stroke::new(1.0, border),
                                            );
                                            paint_download_icon(cell.painter(), button_rect, fg);
                                            if project.kind == "modpacks" {
                                                let resp = response
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .on_hover_text(crate::i18n::tr(
                                                        "versions.install_modpack_version",
                                                    ));
                                                if resp.clicked() && !installing {
                                                    state.catalog_next_install_request_id = state
                                                        .catalog_next_install_request_id
                                                        .wrapping_add(1)
                                                        .max(1);
                                                    core.send(
                                                        Command::InstallCatalogModpackVersion {
                                                            request_id: state
                                                                .catalog_next_install_request_id,
                                                            request:
                                                                stl_core::CatalogInstallRequest {
                                                                    provider: project.provider,
                                                                    project_id: project
                                                                        .project_id
                                                                        .clone(),
                                                                    project_title: project
                                                                        .title
                                                                        .clone(),
                                                                    kind: project.kind.clone(),
                                                                    version: (*version).clone(),
                                                                },
                                                            icon_url: project.icon_url.clone(),
                                                        },
                                                    );
                                                }
                                            } else {
                                                let requires_mod_loader =
                                                    project.kind == "mods" && !horizon_project;
                                                egui::Popup::menu(&response).show(|menu| {
                                                    let menu_width = 320.0;
                                                    menu.set_min_width(menu_width);
                                                    menu.set_max_width(menu_width);
                                                    if instances.is_empty() {
                                                        menu.label(if horizon_project {
                                                            crate::i18n::tr(
                                                                "content.no_horizon_instances_dot",
                                                            )
                                                        } else {
                                                            crate::i18n::tr("versions.no_instances")
                                                        });
                                                    }
                                                    for instance in &instances {
                                                        let game_ok =
                                                            version.game_versions.iter().any(
                                                                |value| value == &instance.version,
                                                            );
                                                        let loader_ok = if horizon_project {
                                                            instance.loader.kind()
                                                                == LoaderKind::Horizon
                                                        } else {
                                                            !requires_mod_loader
                                                                || (!matches!(
                                                                    instance.loader.kind(),
                                                                    LoaderKind::Vanilla
                                                                        | LoaderKind::Horizon
                                                                ) && version
                                                                    .loaders
                                                                    .iter()
                                                                    .any(|value| {
                                                                        loader_matches(
                                                                            value,
                                                                            instance.loader.kind(),
                                                                        )
                                                                    }))
                                                        };
                                                        let compatible = game_ok && loader_ok;
                                                        let enabled = compatible && !installing;
                                                        let item_resp = menu.add_enabled(
                                                            enabled,
                                                            theme::neutral(format!(
                                                                "{}  ·  {}",
                                                                instance.name, instance.version
                                                            ))
                                                            .truncate()
                                                            .min_size(egui::vec2(
                                                                menu.available_width(),
                                                                30.0,
                                                            )),
                                                        );
                                                        let clicked = item_resp.clicked();
                                                        item_resp.on_hover_text(&instance.name);
                                                        if clicked {
                                                            send_manual_install(
                                                                state,
                                                                core,
                                                                project,
                                                                version,
                                                                &instance.id,
                                                            );
                                                            menu.close();
                                                        }
                                                        if !compatible {
                                                            let note = crate::i18n::tr(
                                                                "versions.incompatible_instance",
                                                            )
                                                            .replace("{name}", &instance.name);
                                                            ui::wrap_elided_label(
                                                                menu,
                                                                &note,
                                                                10.5,
                                                                false,
                                                                Some(
                                                                    theme::TEXT_MUTED
                                                                        .gamma_multiply(0.85),
                                                                ),
                                                                menu.available_width(),
                                                                2,
                                                            );
                                                        }
                                                    }
                                                });
                                                response
                                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                    .on_hover_text(crate::i18n::tr(
                                                        "versions.install_version",
                                                    ));
                                            }
                                        }
                                    },
                                );
                            });
                    }
                });
        });
    if total == 0 {
        ui.label(RichText::new(crate::i18n::tr("versions.no_match_filters")).weak());
    }
}

fn draw_shader_versions_table(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    icons: &HashMap<String, egui::TextureHandle>,
    filtered: &[&CatalogVersion],
    start: usize,
    page_size: usize,
    instances: &[Instance],
    installing: bool,
) {
    egui::ScrollArea::horizontal()
        .id_salt(("catalog-shader-versions-horizontal", project.provider.as_str(), project.project_id.as_str()))
        .auto_shrink([false, false])
        .show(ui, |table| {
            const GAP: f32 = 8.0;
            const ACTION_WIDTH: f32 = 148.0;
            let inner_width = (table.available_width().max(820.0) - 20.0).max(800.0);
            let flexible_width = (inner_width - ACTION_WIDTH - GAP * 4.0).max(0.0);
            let widths = [
                flexible_width * 0.31, // Version
                flexible_width * 0.29, // Minecraft versions
                flexible_width * 0.19, // Shader loaders
                flexible_width * 0.21, // Published / updated
                ACTION_WIDTH,          // Install
            ];

            egui::Frame::new()
                .fill(theme::SURFACE_HI)
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(table, |header| {
                    header.set_min_width(inner_width);
                    header.set_max_width(inner_width);
                    let (header_rect, _) = header.allocate_exact_size(
                        egui::vec2(inner_width, 32.0),
                        egui::Sense::hover(),
                    );
                    let headings = [
                        crate::i18n::tr("game_content.version"),
                        crate::i18n::tr("content.game_version"),
                        crate::i18n::tr("content.shader_loader"),
                        crate::i18n::tr("versions.col_updated"),
                        crate::i18n::tr("versions.col_install"),
                    ];
                    for index in 0..5 {
                        let cell_rect = version_cell_rect(header_rect, &widths, GAP, index);
                        header.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(cell_rect)
                                .layout(Layout::left_to_right(Align::Center)),
                            |cell| {
                                let width = cell.available_width();
                                ui::truncated_label(
                                    cell,
                                    &headings[index],
                                    13.5,
                                    true,
                                    None,
                                    width,
                                );
                            },
                        );
                    }
                    paint_version_table_separators(header, header_rect, &widths, GAP);
                });

            egui::ScrollArea::vertical()
                .id_salt(("catalog-shader-versions", project.provider.as_str(), project.project_id.as_str()))
                .auto_shrink([false, false])
                .show(table, |list| {
                    for version in filtered.iter().skip(start).take(page_size) {
                        egui::Frame::new()
                            .fill(theme::SURFACE)
                            .stroke(egui::Stroke::new(0.6, theme::SURFACE_HI))
                            .inner_margin(egui::Margin::symmetric(10, 7))
                            .show(list, |card| {
                                card.set_min_width(inner_width);
                                card.set_max_width(inner_width);
                                let row_height = 72.0;
                                let (row_rect, _) = card.allocate_exact_size(
                                    egui::vec2(inner_width, row_height),
                                    egui::Sense::hover(),
                                );

                                // Version name is anchored to the left edge. Only non-release
                                // channels reserve a small marker, so stable versions do not drift.
                                let cell_rect = version_cell_rect(row_rect, &widths, GAP, 0)
                                    .shrink2(egui::vec2(0.0, 2.0));
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(cell_rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        cell.spacing_mut().item_spacing.x = 6.0;
                                        draw_compact_version_channel(cell, &version.version_type);
                                        let label = if version.name.trim().is_empty() {
                                            &version.version_number
                                        } else {
                                            &version.name
                                        };
                                        let response = cell.add(
                                            egui::Label::new(RichText::new(label).strong().size(15.0))
                                                .truncate(),
                                        );
                                        response.on_hover_text(label);
                                    },
                                );

                                // Every supported Minecraft game version gets its own chip.
                                let cell_rect = version_cell_rect(row_rect, &widths, GAP, 1)
                                    .shrink2(egui::vec2(0.0, 1.0));
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(cell_rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        if version.game_versions.is_empty() {
                                            cell.label(RichText::new("—").weak().size(13.0));
                                        } else {
                                            cell.horizontal_wrapped(|chips| {
                                                chips.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
                                                let visible = version.game_versions.len().min(4);
                                                for game_version in version.game_versions.iter().take(visible) {
                                                    egui::Frame::new()
                                                        .fill(theme::SURFACE_HI)
                                                        .stroke(egui::Stroke::new(0.7, egui::Color32::from_gray(66)))
                                                        .corner_radius(egui::CornerRadius::same(5))
                                                        .inner_margin(egui::Margin::symmetric(6, 3))
                                                        .show(chips, |chip| {
                                                            chip.label(RichText::new(game_version).size(12.0));
                                                        });
                                                }
                                                if version.game_versions.len() > visible {
                                                    let remaining = version.game_versions.len() - visible;
                                                    egui::Frame::new()
                                                        .fill(theme::SURFACE_HI)
                                                        .corner_radius(egui::CornerRadius::same(5))
                                                        .inner_margin(egui::Margin::symmetric(6, 3))
                                                        .show(chips, |chip| {
                                                            chip.label(RichText::new(format!("+{remaining}")).weak().size(12.0));
                                                        });
                                                }
                                            });
                                        }
                                    },
                                );

                                // Renderer support is shown as compact logo chips.
                                let cell_rect = version_cell_rect(row_rect, &widths, GAP, 2)
                                    .shrink2(egui::vec2(0.0, 1.0));
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(cell_rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        if version.loaders.is_empty() {
                                            cell.label(RichText::new("—").weak().size(13.0));
                                        } else {
                                            cell.horizontal_wrapped(|chips| {
                                                chips.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
                                                for loader in version.loaders.iter().take(3) {
                                                    egui::Frame::new()
                                                        .fill(theme::SURFACE_HI)
                                                        .stroke(egui::Stroke::new(0.7, egui::Color32::from_gray(66)))
                                                        .corner_radius(egui::CornerRadius::same(5))
                                                        .inner_margin(egui::Margin::symmetric(5, 3))
                                                        .show(chips, |chip| {
                                                            chip.horizontal(|badge| {
                                                                draw_loader_icon(badge, loader, 14.0, icons);
                                                                badge.label(RichText::new(loader_display(loader)).size(11.5));
                                                            });
                                                        });
                                                }
                                            });
                                        }
                                    },
                                );

                                // Date occupies a dedicated clipped column, never shifting Install.
                                let cell_rect = version_cell_rect(row_rect, &widths, GAP, 3)
                                    .shrink2(egui::vec2(0.0, 1.0));
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(cell_rect)
                                        .layout(Layout::left_to_right(Align::Center)),
                                    |cell| {
                                        let text =
                                            format_publish_date(&version.published, &version.updated);
                                        cell.add(egui::Label::new(RichText::new(text).weak().size(12.5)).truncate());
                                    },
                                );

                                // Install has a reserved right column and remains visible at all widths.
                                let cell_rect = version_cell_rect(row_rect, &widths, GAP, 4)
                                    .shrink2(egui::vec2(1.0, 1.0));
                                card.scope_builder(
                                    egui::UiBuilder::new()
                                        .max_rect(cell_rect)
                                        .layout(Layout::right_to_left(Align::Center)),
                                    |cell| {
                                        if installing {
                                            cell.add_enabled(
                                                false,
                                                theme::neutral(crate::i18n::tr(
                                                    "versions.installing",
                                                )),
                                            );
                                        } else {
                                            let menu_response = cell.menu_button(
                                                crate::i18n::tr("versions.install"),
                                                |menu| {
                                                    let menu_width = 320.0;
                                                    menu.set_min_width(menu_width);
                                                    menu.set_max_width(menu_width);
                                                    ui::wrap_elided_label(
                                                        menu,
                                                        &crate::i18n::tr("versions.shader_choose_instance"),
                                                        11.5,
                                                        true,
                                                        None,
                                                        menu.available_width(),
                                                        2,
                                                    );
                                                    ui::wrap_elided_label(
                                                        menu,
                                                        &crate::i18n::tr("versions.shader_renderer_required"),
                                                        10.5,
                                                        false,
                                                        Some(theme::TEXT_MUTED.gamma_multiply(0.85)),
                                                        menu.available_width(),
                                                        2,
                                                    );
                                                    menu.separator();
                                                    if instances.is_empty() {
                                                        menu.label(crate::i18n::tr(
                                                            "versions.no_instances_available",
                                                        ));
                                                    }
                                                    for instance in instances {
                                                        let compatible = version.game_versions.iter()
                                                            .any(|game| game == &instance.version);
                                                        let response = menu.add_enabled(
                                                            compatible,
                                                            theme::neutral(format!("{}  ·  {}", instance.name, instance.version))
                                                                .truncate()
                                                                .min_size(egui::vec2(menu.available_width(), 30.0)),
                                                        );
                                                        let clicked = response.clicked();
                                                        response.on_hover_text(&instance.name);
                                                        if clicked {
                                                            send_manual_install(state, core, project, version, &instance.id);
                                                            menu.close();
                                                        }
                                                        if !compatible {
                                                            let note = crate::i18n::tr(
                                                                "versions.different_minecraft_version",
                                                            )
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
                                                },
                                            );
                                            menu_response.response.on_hover_text(crate::i18n::tr(
                                                "versions.install_shaderpack",
                                            ));
                                        }
                                    },
                                );
                                paint_version_table_separators(card, row_rect, &widths, GAP);
                            });
                    }
                });
        });
}

fn paint_version_table_separators(ui: &egui::Ui, row_rect: egui::Rect, widths: &[f32], gap: f32) {
    let stroke = egui::Stroke::new(1.0, theme::TEXT_MUTED.gamma_multiply(0.20));
    let top = row_rect.top() + 8.0;
    let bottom = row_rect.bottom() - 8.0;
    if bottom <= top {
        return;
    }
    let mut x = row_rect.left();
    for width in widths.iter().take(widths.len().saturating_sub(1)) {
        x += *width + gap * 0.5;
        ui.painter()
            .line_segment([egui::pos2(x, top), egui::pos2(x, bottom)], stroke);
        x += gap * 0.5;
    }
}

fn draw_compact_version_channel(ui: &mut egui::Ui, version_type: &str) {
    let (letter, color, description) = match version_type {
        "alpha" => (
            "A",
            egui::Color32::from_rgb(165, 112, 190),
            crate::i18n::tr("versions.channel_alpha"),
        ),
        "beta" => (
            "B",
            egui::Color32::from_rgb(203, 145, 59),
            crate::i18n::tr("versions.channel_beta"),
        ),
        _ => return,
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
    response.on_hover_text(description);
    ui.painter()
        .circle_filled(rect.center(), 10.0, color.gamma_multiply(0.24));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        egui::FontId::proportional(12.0),
        color,
    );
}

fn version_cell_rect(row_rect: egui::Rect, widths: &[f32], gap: f32, index: usize) -> egui::Rect {
    let left = row_rect.left() + widths.iter().take(index).sum::<f32>() + gap * index as f32;
    egui::Rect::from_min_size(
        egui::pos2(left, row_rect.top()),
        egui::vec2(widths[index], row_rect.height()),
    )
}

fn paint_download_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let center = rect.center();
    let stroke = egui::Stroke::new(1.8, color);
    let top = center.y - 8.0;
    let bottom = center.y + 3.0;
    painter.line_segment(
        [egui::pos2(center.x, top), egui::pos2(center.x, bottom)],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(center.x - 4.5, bottom - 4.0),
            egui::pos2(center.x, bottom + 0.5),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(center.x + 4.5, bottom - 4.0),
            egui::pos2(center.x, bottom + 0.5),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(center.x - 8.0, center.y + 8.0),
            egui::pos2(center.x + 8.0, center.y + 8.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(center.x - 8.0, center.y + 4.5),
            egui::pos2(center.x - 8.0, center.y + 8.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(center.x + 8.0, center.y + 4.5),
            egui::pos2(center.x + 8.0, center.y + 8.0),
        ],
        stroke,
    );
}

fn paint_refresh_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let c = rect.center();
    let r = 6.8;
    let stroke = egui::Stroke::new(1.8, color);
    // Two balanced circular arcs (material-style reload icon).
    for start_deg in [25.0_f32, 205.0_f32] {
        let points: Vec<egui::Pos2> = (0..=14)
            .map(|step| {
                let a = (start_deg + step as f32 * 9.5).to_radians();
                egui::pos2(c.x + r * a.cos(), c.y + r * a.sin())
            })
            .collect();
        painter.add(egui::Shape::line(points, stroke));
        // Arrowhead at the leading end of each arc.
        let end_a = (start_deg + 14.0 * 9.5).to_radians();
        let tip = egui::pos2(c.x + r * end_a.cos(), c.y + r * end_a.sin());
        let tangent = egui::vec2(-end_a.sin(), end_a.cos());
        let normal = egui::vec2(end_a.cos(), end_a.sin());
        painter.line_segment([tip, tip - tangent * 3.8 + normal * 2.2], stroke);
        painter.line_segment([tip, tip - tangent * 3.8 - normal * 2.6], stroke);
    }
}

pub(super) fn compare_game_versions_desc(left: &str, right: &str) -> std::cmp::Ordering {
    let left_parts: Vec<&str> = left
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect();
    let right_parts: Vec<&str> = right
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect();
    for (a, b) in left_parts.iter().zip(right_parts.iter()) {
        let order = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => std::cmp::Ordering::Greater,
            (Err(_), Ok(_)) => std::cmp::Ordering::Less,
            (Err(_), Err(_)) => a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()),
        };
        if order != std::cmp::Ordering::Equal {
            return order.reverse();
        }
    }
    let common = left_parts.len().min(right_parts.len());
    if left_parts.len() != right_parts.len() {
        let longer = if left_parts.len() > common {
            &left_parts[common..]
        } else {
            &right_parts[common..]
        };
        let is_prerelease = longer.iter().any(|part| {
            let qualifier = part.to_ascii_lowercase();
            ["alpha", "beta", "pre", "preview", "rc", "snapshot"]
                .iter()
                .any(|prefix| qualifier.starts_with(prefix))
        });
        let natural_order = if left_parts.len() > right_parts.len() {
            if is_prerelease {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Greater
            }
        } else if is_prerelease {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Less
        };
        return natural_order.reverse();
    }
    right.to_ascii_lowercase().cmp(&left.to_ascii_lowercase())
}

fn draw_version_channel(ui: &mut egui::Ui, version_type: &str) {
    let (letter, color, description) = match version_type {
        "alpha" => (
            "A",
            egui::Color32::from_rgb(165, 112, 190),
            crate::i18n::tr("versions.channel_alpha"),
        ),
        "beta" => (
            "B",
            egui::Color32::from_rgb(203, 145, 59),
            crate::i18n::tr("versions.channel_beta"),
        ),
        _ => (
            "R",
            egui::Color32::from_rgb(35, 135, 84),
            crate::i18n::tr("versions.channel_release"),
        ),
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 30.0), egui::Sense::hover());
    response.on_hover_text(description);
    ui.painter()
        .circle_filled(rect.center(), 14.0, color.gamma_multiply(0.24));
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        letter,
        egui::FontId::proportional(14.0),
        color,
    );
}

fn format_file_size(size: Option<u64>) -> String {
    let Some(size) = size else {
        return "—".into();
    };
    match size {
        size if size >= 1024 * 1024 * 1024 => {
            format!("{:.1} GB", size as f64 / (1024.0 * 1024.0 * 1024.0))
        }
        size if size >= 1024 * 1024 => format!("{:.1} MB", size as f64 / (1024.0 * 1024.0)),
        size if size >= 1024 => format!("{:.0} KB", size as f64 / 1024.0),
        size => format!("{size} B"),
    }
}

fn format_publish_date(published: &str, updated: &str) -> String {
    let published = published.trim();
    let updated = updated.trim();
    if !updated.is_empty() && updated != published {
        let date = updated.split('T').next().unwrap_or(updated);
        return crate::i18n::tr("versions.date_updated").replace("{date}", date);
    }
    if published.is_empty() {
        return "—".into();
    }
    let date = published.split('T').next().unwrap_or(published);
    crate::i18n::tr("versions.date_published").replace("{date}", date)
}

pub(super) fn normalized_loader(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "vanilla" | "minecraft" => "minecraft".into(),
        "neoforge" | "neo-forge" | "neo forge" => "neoforge".into(),
        "forge" => "forge".into(),
        "cauldron" => "cauldron".into(),
        "liteloader" | "lite-loader" => "liteloader".into(),
        "fabric" => "fabric".into(),
        "quilt" => "quilt".into(),
        "any" | "*" => "any".into(),
        _ => value.trim().to_ascii_lowercase(),
    }
}

pub(super) fn loader_category_name(value: &str) -> Option<String> {
    let normalized = normalized_loader(value);
    matches!(
        normalized.as_str(),
        "fabric" | "forge" | "neoforge" | "quilt" | "iris" | "optifine" | "canvas"
    )
    .then_some(normalized)
}

pub(super) fn loader_display(value: &str) -> String {
    match normalized_loader(value).as_str() {
        "fabric" => "Fabric".into(),
        "iris" => "Iris".into(),
        "optifine" => "OptiFine".into(),
        "canvas" => "Canvas".into(),
        "vanilla" => "Vanilla".into(),
        "forge" => "Forge".into(),
        "cauldron" => "Cauldron".into(),
        "liteloader" => "LiteLoader".into(),
        "neoforge" => "NeoForge".into(),
        "quilt" => String::new(),
        "any" => "Any".into(),
        "minecraft" => "Vanilla".into(),
        _ => value.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_game_versions_from_newest_to_oldest() {
        let mut versions = vec![
            "1.20.1".to_owned(),
            "1.21.1".to_owned(),
            "1.21.10".to_owned(),
            "1.21".to_owned(),
        ];
        versions.sort_by(|left, right| compare_game_versions_desc(left, right));
        assert_eq!(
            versions,
            vec![
                "1.21.10".to_owned(),
                "1.21.1".to_owned(),
                "1.21".to_owned(),
                "1.20.1".to_owned(),
            ]
        );
    }

    #[test]
    fn version_date_prefers_last_update_and_falls_back_to_published() {
        assert_eq!(
            format_publish_date("2026-01-01T00:00:00Z", "2026-02-03T00:00:00Z"),
            "Updated 2026-02-03"
        );
        assert_eq!(
            format_publish_date("2026-01-01T00:00:00Z", ""),
            "Published 2026-01-01"
        );
    }
}
