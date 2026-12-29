//! Project detail page, rich description rendering, and gallery images.

use std::collections::HashMap;

use eframe::egui::{self, RichText};
use stl_core::{CatalogProject, CatalogProvider, Core};

use crate::state::State;
use crate::theme;
use crate::ui;

use super::parser::{
    DescriptionBlock, is_svg_image_url, normalize_description_image_url, parse_inline_spans,
};
use super::versions::draw_project_versions;
use super::{
    IconButtonKind, description_image_texture_key, draw_add_to_instance_button,
    draw_icon_text_button, draw_installed_mod_avatar, draw_item_avatar, draw_like_icon_button,
    draw_loader_tag, draw_tag, ensure_project_details_loaded, format_category_label, format_count,
    format_days_ago,
};

pub(super) fn draw_project_page(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    textures: &HashMap<String, egui::TextureHandle>,
    description_blocks: &[DescriptionBlock],
) {
    let Some(project) = state.catalog_selected_project.clone() else {
        return;
    };
    ensure_project_details_loaded(state, core, &project);

    // Back button row
    ui.horizontal(|row| {
        let from_instance = state.catalog_return_screen.is_some();
        let back_label = if from_instance {
            crate::i18n::tr("content.back_to_instance")
        } else {
            crate::i18n::tr("content.back_to_catalog")
        };
        if draw_icon_text_button(
            row,
            &back_label,
            if from_instance { 174.0 } else { 164.0 },
            34.0,
            IconButtonKind::Back,
        )
        .clicked()
        {
            state.catalog_selected_project = None;
            state.catalog_local_icon_path = None;
            if let Some(return_screen) = state.catalog_return_screen.take() {
                state.screen = return_screen;
            }
        }
    });
    ui.add_space(12.0);

    draw_project_details(ui, state, core, textures, description_blocks, true);
}

/// Draws the project header, tabs, and description/versions body without the
/// back-navigation row. Used by the Prism split content view.
pub(super) fn draw_project_details(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    textures: &HashMap<String, egui::TextureHandle>,
    description_blocks: &[DescriptionBlock],
    full_width: bool,
) {
    let Some(project) = state.catalog_selected_project.clone() else {
        return;
    };
    ensure_project_details_loaded(state, core, &project);
    if full_width {
        let width = ui.available_width();
        ui.set_min_width(width);
        ui.set_max_width(width);
    }

    // Site-like elevated project header card
    let provider_color = match project.provider {
        CatalogProvider::Modrinth => theme::accent(),
        CatalogProvider::CurseForge => egui::Color32::from_rgb(241, 134, 64),
        CatalogProvider::Custom | CatalogProvider::CustomMine => {
            egui::Color32::from_rgb(168, 120, 240)
        }
        CatalogProvider::Horizon => egui::Color32::from_rgb(88, 166, 255),
    };
    let provider_label = match project.provider {
        CatalogProvider::Modrinth => crate::i18n::tr("content.provider_modrinth"),
        CatalogProvider::CurseForge => crate::i18n::tr("content.provider_curseforge"),
        CatalogProvider::Custom | CatalogProvider::CustomMine => {
            crate::i18n::tr("content.provider_custom")
        }
        CatalogProvider::Horizon => crate::i18n::tr("content.provider_horizon"),
    };
    let provider_label = provider_label.as_str();

    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(18, 16))
        .show(ui, |card| {
            card.set_min_width(card.available_width());
            card.horizontal_top(|row| {
                row.spacing_mut().item_spacing.x = 18.0;
                if let Some(path) = state.catalog_local_icon_path.as_deref() {
                    draw_installed_mod_avatar(row, path, 96.0);
                } else {
                    draw_item_avatar(row, &project, textures, 96.0);
                }

                let offers_like = matches!(
                    project.provider,
                    CatalogProvider::Custom | CatalogProvider::CustomMine
                );
                let action_col_width = if offers_like { 272.0 } else { 228.0 };
                let info_width = (row.available_width() - action_col_width - 18.0).max(180.0);
                row.vertical(|info| {
                    info.set_width(info_width);
                    info.set_max_width(info_width);
                    info.spacing_mut().item_spacing.y = 4.0;
                    let title = state
                        .catalog_detail
                        .as_ref()
                        .map(|details| details.title.as_str())
                        .unwrap_or(project.title.as_str());
                    info.horizontal_wrapped(|title_row| {
                        title_row.spacing_mut().item_spacing.x = 10.0;
                        let tag_reserve = 84.0;
                        let title_width = (info_width - tag_reserve - 10.0).max(80.0);
                        ui::wrap_elided_label(
                            title_row,
                            title,
                            22.0,
                            true,
                            Some(egui::Color32::from_rgb(245, 247, 250)),
                            title_width,
                            2,
                        );
                        draw_tag(title_row, provider_label, provider_color);
                    });

                    let mut meta_parts = vec![
                        crate::i18n::tr("content.by_author").replace("{author}", &project.author),
                    ];
                    if project.downloads > 0 {
                        meta_parts.push(
                            crate::i18n::tr("content.downloads_count")
                                .replace("{count}", &format_count(project.downloads)),
                        );
                    }
                    if !project.updated.is_empty() {
                        let updated_label = format_days_ago(&project.updated);
                        if !updated_label.is_empty() {
                            meta_parts.push(
                                crate::i18n::tr("content.updated_time")
                                    .replace("{time}", &updated_label),
                            );
                        }
                    }
                    ui::truncated_label(
                        info,
                        &meta_parts.join("  ·  "),
                        12.5,
                        false,
                        Some(theme::TEXT_MUTED),
                        info_width,
                    );

                    let summary = if project.description.is_empty() {
                        state
                            .catalog_detail
                            .as_ref()
                            .map(|details| details.summary.as_str())
                            .unwrap_or_default()
                    } else {
                        project.description.as_str()
                    };
                    if !summary.is_empty() {
                        info.add_space(2.0);
                        ui::wrap_elided_label(
                            info,
                            summary,
                            13.0,
                            false,
                            Some(egui::Color32::from_rgb(198, 204, 214)),
                            info_width,
                            3,
                        );
                    }

                    if !project.loaders.is_empty() || !project.categories.is_empty() {
                        info.add_space(4.0);
                        info.horizontal_wrapped(|tags| {
                            tags.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                            let mut shown_loaders = Vec::new();
                            for loader in &project.loaders {
                                let lower = loader.to_ascii_lowercase();
                                if lower != "quilt"
                                    && !shown_loaders.contains(&lower)
                                    && shown_loaders.len() < 4
                                {
                                    draw_loader_tag(tags, &lower, textures);
                                    shown_loaders.push(lower);
                                }
                            }
                            let mut shown_cats = 0usize;
                            for cat in &project.categories {
                                let lower = cat.to_ascii_lowercase();
                                if matches!(
                                    lower.as_str(),
                                    "fabric"
                                        | "forge"
                                        | "neoforge"
                                        | "quilt"
                                        | "iris"
                                        | "optifine"
                                        | "canvas"
                                ) {
                                    continue;
                                }
                                if shown_cats < 3 {
                                    draw_tag(tags, &format_category_label(cat), theme::TEXT_MUTED);
                                    shown_cats += 1;
                                }
                            }
                        });
                    }
                });

                // Right-aligned action column — both buttons share the exact same width
                let action_btn_width = 216.0;
                let action_btn_height = 38.0;
                row.with_layout(egui::Layout::top_down(egui::Align::Max), |actions| {
                    actions.spacing_mut().item_spacing.y = 8.0;
                    if state.catalog_return_screen.is_some() {
                        let installed_label = crate::i18n::tr("content.installed");
                        draw_tag(actions, &installed_label, theme::accent());
                    }
                    if offers_like {
                        actions.allocate_ui_with_layout(
                            egui::vec2(
                                action_btn_width + action_btn_height + 6.0,
                                action_btn_height,
                            ),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |row| {
                                row.spacing_mut().item_spacing.x = 6.0;
                                draw_like_icon_button(
                                    row,
                                    state,
                                    core,
                                    &project,
                                    action_btn_height,
                                );
                                draw_add_to_instance_button(
                                    row,
                                    state,
                                    core,
                                    &project,
                                    action_btn_width,
                                    action_btn_height,
                                );
                            },
                        );
                    } else {
                        draw_add_to_instance_button(
                            actions,
                            state,
                            core,
                            &project,
                            action_btn_width,
                            action_btn_height,
                        );
                    }
                    if let Some(details) = state.catalog_detail.as_ref()
                        && let Some(url) = details.website_url.as_ref()
                    {
                        let label = match project.provider {
                            CatalogProvider::Horizon => crate::i18n::tr("content.open_source"),
                            _ => crate::i18n::tr("content.open_on_provider")
                                .replace("{provider}", provider_label),
                        };
                        if draw_icon_text_button(
                            actions,
                            &label,
                            action_btn_width,
                            action_btn_height,
                            IconButtonKind::External,
                        )
                        .clicked()
                        {
                            actions.ctx().open_url(egui::OpenUrl::new_tab(url.clone()));
                        }
                    }
                });
            });
        });

    ui.add_space(14.0);

    // Tab strip with active bottom accent bar
    ui.horizontal(|tabs| {
        tabs.spacing_mut().item_spacing.x = 6.0;
        for (key, label) in [
            ("description", crate::i18n::tr("content.tab_description")),
            ("versions", crate::i18n::tr("content.tab_versions")),
        ] {
            let active = state.catalog_detail_tab == key;
            let text_color = if active {
                egui::Color32::WHITE
            } else {
                theme::TEXT_MUTED
            };
            let palette = theme::ButtonPalette {
                fill: if active {
                    theme::SURFACE
                } else {
                    egui::Color32::TRANSPARENT
                },
                hover_fill: if active {
                    theme::darken(theme::SURFACE, 0.78)
                } else {
                    theme::SURFACE_HI
                },
                active_fill: if active {
                    theme::darken(theme::SURFACE, 0.62)
                } else {
                    theme::SURFACE_HI
                },
                stroke: egui::Stroke::new(1.0, egui::Color32::TRANSPARENT),
                hover_stroke: egui::Stroke::new(1.0, theme::SURFACE_HI),
                active_stroke: egui::Stroke::new(1.0, theme::SURFACE_HI),
            };
            let btn = theme::HoverButton::new(
                RichText::new(label).strong().size(14.0).color(text_color),
                palette,
            )
            .corner_radius(egui::CornerRadius::same(8))
            .min_size(egui::vec2(108.0, 34.0));
            let resp = tabs.add(btn);
            let bar_t = theme::anim_bool(tabs.ctx(), resp.id.with("tab-bar"), active, 0.16);
            if bar_t > 0.01 {
                let r = resp.rect;
                let half = (r.width() * 0.5 - 10.0).max(0.0) * bar_t;
                let cx = r.center().x;
                tabs.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(cx - half, r.bottom() - 2.5),
                        egui::pos2(cx + half, r.bottom()),
                    ),
                    egui::CornerRadius::same(2),
                    theme::accent().gamma_multiply(bar_t),
                );
            }
            if resp.clicked() {
                state.catalog_detail_tab = key.to_owned();
            }
        }
    });
    ui.separator();
    ui.add_space(8.0);

    if state.catalog_detail_loading && state.catalog_detail_tab != "versions" {
        ui.vertical_centered(|loading| {
            loading.add_space(32.0);
            loading.spinner();
            loading.label(crate::i18n::tr("content.loading_details"));
        });
        return;
    }
    if let Some(error) = state.catalog_detail_error.as_ref() {
        ui.colored_label(theme::ERROR, crate::i18n::tr("content.load_details_error"));
        ui.label(RichText::new(error).weak());
        if ui.button(crate::i18n::tr("common.retry")).clicked() {
            state.catalog_detail_key = None;
        }
        // A provider metadata outage should not block the independent version
        // API from showing releases and installing compatible files.
        if state.catalog_detail_tab != "versions" {
            return;
        }
    }

    match state.catalog_detail_tab.as_str() {
        "versions" => draw_project_versions(ui, state, core, &project, textures),
        _ => draw_project_description(
            ui,
            state,
            &project,
            textures,
            description_blocks,
            full_width,
        ),
    }
}

fn draw_project_description(
    ui: &mut egui::Ui,
    state: &State,
    project: &CatalogProject,
    textures: &HashMap<String, egui::TextureHandle>,
    description_blocks: &[DescriptionBlock],
    full_width: bool,
) {
    let Some(details) = state.catalog_detail.as_ref() else {
        ui.label(crate::i18n::tr("content.description_unavailable"));
        return;
    };

    egui::ScrollArea::vertical()
        .id_salt((
            "catalog-description",
            project.provider.as_str(),
            project.project_id.as_str(),
        ))
        .auto_shrink([false, false])
        .show(ui, |scroll| {
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::symmetric(24, 20))
                .show(scroll, |description| {
                    let max_read = if full_width {
                        description.available_width()
                    } else {
                        description.available_width().min(940.0)
                    };
                    description.set_min_width(max_read);
                    description.set_max_width(max_read);

                    let has_full_description = !details.body.trim().is_empty();
                    if !has_full_description {
                        description.label(
                            RichText::new(crate::i18n::tr("content.description_summary_fallback"))
                                .weak()
                                .size(12.5),
                        );
                        description.add_space(8.0);
                    }
                    let blocks = description_blocks;
                    let body_text_color = egui::Color32::from_rgb(220, 224, 232);
                    if blocks.is_empty() {
                        description
                            .label(RichText::new(crate::i18n::tr("content.no_description")).weak());
                    }
                    let mut index = 0usize;
                    while index < blocks.len() {
                        match &blocks[index] {
                            DescriptionBlock::BadgeLink { .. }
                            | DescriptionBlock::BadgeImage { .. } => {
                                let start = index;
                                while index < blocks.len()
                                    && matches!(
                                        blocks[index],
                                        DescriptionBlock::BadgeLink { .. }
                                            | DescriptionBlock::BadgeImage { .. }
                                    )
                                {
                                    index += 1;
                                }
                                description.horizontal_wrapped(|row| {
                                    row.spacing_mut().item_spacing = egui::vec2(6.0, 5.0);
                                    for block in &blocks[start..index] {
                                        match block {
                                            DescriptionBlock::BadgeLink {
                                                image_url,
                                                target_url,
                                                label,
                                            } => {
                                                draw_description_badge(
                                                    row, image_url, target_url, label, project,
                                                    textures,
                                                );
                                            }
                                            DescriptionBlock::BadgeImage { image_url, label } => {
                                                draw_description_badge_image(
                                                    row, image_url, label, project, textures,
                                                );
                                            }
                                            _ => {}
                                        }
                                    }
                                });
                                description.add_space(12.0);
                                continue;
                            }
                            DescriptionBlock::TableRow(_) => {
                                let start = index;
                                while index < blocks.len()
                                    && matches!(blocks[index], DescriptionBlock::TableRow(_))
                                {
                                    index += 1;
                                }
                                let table_rows: Vec<&[String]> = blocks[start..index]
                                    .iter()
                                    .filter_map(|block| match block {
                                        DescriptionBlock::TableRow(cells) => Some(cells.as_slice()),
                                        _ => None,
                                    })
                                    .collect();
                                let columns =
                                    table_rows.iter().map(|row| row.len()).max().unwrap_or(0);
                                let mut column_widths = vec![88.0_f32; columns];
                                for row in &table_rows {
                                    for (col, cell) in row.iter().enumerate() {
                                        let plain = cell.replace(['*', '`'], "");
                                        let text = plain.trim();
                                        let longest_word = text
                                            .split_whitespace()
                                            .map(|word| word.chars().count())
                                            .max()
                                            .unwrap_or(0)
                                            as f32;
                                        let visual_chars = text.chars().count().min(32) as f32;
                                        let desired = (visual_chars * 6.9)
                                            .max(longest_word * 6.9 + 8.0)
                                            + 18.0;
                                        if let Some(slot) = column_widths.get_mut(col) {
                                            *slot = slot.max(desired.clamp(88.0, 280.0));
                                        }
                                    }
                                }
                                egui::Frame::new()
                                    .fill(theme::BG)
                                    .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                                    .corner_radius(egui::CornerRadius::same(8))
                                    .inner_margin(egui::Margin::symmetric(12, 10))
                                    .show(description, |table_frame| {
                                        table_frame.set_min_width(table_frame.available_width());
                                        egui::ScrollArea::horizontal()
                                            .id_salt((
                                                "catalog-description-table-scroll",
                                                project.project_id.as_str(),
                                                start,
                                            ))
                                            .auto_shrink([false, true])
                                            .show(table_frame, |scroll| {
                                                egui::Grid::new((
                                                    "catalog-description-table",
                                                    project.project_id.as_str(),
                                                    start,
                                                ))
                                                .striped(true)
                                                .spacing(egui::vec2(14.0, 8.0))
                                                .show(scroll, |grid| {
                                                    for (row_index, row) in
                                                        table_rows.iter().enumerate()
                                                    {
                                                        for col in 0..columns {
                                                            let text = row
                                                                .get(col)
                                                                .map(String::as_str)
                                                                .unwrap_or("");
                                                            let width = column_widths
                                                                .get(col)
                                                                .copied()
                                                                .unwrap_or(88.0);
                                                            let is_header = row_index == 0;
                                                            let color = if is_header {
                                                                egui::Color32::from_rgb(
                                                                    245, 247, 250,
                                                                )
                                                            } else {
                                                                body_text_color
                                                            };
                                                            grid.scope(|cell| {
                                                                cell.set_width(width);
                                                                cell.set_min_width(width);
                                                                cell.set_max_width(width);
                                                                draw_inline_text(
                                                                    cell,
                                                                    text,
                                                                    13.0,
                                                                    color,
                                                                    is_header,
                                                                    project.provider,
                                                                );
                                                            });
                                                        }
                                                        grid.end_row();
                                                    }
                                                });
                                            });
                                    });
                                description.add_space(12.0);
                                continue;
                            }
                            DescriptionBlock::Heading(level, text) => {
                                description.add_space(if *level <= 2 { 18.0 } else { 12.0 });
                                let size = match *level {
                                    1 => 25.0,
                                    2 => 20.5,
                                    3 => 17.5,
                                    _ => 15.5,
                                };
                                draw_inline_text(
                                    description,
                                    text,
                                    size,
                                    egui::Color32::from_rgb(245, 247, 250),
                                    true,
                                    project.provider,
                                );
                                if *level <= 2 {
                                    description.add_space(4.0);
                                    description.separator();
                                    description.add_space(8.0);
                                } else {
                                    description.add_space(6.0);
                                }
                            }
                            DescriptionBlock::CenteredHeading(level, text) => {
                                description.add_space(if *level <= 2 { 18.0 } else { 12.0 });
                                let size = match *level {
                                    1 => 25.0,
                                    2 => 20.5,
                                    3 => 17.5,
                                    _ => 15.5,
                                };
                                description.vertical_centered(|centered| {
                                    draw_inline_text(
                                        centered,
                                        text,
                                        size,
                                        egui::Color32::from_rgb(245, 247, 250),
                                        true,
                                        project.provider,
                                    );
                                });
                                if *level <= 2 {
                                    description.add_space(4.0);
                                    description.separator();
                                    description.add_space(8.0);
                                } else {
                                    description.add_space(8.0);
                                }
                            }
                            DescriptionBlock::Paragraph(text) => {
                                draw_inline_text(
                                    description,
                                    text,
                                    14.5,
                                    body_text_color,
                                    false,
                                    project.provider,
                                );
                                description.add_space(12.0);
                            }
                            DescriptionBlock::CenteredParagraph(text) => {
                                description.vertical_centered(|centered| {
                                    draw_inline_text(
                                        centered,
                                        text,
                                        14.5,
                                        body_text_color,
                                        false,
                                        project.provider,
                                    );
                                });
                                description.add_space(12.0);
                            }
                            DescriptionBlock::ListItem(text) => {
                                description.horizontal_top(|row| {
                                    row.spacing_mut().item_spacing.x = 8.0;
                                    row.label(
                                        RichText::new("•")
                                            .strong()
                                            .color(theme::accent())
                                            .size(16.0),
                                    );
                                    draw_inline_text(
                                        row,
                                        text,
                                        14.0,
                                        body_text_color,
                                        false,
                                        project.provider,
                                    );
                                });
                                description.add_space(6.0);
                            }
                            DescriptionBlock::Quote(text) => {
                                let resp = egui::Frame::new()
                                    .fill(theme::SURFACE_HI.gamma_multiply(0.35))
                                    .corner_radius(egui::CornerRadius::same(6))
                                    .inner_margin(egui::Margin::symmetric(14, 10))
                                    .show(description, |quote| {
                                        quote.set_min_width(quote.available_width());
                                        draw_inline_text(
                                            quote,
                                            text,
                                            14.0,
                                            body_text_color,
                                            false,
                                            project.provider,
                                        );
                                    })
                                    .response;
                                let r = resp.rect;
                                description.painter().rect_filled(
                                    egui::Rect::from_min_max(
                                        r.min,
                                        egui::pos2(r.left() + 3.0, r.bottom()),
                                    ),
                                    egui::CornerRadius::same(2),
                                    theme::accent(),
                                );
                                description.add_space(12.0);
                            }
                            DescriptionBlock::Code(text) => {
                                egui::Frame::new()
                                    .fill(theme::BG)
                                    .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                                    .corner_radius(egui::CornerRadius::same(8))
                                    .inner_margin(egui::Margin::symmetric(14, 11))
                                    .show(description, |code| {
                                        code.set_min_width(code.available_width());
                                        egui::ScrollArea::horizontal()
                                            .id_salt((
                                                "code-block",
                                                project.project_id.as_str(),
                                                index,
                                            ))
                                            .auto_shrink([false, true])
                                            .show(code, |scroll| {
                                                scroll.label(
                                                    RichText::new(text).monospace().size(12.5),
                                                );
                                            });
                                    });
                                description.add_space(12.0);
                            }
                            DescriptionBlock::Rule => {
                                description.add_space(4.0);
                                description.separator();
                                description.add_space(8.0);
                            }
                            DescriptionBlock::Image(url) => {
                                draw_description_image(description, url, project, textures);
                            }
                            DescriptionBlock::ImageLink {
                                image_url,
                                target_url,
                            } => {
                                draw_linked_description_image(
                                    description,
                                    image_url,
                                    target_url,
                                    project,
                                    textures,
                                );
                            }
                        }
                        index += 1;
                    }

                    let mut embedded_images =
                        std::collections::HashSet::with_capacity(blocks.len());
                    for block in blocks {
                        match block {
                            DescriptionBlock::Image(url) => {
                                embedded_images.insert(url.clone());
                            }
                            DescriptionBlock::BadgeImage { image_url, .. }
                            | DescriptionBlock::ImageLink { image_url, .. }
                            | DescriptionBlock::BadgeLink { image_url, .. } => {
                                embedded_images.insert(image_url.clone());
                            }
                            _ => {}
                        }
                    }
                    let mut remaining_screenshots = Vec::with_capacity(details.gallery.len());
                    for image in &details.gallery {
                        let url = normalize_description_image_url(&image.url, project.provider)
                            .unwrap_or_else(|| image.url.clone());
                        if !embedded_images.contains(&url) && !is_svg_image_url(&url) {
                            remaining_screenshots.push((image, url));
                        }
                    }
                    if !remaining_screenshots.is_empty() {
                        description.add_space(18.0);
                        description.label(
                            RichText::new(crate::i18n::tr("content.screenshots"))
                                .strong()
                                .size(18.0)
                                .color(egui::Color32::from_rgb(245, 247, 250)),
                        );
                        description.add_space(4.0);
                        description.separator();
                        description.add_space(10.0);
                        for (_image, url) in remaining_screenshots {
                            let texture_key = description_image_texture_key(project, &url);
                            draw_gallery_image(description, &url, &texture_key, textures);
                        }
                    }
                });
        });
}

fn draw_inline_text(
    ui: &mut egui::Ui,
    text: &str,
    size: f32,
    color: egui::Color32,
    heading: bool,
    provider: CatalogProvider,
) {
    let spans = parse_inline_spans(text, provider);
    if spans.len() == 1 && spans[0].link.is_none() {
        let span = &spans[0];
        let mut rich = RichText::new(&span.text).size(size).color(color);
        if span.style.bold || heading {
            rich = rich.strong();
        }
        if span.style.italic {
            rich = rich.italics();
        }
        if span.style.strike {
            rich = rich.strikethrough();
        }
        if span.style.code {
            rich = rich.monospace().background_color(theme::SURFACE_HI);
        }
        // A single wrapped Label lets egui break long provider paragraphs at
        // words; an unwrapped horizontal row made them run together/off-screen.
        ui.add(egui::Label::new(rich).wrap());
        return;
    }

    ui.horizontal_wrapped(|row| {
        row.spacing_mut().item_spacing.x = 0.0;
        row.spacing_mut().item_spacing.y = 1.0;
        for span in spans {
            if let Some(url) = span.link.as_deref() {
                let mut rich = RichText::new(span.text)
                    .size(size)
                    .color(theme::accent())
                    .underline();
                if span.style.bold || heading {
                    rich = rich.strong();
                }
                if span.style.italic {
                    rich = rich.italics();
                }
                if span.style.code {
                    rich = rich.monospace().background_color(theme::SURFACE_HI);
                }
                let response = row.add(egui::Label::new(rich).wrap().sense(egui::Sense::click()));
                if response.clicked() {
                    row.ctx().open_url(egui::OpenUrl::new_tab(url.to_owned()));
                }
                response.on_hover_text(url);
                continue;
            }

            let mut rich = RichText::new(span.text).size(size).color(color);
            if span.style.bold || heading {
                rich = rich.strong();
            }
            if span.style.italic {
                rich = rich.italics();
            }
            if span.style.strike {
                rich = rich.strikethrough();
            }
            if span.style.code {
                rich = rich.monospace().background_color(theme::SURFACE_HI);
            }
            row.add(egui::Label::new(rich).wrap());
        }
    });
}

fn draw_description_image(
    ui: &mut egui::Ui,
    url: &str,
    project: &CatalogProject,
    textures: &HashMap<String, egui::TextureHandle>,
) {
    let key = description_image_texture_key(project, url);
    draw_gallery_image(ui, url, &key, textures);
}

fn draw_linked_description_image(
    ui: &mut egui::Ui,
    image_url: &str,
    target_url: &str,
    project: &CatalogProject,
    textures: &HashMap<String, egui::TextureHandle>,
) {
    let key = description_image_texture_key(project, image_url);
    draw_gallery_image_to_url(ui, image_url, target_url, &key, textures);
}

fn draw_description_badge_image(
    ui: &mut egui::Ui,
    image_url: &str,
    label: &str,
    project: &CatalogProject,
    textures: &HashMap<String, egui::TextureHandle>,
) {
    let key = description_image_texture_key(project, image_url);
    let is_svg = is_svg_image_url(image_url);
    if !is_svg && let Some(texture) = textures.get(&key) {
        let source = texture.resolution_vec2();
        let height = 32.0;
        let ratio = source.x.max(1.0) / source.y.max(1.0);
        let width = (height * ratio).min(source.x.max(1.0)).min(280.0);
        let size = egui::vec2(width, width / ratio);
        let response = ui.add(egui::Image::new((texture.id(), size)).fit_to_exact_size(size));
        response.on_hover_text(label);
        return;
    }

    let lower_label = label.to_ascii_lowercase();
    let fill = if lower_label.contains("fabric") {
        egui::Color32::from_rgb(45, 126, 112)
    } else if lower_label.contains("quilt") {
        egui::Color32::from_rgb(112, 69, 151)
    } else if lower_label.contains("discord") || lower_label.contains("chat") {
        egui::Color32::from_rgb(82, 91, 174)
    } else if lower_label.contains("support") || lower_label.contains("donate") {
        egui::Color32::from_rgb(163, 77, 84)
    } else {
        egui::Color32::from_rgb(72, 76, 84)
    };
    let response = ui.add(
        theme::filled(
            RichText::new(label)
                .size(11.5)
                .strong()
                .color(egui::Color32::WHITE),
            fill,
        )
        .corner_radius(egui::CornerRadius::same(4))
        .min_size(egui::vec2(0.0, 26.0)),
    );
    response.on_hover_text(label);
}

fn draw_description_badge(
    ui: &mut egui::Ui,
    image_url: &str,
    target_url: &str,
    label: &str,
    project: &CatalogProject,
    textures: &HashMap<String, egui::TextureHandle>,
) {
    // Most badge endpoints return SVG, which the bundled raster image decoder
    // intentionally does not accept. Recreate the badge as a compact native
    // clickable chip using its HTML alt text, while preserving the real target.
    let key = description_image_texture_key(project, image_url);
    let svg_badge = image_url
        .to_ascii_lowercase()
        .split(|character| character == '?' || character == '#')
        .next()
        .unwrap_or_default()
        .ends_with(".svg");
    if !svg_badge && textures.contains_key(&key) {
        draw_linked_badge_image(ui, image_url, target_url, project, textures);
        return;
    }
    let lower_label = label.to_ascii_lowercase();
    let badge_fill = if lower_label.contains("release") || lower_label.contains("guide") {
        egui::Color32::from_rgb(36, 153, 181)
    } else if lower_label.contains("issue") || lower_label.contains("report") {
        egui::Color32::from_rgb(54, 129, 151)
    } else {
        egui::Color32::from_rgb(72, 76, 84)
    };
    let response = ui.add(
        theme::filled(
            RichText::new(label)
                .size(11.5)
                .strong()
                .color(egui::Color32::WHITE),
            badge_fill,
        )
        .corner_radius(egui::CornerRadius::same(4))
        .min_size(egui::vec2(0.0, 22.0)),
    );
    let clicked = response.clicked();
    response.on_hover_text(target_url);
    if clicked {
        ui.ctx()
            .open_url(egui::OpenUrl::new_tab(target_url.to_owned()));
    }
}

fn draw_gallery_image_to_url(
    ui: &mut egui::Ui,
    _image_url: &str,
    target_url: &str,
    key: &str,
    textures: &HashMap<String, egui::TextureHandle>,
) {
    let loading_image_label = crate::i18n::tr("content.loading_image");
    let texture = textures.get(key);
    let max_width = ui.available_width().min(980.0).max(180.0);
    let image_size = texture
        .map(|texture| {
            let original = texture.resolution_vec2();
            let ratio = original.x.max(1.0) / original.y.max(1.0);
            let width = max_width.min(original.x.max(1.0)).min(720.0 * ratio);
            egui::vec2(width, (width / ratio).min(720.0))
        })
        .unwrap_or(egui::vec2(max_width, (max_width * 9.0 / 16.0).min(540.0)));
    if let Some(texture) = texture {
        let response = ui.add(
            egui::Image::new((texture.id(), image_size))
                .fit_to_exact_size(image_size)
                .corner_radius(egui::CornerRadius::same(8))
                .sense(egui::Sense::click()),
        );
        let clicked = response.clicked();
        response.on_hover_text(target_url);
        if clicked {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(target_url.to_owned()));
        }
    } else {
        let (rect, response) = ui.allocate_exact_size(image_size, egui::Sense::click());
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(8), theme::BG);
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(8),
            egui::Stroke::new(1.0, theme::SURFACE_HI),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            &loading_image_label,
            egui::FontId::proportional(13.0),
            theme::TEXT_MUTED,
        );
        let clicked = response.clicked();
        response.on_hover_text(target_url);
        if clicked {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(target_url.to_owned()));
        }
    }
    ui.add_space(12.0);
}

fn draw_linked_badge_image(
    ui: &mut egui::Ui,
    image_url: &str,
    target_url: &str,
    project: &CatalogProject,
    textures: &HashMap<String, egui::TextureHandle>,
) {
    let key = description_image_texture_key(project, image_url);
    if let Some(texture) = textures.get(&key) {
        let source = texture.resolution_vec2();
        let height = 22.0;
        let ratio = source.x.max(1.0) / source.y.max(1.0);
        let size = egui::vec2((height * ratio).clamp(52.0, 210.0), height);
        let response = ui.add(
            egui::Image::new((texture.id(), size))
                .fit_to_exact_size(size)
                .sense(egui::Sense::click()),
        );
        let clicked = response.clicked();
        response.on_hover_text(target_url);
        if clicked {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(target_url.to_owned()));
        }
    } else {
        // Reserve a stable, compact slot while the remote badge image loads.
        let (rect, response) = ui.allocate_exact_size(egui::vec2(82.0, 22.0), egui::Sense::click());
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(4), theme::SURFACE_HI);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            crate::i18n::tr("content.link"),
            egui::FontId::proportional(10.5),
            theme::TEXT_MUTED,
        );
        let clicked = response.clicked();
        response.on_hover_text(target_url);
        if clicked {
            ui.ctx()
                .open_url(egui::OpenUrl::new_tab(target_url.to_owned()));
        }
    }
}

fn draw_gallery_image(
    ui: &mut egui::Ui,
    url: &str,
    key: &str,
    textures: &HashMap<String, egui::TextureHandle>,
) {
    let texture = textures.get(key);
    let loading_image_label = crate::i18n::tr("content.loading_image");

    // Some project READMEs use a tiny decorative divider image between
    // sections. Keep it centered and compact instead of stretching it like a
    // full-width gameplay screenshot.
    let lower_url = url.to_ascii_lowercase();
    if lower_url.contains("section-divider") || lower_url.contains("divider-diamond") {
        let max_size = egui::vec2(ui.available_width().min(300.0), 42.0);
        let size = texture
            .map(|texture| {
                let original = texture.resolution_vec2();
                let scale = (max_size.x / original.x.max(1.0))
                    .min(max_size.y / original.y.max(1.0))
                    .min(1.0);
                original * scale
            })
            .unwrap_or(egui::vec2(max_size.x.min(180.0), 24.0));
        ui.horizontal_centered(|row| {
            if let Some(texture) = texture {
                row.add(egui::Image::new((texture.id(), size)).fit_to_exact_size(size));
            } else {
                let (rect, _) = row.allocate_exact_size(size, egui::Sense::hover());
                row.painter().rect_filled(rect, 2.0, theme::SURFACE_HI);
            }
        });
        ui.add_space(10.0);
        return;
    }
    let max_width = ui.available_width().min(980.0).max(180.0);
    let image_size = texture
        .map(|texture| {
            let original = texture.resolution_vec2();
            // Do not clamp the aspect ratio: that visibly squashes portrait and
            // panoramic screenshots, especially on CurseForge project pages.
            let ratio = original.x.max(1.0) / original.y.max(1.0);
            let max_height = 720.0;
            let width = max_width.min(original.x.max(1.0)).min(max_height * ratio);
            let height = (width / ratio).min(max_height);
            egui::vec2(width, height)
        })
        .unwrap_or(egui::vec2(max_width, (max_width * 9.0 / 16.0).min(540.0)));

    if let Some(texture) = texture {
        ui.vertical_centered(|centered| {
            let response = centered.add(
                egui::Image::new((texture.id(), image_size))
                    .fit_to_exact_size(image_size)
                    .corner_radius(egui::CornerRadius::same(8))
                    .sense(egui::Sense::click()),
            );
            let clicked = response.clicked();
            response.on_hover_text(crate::i18n::tr("content.open_original_image"));
            if clicked {
                centered
                    .ctx()
                    .open_url(egui::OpenUrl::new_tab(url.to_owned()));
            }
        });
    } else {
        ui.vertical_centered(|centered| {
            let (rect, response) = centered.allocate_exact_size(image_size, egui::Sense::click());
            let painter = centered.painter();
            painter.rect_filled(rect, egui::CornerRadius::same(8), theme::BG);
            painter.rect_stroke(
                rect,
                egui::CornerRadius::same(8),
                egui::Stroke::new(1.0, theme::SURFACE_HI),
                egui::StrokeKind::Inside,
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &loading_image_label,
                egui::FontId::proportional(13.0),
                theme::TEXT_MUTED,
            );
            if response.clicked() {
                centered
                    .ctx()
                    .open_url(egui::OpenUrl::new_tab(url.to_owned()));
            }
        });
    }
    ui.add_space(12.0);
}
