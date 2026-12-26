//! Live mod catalog browser for Modrinth and the server-side CurseForge proxy.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, RichText};
use stl_core::{
    CatalogAutoInstallRequest, CatalogDetailsRequest, CatalogInstallRequest,
    CatalogProvider, CatalogProject, CatalogVersion, CatalogVersionsRequest, Command, Core,
    Instance, Loader, LoaderKind,
};

use crate::screens::editor;
use crate::state::State;
use crate::theme;

const TYPE_FILTERS: [(&str, &str); 4] = [
    ("mods", "Mods"),
    ("resourcepacks", "Resource Packs"),
    ("datapacks", "Data Packs"),
    ("shaders", "Shaders"),
];

pub fn show(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    if state.catalog_provider.is_empty() {
        state.catalog_provider = "modrinth".to_owned();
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

    let russian = state.settings.language == "ru";
    if state.catalog_selected_project.is_some() {
        draw_project_page(ui, state, core, icons, russian);
    } else {
        draw_header(ui, russian);

        let available = ui.available_size();
        let filters_width = 224.0_f32.min((available.x * 0.38).max(190.0));
        let column_gap = 12.0;
        let results_width = (available.x - filters_width - column_gap).max(220.0);

        ui.allocate_ui_with_layout(
            egui::vec2(available.x, available.y),
            Layout::left_to_right(Align::Min),
            |content| {
                content.allocate_ui_with_layout(
                    egui::vec2(results_width, available.y),
                    Layout::top_down(Align::Min),
                    |results| {
                        draw_catalog_toolbar(results, state, russian);
                        draw_search(results, state, russian);
                        draw_results(results, state, core, icons, russian);
                    },
                );

                content.add_space(column_gap);
                content.allocate_ui_with_layout(
                    egui::vec2(filters_width, available.y),
                    Layout::top_down(Align::Min),
                    |filters| draw_filter_panel(filters, state, russian, filters_width, icons),
                );
            },
        );
    }

    schedule_search(state);
    if state.catalog_search_due.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }
}

fn draw_header(ui: &mut egui::Ui, russian: bool) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.heading(if russian { "Контент" } else { "Content" });
            ui.label(
                RichText::new(if russian {
                    "Находи моды и дополнения для своих инстансов."
                } else {
                    "Discover mods and add-ons for your instances."
                })
                .weak(),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            egui::Frame::new()
                .fill(theme::SURFACE_HI)
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(if russian { "КАТАЛОГ ОНЛАЙН" } else { "LIVE CATALOG" })
                            .small()
                            .strong()
                            .color(theme::TEXT_MUTED),
                    );
                });
        });
    });
    ui.add_space(16.0);
}

fn draw_catalog_toolbar(ui: &mut egui::Ui, state: &mut State, russian: bool) {
    egui::ScrollArea::horizontal()
        .id_salt("content-catalog-toolbar")
        .auto_shrink([false, true])
        .show(ui, |toolbar| {
            toolbar.horizontal(|row| {
                row.spacing_mut().item_spacing.x = 22.0;
                row.label(
                    RichText::new(if russian { "Источник" } else { "Source" })
                        .strong()
                        .size(14.0),
                );
                provider_button(row, state, "modrinth", "Modrinth");
                provider_button(row, state, "curseforge", "CurseForge");
                row.add_space(14.0);
                row.separator();
                row.add_space(12.0);

                for (index, (key, english)) in TYPE_FILTERS.iter().copied().enumerate() {
                    if index > 0 {
                        row.add_space(20.0);
                        row.separator();
                        row.add_space(20.0);
                    }
                    let label = if russian {
                        match key {
                            "mods" => "Моды",
                            "resourcepacks" => "Ресурспаки",
                            "datapacks" => "Датапаки",
                            "shaders" => "Шейдеры",
                            _ => english,
                        }
                    } else {
                        english
                    };
                    if row
                        .selectable_label(
                            state.catalog_kind == key,
                            RichText::new(label).size(14.0),
                        )
                        .clicked()
                    {
                        state.catalog_kind = key.to_owned();
                        // Each content type has its own loader semantics.
                        state.catalog_loader.clear();
                        state.catalog_environment.clear();
                    }
                }
            });
        });
    ui.add_space(10.0);
    ui.separator();
    ui.add_space(8.0);
}

fn draw_filter_panel(
    ui: &mut egui::Ui,
    state: &mut State,
    russian: bool,
    width: f32,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    egui::Frame::group(ui.style())
        .fill(theme::SURFACE)
        .inner_margin(egui::Margin::symmetric(14, 14))
        .corner_radius(egui::CornerRadius::same(12))
        .show(ui, |panel| {
            let inner_width = (width - 28.0).max(140.0);
            panel.set_min_width(inner_width);
            panel.set_max_width(inner_width);
            panel.heading(if russian { "Фильтры" } else { "Filters" });
            panel.add_space(12.0);

            panel.label(
                RichText::new(if russian { "Версия игры" } else { "Game version" }).strong(),
            );
            panel.add(
                egui::TextEdit::singleline(&mut state.catalog_game_version)
                    .hint_text(if russian { "Например, 1.21.1" } else { "e.g. 1.21.1" })
                    .desired_width(f32::INFINITY),
            );

            match state.catalog_kind.as_str() {
                "mods" => {
                    panel.add_space(14.0);
                    panel.label(
                        RichText::new(if russian { "Загрузчик модов" } else { "Mod Loader" }).strong(),
                    );
                    panel.horizontal(|row| {
                        draw_loader_icon(row, if state.catalog_loader.is_empty() { "any" } else { &state.catalog_loader }, 17.0, icons);
                        egui::ComboBox::from_id_salt("catalog-loader-filter")
                            .selected_text(if state.catalog_loader.is_empty() {
                                if russian { "Любой" } else { "Any" }
                            } else {
                                &state.catalog_loader
                            })
                            .width(inner_width - 24.0)
                            .show_ui(row, |menu| {
                                for loader in ["", "Forge", "NeoForge", "Fabric", "Quilt"] {
                                    let label = if loader.is_empty() {
                                        if russian { "Любой" } else { "Any" }
                                    } else {
                                        loader
                                    };
                                    draw_loader_filter_option(menu, &mut state.catalog_loader, loader, label, icons);
                                }
                            });
                    });
                    panel.add_space(14.0);
                    panel.label(
                        RichText::new(if russian { "Сторона" } else { "Environment" }).strong(),
                    );
                    for (value, label_en, label_ru) in [
                        ("", "Any", "Любая"),
                        ("Client", "Client only", "Только клиент"),
                        ("Server", "Server only", "Только сервер"),
                        ("Client and Server", "Client and Server", "Клиент и сервер"),
                    ] {
                        panel.radio_value(
                            &mut state.catalog_environment,
                            value.to_owned(),
                            if russian { label_ru } else { label_en },
                        );
                    }
                }
                "shaders" => {
                    panel.add_space(14.0);
                    panel.label(
                        RichText::new(if russian { "Загрузчик шейдеров" } else { "Shader Loader" }).strong(),
                    );
                    panel.horizontal(|row| {
                        draw_loader_icon(row, if state.catalog_loader.is_empty() { "any" } else { &state.catalog_loader }, 17.0, icons);
                        egui::ComboBox::from_id_salt("catalog-shader-loader-filter")
                            .selected_text(if state.catalog_loader.is_empty() {
                                if russian { "Любой" } else { "Any" }
                            } else {
                                &state.catalog_loader
                            })
                            .width(inner_width - 24.0)
                            .show_ui(row, |menu| {
                                for loader in ["", "Iris", "OptiFine", "Vanilla", "Canvas"] {
                                    let label = if loader.is_empty() {
                                        if russian { "Любой" } else { "Any" }
                                    } else {
                                        loader
                                    };
                                    draw_loader_filter_option(menu, &mut state.catalog_loader, loader, label, icons);
                                }
                            });
                    });
                }
                // Resource packs and data packs are not tied to a mod loader.
                "resourcepacks" | "datapacks" => {}
                _ => {}
            }

            panel.add_space(12.0);
            if panel
                .button(if russian { "Сбросить фильтры" } else { "Clear filters" })
                .clicked()
            {
                state.catalog_game_version.clear();
                state.catalog_loader.clear();
                state.catalog_environment.clear();
            }
        });
}

fn provider_button(ui: &mut egui::Ui, state: &mut State, provider: &str, label: &str) {
    let selected = state.catalog_provider == provider;
    if ui
        .selectable_label(selected, RichText::new(label).size(14.0))
        .clicked()
    {
        state.catalog_provider = provider.to_owned();
    }
}

fn draw_search(ui: &mut egui::Ui, state: &mut State, russian: bool) {
    let previous_size = state.catalog_page_size;
    let previous_sort = state.catalog_sort.clone();
    let previous_query = state.catalog_search.clone();
    ui.horizontal(|bar| {
        bar.spacing_mut().item_spacing.x = 8.0;
        let available = bar.available_width();
        let control_width = 110.0 + 200.0 + 24.0;
        let search_width = (available - control_width).max(170.0);
        bar.add_sized(
            [search_width, 36.0],
            egui::TextEdit::singleline(&mut state.catalog_search)
                .font(egui::TextStyle::Body)
                .margin(egui::vec2(12.0, 8.0))
                .hint_text(if russian {
                    "Поиск по названию, автору или категории..."
                } else {
                    "Search mods, authors or categories..."
                }),
        );

        egui::ComboBox::from_id_salt("catalog-page-size")
            .selected_text(format!("{} / {}", if russian { "На стр." } else { "Per page" }, state.catalog_page_size))
            .width(106.0)
            .show_ui(bar, |menu| {
                for amount in [5_usize, 10, 15, 20, 50, 100] {
                    menu.selectable_value(&mut state.catalog_page_size, amount, amount.to_string());
                }
            });

        egui::ComboBox::from_id_salt("catalog-sort")
            .selected_text(if russian {
                format!("Сортировка: {}", match state.catalog_sort.as_str() {
                    "downloads" => "По загрузкам",
                    "published" => "Дата публикации",
                    "updated" => "Дата обновления",
                    _ => "По релевантности",
                })
            } else {
                format!("Sort by: {}", match state.catalog_sort.as_str() {
                    "downloads" => "Downloads",
                    "published" => "Date published",
                    "updated" => "Date updated",
                    _ => "Relevance",
                })
            })
            .width(196.0)
            .show_ui(bar, |menu| {
                menu.selectable_value(&mut state.catalog_sort, "relevance".into(), if russian { "По релевантности" } else { "Relevance" });
                menu.selectable_value(&mut state.catalog_sort, "downloads".into(), if russian { "По загрузкам" } else { "Downloads" });
                menu.selectable_value(&mut state.catalog_sort, "published".into(), if russian { "Дата публикации" } else { "Date published" });
                menu.selectable_value(&mut state.catalog_sort, "updated".into(), if russian { "Дата обновления" } else { "Date updated" });
            });
    });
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
    russian: bool,
) {
    if state.catalog_loading {
        ui.vertical_centered(|loading| {
            loading.add_space(38.0);
            loading.spinner();
            loading.label(if russian { "Загрузка каталога..." } else { "Loading catalog..." });
        });
        return;
    }

    if let Some(error) = state.catalog_error.as_ref() {
        ui.vertical_centered(|message| {
            message.add_space(26.0);
            message.colored_label(theme::ERROR, if russian { "Не удалось загрузить каталог" } else { "Could not load catalog" });
            message.label(RichText::new(error).weak().size(12.5));
            if message.button(if russian { "Повторить" } else { "Retry" }).clicked() {
                state.catalog_search_key.clear();
            }
        });
        return;
    }

    if state.catalog_results.is_empty() {
        ui.vertical_centered(|empty| {
            empty.add_space(40.0);
            empty.label(
                RichText::new(if russian {
                    "Ничего не найдено. Попробуй изменить запрос или фильтры."
                } else {
                    "No results. Try another query or adjust the filters."
                })
                .weak(),
            );
        });
        return;
    }

    let projects = state.catalog_results.clone();
    let list_height = (ui.available_height() - 42.0).max(100.0);
    egui::ScrollArea::vertical()
        .id_salt("content-catalog-list")
        .auto_shrink([false, false])
        .max_height(list_height)
        .show(ui, |list| {
            for project in &projects {
                draw_item(list, state, core, project, icons, russian);
                list.add_space(8.0);
            }
        });
    draw_catalog_pagination(ui, state, russian);
}

fn draw_catalog_pagination(ui: &mut egui::Ui, state: &mut State, russian: bool) {
    let page_size = state.catalog_page_size.max(1);
    // CurseForge caps the searchable window at index + pageSize <= 10,000.
    let total_available = state.catalog_total_hits.map(|total| {
        if state.catalog_provider == "curseforge" { total.min(10_000) } else { total }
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

    ui.add_space(8.0);
    ui.horizontal(|pager| {
        pager.label(RichText::new(if russian {
            format!("Страница {} из {}", current_page, page_count)
        } else {
            format!("Page {} of {}", current_page, page_count)
        }).weak().size(13.5));
        pager.with_layout(Layout::right_to_left(Align::Center), |right| {
            if draw_chevron_button(right, false, can_next).clicked() {
                state.catalog_page = state.catalog_page.saturating_add(1);
            }
            if draw_chevron_button(right, true, can_previous).clicked() {
                state.catalog_page = state.catalog_page.saturating_sub(1);
            }
        });
    });
}

fn draw_chevron_button(ui: &mut egui::Ui, left: bool, enabled: bool) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(32.0, 28.0), sense);
    let visuals = ui.visuals();
    let fill = if !enabled {
        visuals.widgets.inactive.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.bg_fill
    } else {
        visuals.widgets.inactive.bg_fill
    };
    ui.painter().rect_filled(rect, egui::CornerRadius::same(6), fill);
    let color = if enabled { visuals.text_color() } else { visuals.weak_text_color() };
    let center = rect.center();
    let direction = if left { -1.0 } else { 1.0 };
    let stroke = egui::Stroke::new(1.8, color);
    ui.painter().line_segment(
        [egui::pos2(center.x + direction * 3.0, center.y - 5.0), egui::pos2(center.x - direction * 2.5, center.y)],
        stroke,
    );
    ui.painter().line_segment(
        [egui::pos2(center.x - direction * 2.5, center.y), egui::pos2(center.x + direction * 3.0, center.y + 5.0)],
        stroke,
    );
    response.on_hover_cursor(if enabled { egui::CursorIcon::PointingHand } else { egui::CursorIcon::NotAllowed })
}

fn draw_item(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    item: &CatalogProject,
    icons: &HashMap<String, egui::TextureHandle>,
    russian: bool,
) {
    const AVATAR_SIZE: f32 = 112.0;
    const ACTIONS_WIDTH: f32 = 224.0;
    const ROW_GAP: f32 = 14.0;

    let mut open_clicked = false;
    egui::Frame::group(ui.style())
        .fill(theme::SURFACE)
        .inner_margin(egui::Margin::symmetric(10, 10))
        .corner_radius(egui::CornerRadius::same(12))
        .show(ui, |card| {
            // Reserve a real, fixed-width action column at the exact right edge.
            // The text column only receives the space between the avatar and this column.
            let min_card_width = AVATAR_SIZE + ACTIONS_WIDTH + 120.0 + ROW_GAP * 2.0;
            let card_width = card.available_width().max(min_card_width);
            card.set_min_width(card_width);
            card.set_max_width(card_width);

            card.allocate_ui_with_layout(
                egui::vec2(card_width, AVATAR_SIZE),
                Layout::left_to_right(Align::Center),
                |row| {
                    row.set_min_width(card_width);
                    row.set_max_width(card_width);

                    let row_rect = row.max_rect();
                    let tile_id = row.make_persistent_id((
                        "catalog-project-tile",
                        item.provider.as_str(),
                        item.project_id.as_str(),
                    ));
                    let tile_response = row
                        .interact(row_rect, tile_id, egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(if russian { "Открыть страницу мода" } else { "Open mod page" });
                    open_clicked = tile_response.clicked();

                    // Explicit rectangles avoid layout negotiation moving the action
                    // button when the title or description changes length.
                    let avatar_rect = egui::Rect::from_min_size(
                        row_rect.min,
                        egui::vec2(AVATAR_SIZE, AVATAR_SIZE),
                    );
                    let action_rect = egui::Rect::from_min_size(
                        egui::pos2(row_rect.right() - ACTIONS_WIDTH, row_rect.top()),
                        egui::vec2(ACTIONS_WIDTH, AVATAR_SIZE),
                    );
                    let info_left = avatar_rect.right() + ROW_GAP;
                    let info_right = action_rect.left() - ROW_GAP;
                    let info_width = (info_right - info_left).max(120.0);
                    let info_rect = egui::Rect::from_min_size(
                        egui::pos2(info_left, row_rect.top()),
                        egui::vec2(info_width, AVATAR_SIZE),
                    );

                    row.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(avatar_rect)
                            .layout(Layout::top_down(Align::Min)),
                        |avatar| draw_item_avatar(avatar, item, icons, AVATAR_SIZE),
                    );
                    row.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(info_rect)
                            .layout(Layout::top_down(Align::Min)),
                        |info| {
                            info.set_min_width(info_width);
                            info.set_max_width(info_width);
                            draw_item_info(info, item, russian, icons);
                        },
                    );
                    row.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(action_rect)
                            .layout(Layout::top_down(Align::Max)),
                        |actions| {
                            actions.set_min_width(ACTIONS_WIDTH);
                            actions.set_max_width(ACTIONS_WIDTH);
                            actions.with_layout(Layout::right_to_left(Align::Center), |right| {
                                draw_add_to_instance_button(right, state, core, item, russian);
                            });
                            actions.add_space(8.0);
                            actions.with_layout(Layout::right_to_left(Align::Center), |right| {
                                draw_project_stats(right, item, russian);
                            });
                        },
                    );
                },
            );
        });

    if open_clicked {
        open_project(state, core, item);
    }
}

fn draw_item_info(
    ui: &mut egui::Ui,
    item: &CatalogProject,
    russian: bool,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    ui.label(RichText::new(&item.title).strong().size(17.0));
    ui.label(
        RichText::new(format!(
            "{} {}",
            if russian { "Автор:" } else { "by" },
            item.author
        ))
        .weak()
        .size(13.0),
    );
    if !item.description.is_empty() {
        ui.label(
            RichText::new(&item.description)
                .weak()
                .size(12.5),
        );
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|tags| {
        tags.spacing_mut().item_spacing = egui::vec2(9.0, 7.0);
        let environment = if item.environment == "Client" {
            if russian { "Клиент" } else { "Client" }
        } else if item.environment == "Server" {
            if russian { "Сервер" } else { "Server" }
        } else if item.environment == "Client and Server" {
            if russian { "Клиент и сервер" } else { "Client and Server" }
        } else {
            "—"
        };
        if environment != "—" {
            draw_tag(tags, environment, theme::accent());
        }
        for category in item.categories.iter().take(3) {
            draw_tag(tags, category, theme::TEXT_MUTED);
        }
        if !item.loaders.is_empty() {
            for loader in item.loaders.iter().take(3) {
                draw_loader_tag(tags, loader, icons);
            }
        }
    });
}

fn draw_item_avatar(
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
        let initials = item.title.chars().next().unwrap_or('?').to_uppercase().to_string();
        let color = match item.provider {
            CatalogProvider::Modrinth => egui::Color32::from_rgb(75, 145, 104),
            CatalogProvider::CurseForge => egui::Color32::from_rgb(191, 119, 62),
        };
        ui.painter().rect_filled(rect, egui::CornerRadius::same(12), color);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            initials,
            egui::FontId::proportional(28.0),
            egui::Color32::WHITE,
        );
    }
}

fn draw_project_stats(ui: &mut egui::Ui, project: &CatalogProject, russian: bool) {
    ui.spacing_mut().item_spacing.x = 9.0;
    let updated_label = format_days_ago(&project.updated, russian);
    let likes_label = if project.follows > 0 {
        format_count(project.follows)
    } else {
        "—".to_owned()
    };
    let downloads_label = format_count(project.downloads);

    draw_project_metric(ui, MetricIcon::Update, &updated_label);
    draw_project_metric(ui, MetricIcon::Like, &likes_label);
    draw_project_metric(ui, MetricIcon::Download, &downloads_label);
}

#[derive(Clone, Copy)]
enum MetricIcon {
    Download,
    Like,
    Update,
}

fn draw_project_metric(ui: &mut egui::Ui, icon: MetricIcon, value: &str) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let color = theme::TEXT_MUTED;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(15.0, 15.0), egui::Sense::hover());
    response.on_hover_text(match icon {
        MetricIcon::Download => "Downloads",
        MetricIcon::Like => "Likes / follows",
        MetricIcon::Update => "Last updated",
    });
    let painter = ui.painter();
    let stroke = egui::Stroke::new(1.3, color);
    let c = rect.center();
    match icon {
        MetricIcon::Download => {
            painter.line_segment([egui::pos2(c.x, rect.top() + 1.0), egui::pos2(c.x, rect.bottom() - 5.0)], stroke);
            painter.line_segment([egui::pos2(c.x - 3.5, c.y + 1.0), egui::pos2(c.x, c.y + 4.5)], stroke);
            painter.line_segment([egui::pos2(c.x + 3.5, c.y + 1.0), egui::pos2(c.x, c.y + 4.5)], stroke);
            painter.line_segment([egui::pos2(rect.left() + 1.0, rect.bottom() - 1.0), egui::pos2(rect.right() - 1.0, rect.bottom() - 1.0)], stroke);
        }
        MetricIcon::Like => {
            // Filled, familiar heart silhouette.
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
                egui::Color32::from_rgb(222, 92, 112),
                egui::Stroke::NONE,
            ));
        }
        MetricIcon::Update => {
            painter.circle_stroke(c, 6.0, stroke);
            painter.line_segment([c, egui::pos2(c.x, c.y - 3.5)], stroke);
            painter.line_segment([c, egui::pos2(c.x + 3.0, c.y + 1.5)], stroke);
        }
    }
    ui.label(RichText::new(value).size(12.5).color(color));
}

fn format_days_ago(timestamp: &str, russian: bool) -> String {
    let Some(date_days) = iso_date_days(timestamp) else {
        return "—".to_owned();
    };
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| (duration.as_secs() / 86_400) as i64)
        .unwrap_or(date_days);
    let days = today.saturating_sub(date_days).max(0);
    if russian {
        format!("{} дн.", days)
    } else {
        format!("{}d ago", days)
    }
}

fn iso_date_days(timestamp: &str) -> Option<i64> {
    let date = timestamp.trim().split('T').next()?;
    let mut parts = date.split('-');
    let year = parts.next()?.parse::<i64>().ok()?;
    let month = parts.next()?.parse::<i64>().ok()?;
    let day = parts.next()?.parse::<i64>().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let adjusted_year = year - if month <= 2 { 1 } else { 0 };
    let era = if adjusted_year >= 0 { adjusted_year } else { adjusted_year - 399 } / 400;
    let year_of_era = adjusted_year - era * 400;
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

fn draw_add_to_instance_button(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    russian: bool,
) {
    if project.kind != "mods" {
        ui.add_enabled(false, egui::Button::new(if russian { "Добавить в инстанс" } else { "Add to instance" }));
        return;
    }

    let installing = state.catalog_installing.contains(&project.title);
    let accent = theme::accent();
    let menu_visuals = ui.visuals().clone();
    ui.scope(|ui| {
        let visuals = ui.visuals_mut();
        for widget in [
            &mut visuals.widgets.inactive,
            &mut visuals.widgets.hovered,
            &mut visuals.widgets.active,
            &mut visuals.widgets.open,
        ] {
            widget.bg_fill = accent;
            widget.weak_bg_fill = accent.gamma_multiply(0.90);
            widget.fg_stroke = egui::Stroke::new(1.1, egui::Color32::WHITE);
            widget.bg_stroke = egui::Stroke::new(1.0, accent.gamma_multiply(0.75));
        }
        ui.add_enabled_ui(!installing, |ui| {
        ui.menu_button(RichText::new(if russian { "+ Добавить в инстанс" } else { "+ Add to instance" }).strong().color(egui::Color32::WHITE), |menu| {
            *menu.visuals_mut() = menu_visuals.clone();
            menu.label(RichText::new(if russian { "Выбери инстанс" } else { "Choose an instance" }).strong());
            let instances = state.instances.clone();
            if instances.is_empty() {
                menu.label(if russian { "Пока нет созданных инстансов." } else { "You have no instances yet." });
            }
            for instance in &instances {
                let loader = loader_kind_label(instance.loader.kind());
                let supported_loader = instance.loader.kind() != LoaderKind::Vanilla;
                let metadata_suggests_compatible = (project.game_versions.is_empty()
                    || project.game_versions.iter().any(|version| version == &instance.version))
                    && (project.loaders.is_empty()
                        || project.loaders.iter().any(|loader| loader_matches(loader, instance.loader.kind())));
                // Search-result metadata can be incomplete (especially on CurseForge).
                // Let the authoritative versions endpoint validate the exact pair
                // before any file is downloaded instead of hiding a possibly valid instance.
                let enabled = supported_loader && !instance.version.is_empty();
                let response = menu.add_enabled(
                    enabled,
                    egui::Button::new(format!("{}  ·  {} / {}", instance.name, instance.version, loader)),
                );
                if response.clicked() {
                    send_auto_install(state, core, project, &instance.id);
                    menu.close();
                }
                if !supported_loader {
                    menu.label(RichText::new(if russian {
                        "Для модов нужен Fabric, Forge или NeoForge."
                    } else {
                        "Mods require Fabric, Forge, or NeoForge."
                    }).weak().small());
                } else if !metadata_suggests_compatible {
                    menu.label(RichText::new(if russian {
                        format!("{}: совместимость будет проверена перед загрузкой", instance.name)
                    } else {
                        format!("{}: compatibility will be verified before download", instance.name)
                    }).weak().small());
                }
            }
            menu.separator();
            if menu.button(if russian { "Создать новый инстанс и добавить" } else { "Create new instance and add" }).clicked() {
                state.catalog_pending_install = Some(CatalogAutoInstallRequest {
                    provider: project.provider,
                    project_id: project.project_id.clone(),
                    project_title: project.title.clone(),
                    kind: project.kind.clone(),
                });
                let mut draft = Instance::default();
                draft.name = format!("{} Instance", project.title);
                // Prefer a game version the provider says this project supports.
                // The editor still lets the user change it before creating the instance.
                draft.version = project.game_versions.iter()
                    .find(|supported| state.versions.iter().any(|version| {
                        version.id.as_str() == supported.as_str() && version.kind == stl_core::VersionKind::Release
                    }))
                    .cloned()
                    .or_else(|| project.game_versions.first().cloned())
                    .unwrap_or_default();
                // Start with a supported mod loader when the provider exposes one.
                draft.loader = preferred_instance_loader(project);
                editor::open(state, core, draft);
                menu.close();
            }
        });
        });
    });
}

fn preferred_instance_loader(project: &CatalogProject) -> Loader {
    for candidate in ["fabric", "forge", "neoforge"] {
        if project.loaders.iter().any(|loader| normalized_loader(loader) == candidate) {
            return match candidate {
                "forge" => Loader::Forge { version: String::new() },
                "neoforge" => Loader::NeoForge { version: String::new() },
                _ => Loader::Fabric { version: String::new() },
            };
        }
    }
    // CurseForge search results do not always include loader metadata; Fabric
    // is a safe initial choice, and the instance editor lets the user change it.
    Loader::Fabric { version: String::new() }
}

fn open_project(state: &mut State, core: &Core, project: &CatalogProject) {
    state.catalog_selected_project = Some(project.clone());
    state.catalog_detail_tab = "description".into();
    ensure_project_details_loaded(state, core, project);
}

fn ensure_project_details_loaded(state: &mut State, core: &Core, project: &CatalogProject) {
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
enum IconButtonKind {
    Back,
    External,
}

/// Draw a compact text button with a vector icon. The icon is painted from lines,
/// so it remains visible even when the system font has no arrow glyphs.
fn draw_icon_text_button(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    kind: IconButtonKind,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, 34.0),
        egui::Sense::click(),
    );
    let visuals = if response.is_pointer_button_down_on() {
        &ui.visuals().widgets.active
    } else if response.hovered() {
        &ui.visuals().widgets.hovered
    } else {
        &ui.visuals().widgets.inactive
    };

    ui.painter().rect_filled(rect, visuals.corner_radius, visuals.bg_fill);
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
            ui.painter().line_segment(
                [egui::pos2(center.x + 6.0, center.y), tip],
                stroke,
            );
            ui.painter().line_segment(
                [tip, tip + egui::vec2(5.0, -5.0)],
                stroke,
            );
            ui.painter().line_segment(
                [tip, tip + egui::vec2(5.0, 5.0)],
                stroke,
            );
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
            ui.painter().line_segment(
                [egui::pos2(center.x - 1.0, center.y + 1.0), tip],
                stroke,
            );
            ui.painter().line_segment(
                [tip, tip + egui::vec2(-6.0, 0.0)],
                stroke,
            );
            ui.painter().line_segment(
                [tip, tip + egui::vec2(0.0, 6.0)],
                stroke,
            );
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

fn draw_project_page(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    textures: &HashMap<String, egui::TextureHandle>,
    russian: bool,
) {
    let Some(project) = state.catalog_selected_project.clone() else {
        return;
    };
    ensure_project_details_loaded(state, core, &project);

    ui.horizontal(|row| {
        let back_label = if russian { "Назад к каталогу" } else { "Back to catalog" };
        if draw_icon_text_button(row, back_label, 156.0, IconButtonKind::Back).clicked() {
            state.catalog_selected_project = None;
        }
        row.with_layout(Layout::right_to_left(Align::Center), |right| {
            right.label(RichText::new(match project.provider {
                CatalogProvider::CurseForge => "CURSEFORGE",
                CatalogProvider::Modrinth => "MODRINTH",
            }).small().strong().color(theme::TEXT_MUTED));
        });
    });
    ui.add_space(14.0);

    ui.horizontal(|row| {
        row.spacing_mut().item_spacing.x = 22.0;
        draw_item_avatar(row, &project, textures, 104.0);
        row.vertical(|info| {
            info.spacing_mut().item_spacing.y = 5.0;
            let title = state.catalog_detail.as_ref()
                .map(|details| details.title.as_str())
                .unwrap_or(project.title.as_str());
            info.heading(title);
            info.add_space(2.0);
            info.label(RichText::new(format!(
                "{} {}  ·  {} {}",
                if russian { "Автор:" } else { "by" },
                project.author,
                if russian { "Загрузки:" } else { "Downloads:" },
                format_count(project.downloads),
            )).weak());
            if !project.description.is_empty() {
                info.add_space(3.0);
                info.label(RichText::new(&project.description).weak().size(13.0));
            }
            if let Some(details) = state.catalog_detail.as_ref()
                && let Some(url) = details.website_url.as_ref()
            {
                info.add_space(5.0);
                let label = if russian { "Открыть официальную страницу" } else { "Open official page" };
                if draw_icon_text_button(info, label, if russian { 242.0 } else { 190.0 }, IconButtonKind::External).clicked() {
                    info.ctx().open_url(egui::OpenUrl::new_tab(url.clone()));
                }
            }
        });
    });
    if project.kind == "mods" {
        ui.add_space(12.0);
        ui.horizontal(|actions| {
            draw_add_to_instance_button(actions, state, core, &project, russian);
        });
    }
    ui.add_space(12.0);
    ui.separator();
    ui.horizontal(|tabs| {
        tabs.selectable_value(
            &mut state.catalog_detail_tab,
            "description".into(),
            if russian { "Описание" } else { "Description" },
        );
        tabs.selectable_value(
            &mut state.catalog_detail_tab,
            "versions".into(),
            if russian { "Версии" } else { "Versions" },
        );
    });
    ui.separator();

    if state.catalog_detail_loading && state.catalog_detail_tab != "versions" {
        ui.vertical_centered(|loading| {
            loading.add_space(32.0);
            loading.spinner();
            loading.label(if russian { "Загружаем официальную страницу мода…" } else { "Loading official project details…" });
        });
        return;
    }
    if let Some(error) = state.catalog_detail_error.as_ref() {
        ui.colored_label(theme::ERROR, if russian { "Не удалось загрузить описание мода" } else { "Could not load mod description" });
        ui.label(RichText::new(error).weak());
        if ui.button(if russian { "Повторить" } else { "Retry" }).clicked() {
            state.catalog_detail_key = None;
        }
        // A provider metadata outage should not block the independent version
        // API from showing releases and installing compatible files.
        if state.catalog_detail_tab != "versions" {
            return;
        }
    }

    match state.catalog_detail_tab.as_str() {
        "versions" => draw_project_versions(ui, state, core, &project, textures, russian),
        _ => draw_project_description(ui, state, &project, textures, russian),
    }
}

fn draw_project_description(
    ui: &mut egui::Ui,
    state: &State,
    project: &CatalogProject,
    textures: &HashMap<String, egui::TextureHandle>,
    russian: bool,
) {
    let Some(details) = state.catalog_detail.as_ref() else {
        ui.label(if russian { "Описание пока недоступно." } else { "Description is not available yet." });
        return;
    };

    egui::ScrollArea::vertical()
        .id_salt(("catalog-description", project.provider.as_str(), project.project_id.as_str()))
        .auto_shrink([false, false])
        .show(ui, |description| {
            if !details.summary.trim().is_empty() {
                egui::Frame::new()
                    .fill(theme::SURFACE)
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .corner_radius(egui::CornerRadius::same(10))
                    .show(description, |summary| {
                        summary.label(RichText::new(&details.summary).strong().size(16.0));
                    });
                description.add_space(12.0);
            }

            let has_full_description = !details.body.trim().is_empty();
            if !has_full_description {
                description.label(RichText::new(if russian {
                    "Полное описание временно недоступно. Показано краткое описание; полную версию можно открыть на официальной странице."
                } else {
                    "The full description is temporarily unavailable. The summary is shown above; open the official page for the complete version."
                }).weak().size(12.5));
                description.add_space(6.0);
            }
            let body = if has_full_description { &details.body } else { &project.description };
            let blocks = parse_description_blocks(body, project.provider);
            if blocks.is_empty() {
                description.label(RichText::new(if russian { "Описание отсутствует." } else { "No description available." }).weak());
            }
            for block in blocks {
                match block {
                    DescriptionBlock::Heading(level, text) => {
                        description.add_space(if level <= 2 { 12.0 } else { 8.0 });
                        let size = match level { 1 => 25.0, 2 => 21.0, 3 => 18.0, _ => 16.0 };
                        description.label(RichText::new(text).strong().size(size));
                        description.add_space(3.0);
                    }
                    DescriptionBlock::Paragraph(text) => {
                        description.label(RichText::new(text).size(14.5));
                        description.add_space(8.0);
                    }
                    DescriptionBlock::ListItem(text) => {
                        description.horizontal_top(|row| {
                            row.label(RichText::new("•").strong().color(theme::accent()).size(16.0));
                            row.label(RichText::new(text).size(14.0));
                        });
                        description.add_space(3.0);
                    }
                    DescriptionBlock::Quote(text) => {
                        egui::Frame::group(description.style())
                            .fill(theme::SURFACE)
                            .inner_margin(egui::Margin::symmetric(12, 9))
                            .corner_radius(egui::CornerRadius::same(8))
                            .show(description, |quote| {
                                quote.label(RichText::new(text).italics().size(14.0));
                            });
                        description.add_space(8.0);
                    }
                    DescriptionBlock::Code(text) => {
                        egui::Frame::group(description.style())
                            .fill(theme::SURFACE)
                            .inner_margin(egui::Margin::symmetric(12, 9))
                            .corner_radius(egui::CornerRadius::same(8))
                            .show(description, |code| {
                                code.label(RichText::new(text).monospace().size(12.5));
                            });
                        description.add_space(8.0);
                    }
                    DescriptionBlock::Rule => {
                        description.separator();
                        description.add_space(6.0);
                    }
                    DescriptionBlock::Image(url) => {
                        draw_description_image(description, &url, project, textures);
                    }
                }
            }

            // Official provider screenshots that are not embedded in the body
            // are still displayed, in API order, as a clean full-width section.
            let embedded_images = description_image_urls(body, project.provider)
                .into_iter()
                .collect::<std::collections::HashSet<_>>();
            let remaining_screenshots = details.gallery.iter()
                .filter_map(|image| {
                    let url = normalize_description_image_url(&image.url, project.provider)
                        .unwrap_or_else(|| image.url.clone());
                    (!embedded_images.contains(&url)).then_some((image, url))
                })
                .collect::<Vec<_>>();
            if !remaining_screenshots.is_empty() {
                description.add_space(14.0);
                description.label(RichText::new(if russian { "Скриншоты" } else { "Screenshots" }).strong().size(17.0));
                description.add_space(8.0);
                for (_image, url) in remaining_screenshots {
                    let texture_key = description_image_texture_key(project, &url);
                    draw_gallery_image(description, &url, &texture_key, textures);
                }
            }
        });
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DescriptionBlock {
    Heading(u8, String),
    Paragraph(String),
    ListItem(String),
    Quote(String),
    Code(String),
    Rule,
    Image(String),
}

fn parse_description_blocks(raw: &str, provider: CatalogProvider) -> Vec<DescriptionBlock> {
    if raw.contains('<') && (provider == CatalogProvider::CurseForge || raw.contains("</")) {
        parse_html_description(raw, provider)
    } else {
        parse_markdown_description(raw, provider)
    }
}

fn parse_markdown_description(raw: &str, provider: CatalogProvider) -> Vec<DescriptionBlock> {
    let mut blocks = Vec::new();
    let mut paragraph = Vec::new();
    let mut code = Vec::new();
    let mut in_code = false;

    let flush_paragraph = |paragraph: &mut Vec<String>, blocks: &mut Vec<DescriptionBlock>| {
        if !paragraph.is_empty() {
            let text = clean_markdown_inline(&paragraph.join(" "));
            if !text.trim().is_empty() {
                blocks.push(DescriptionBlock::Paragraph(text));
            }
            paragraph.clear();
        }
    };

    for raw_line in raw.lines() {
        let line = raw_line.trim_end();
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            flush_paragraph(&mut paragraph, &mut blocks);
            if in_code {
                blocks.push(DescriptionBlock::Code(code.join("\n")));
                code.clear();
                in_code = false;
            } else {
                in_code = true;
            }
            continue;
        }
        if in_code {
            code.push(line.to_owned());
            continue;
        }

        // Modrinth embeds screenshots as Markdown image tokens. Turn each
        // token into an inline block, preserving the exact order in the body.
        let mut remaining = trimmed;
        let mut found_image = false;
        while let Some(start) = remaining.find("![") {
            let before = remaining[..start].trim();
            if !before.is_empty() {
                paragraph.push(before.to_owned());
            }
            let candidate = &remaining[start + 2..];
            let Some(close_alt) = candidate.find("](") else { break };
            let after_alt = &candidate[close_alt + 2..];
            let Some(close_url) = after_alt.find(')') else { break };
            let raw_url = after_alt[..close_url]
                .trim()
                .trim_matches('<')
                .trim_matches('>')
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .trim_matches(|character| character == '"' || character == '\'');
            if let Some(url) = normalize_description_image_url(raw_url, provider) {
                flush_paragraph(&mut paragraph, &mut blocks);
                blocks.push(DescriptionBlock::Image(url));
                found_image = true;
            }
            remaining = &after_alt[close_url + 1..];
        }
        if found_image {
            if !remaining.trim().is_empty() {
                paragraph.push(remaining.trim().to_owned());
            }
            continue;
        }

        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph, &mut blocks);
            continue;
        }
        let hashes = trimmed.chars().take_while(|character| *character == '#').count();
        if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes).is_some_and(char::is_whitespace) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(DescriptionBlock::Heading(hashes as u8, clean_markdown_inline(trimmed[hashes..].trim())));
        } else if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(DescriptionBlock::Rule);
        } else if let Some(value) = trimmed.strip_prefix("> ").or_else(|| trimmed.strip_prefix('>')) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(DescriptionBlock::Quote(clean_markdown_inline(value.trim())));
        } else if let Some(value) = markdown_list_item(trimmed) {
            flush_paragraph(&mut paragraph, &mut blocks);
            blocks.push(DescriptionBlock::ListItem(clean_markdown_inline(value)));
        } else {
            paragraph.push(trimmed.to_owned());
        }
    }
    flush_paragraph(&mut paragraph, &mut blocks);
    if !code.is_empty() {
        blocks.push(DescriptionBlock::Code(code.join("\n")));
    }
    blocks
}

fn markdown_list_item(line: &str) -> Option<&str> {
    for prefix in ["- ", "* ", "+ "] {
        if let Some(value) = line.strip_prefix(prefix) { return Some(value); }
    }
    let digits = line.chars().take_while(|character| character.is_ascii_digit()).count();
    if digits > 0 && line[digits..].starts_with(". ") { return Some(&line[digits + 2..]); }
    None
}

fn clean_markdown_inline(value: &str) -> String {
    let mut output = value.to_owned();
    // Image URLs are rendered in the image gallery above rather than exposing Markdown syntax.
    while let Some(start) = output.find("![") {
        let Some(relative_end) = output[start..].find(')') else { break };
        output.replace_range(start..start + relative_end + 1, "");
    }
    output = output.replace("**", "").replace("__", "").replace("~~", "").replace('`', "");
    let mut result = String::new();
    let mut rest = output.as_str();
    while let Some(open) = rest.find('[') {
        result.push_str(&rest[..open]);
        let candidate = &rest[open + 1..];
        let Some(close) = candidate.find("](") else {
            result.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let Some(end_url) = candidate[close + 2..].find(')') else {
            result.push_str(&rest[open..]);
            rest = "";
            break;
        };
        result.push_str(&candidate[..close]);
        rest = &candidate[close + 2 + end_url + 1..];
    }
    result.push_str(rest);
    result.trim().to_owned()
}

fn parse_html_description(raw: &str, provider: CatalogProvider) -> Vec<DescriptionBlock> {
    let mut blocks = Vec::new();
    let mut current = String::new();
    let mut current_kind = "p".to_owned();
    let mut rest = raw;
    let mut skip_tag: Option<String> = None;

    let flush = |current: &mut String, kind: &str, blocks: &mut Vec<DescriptionBlock>| {
        let text = decode_html_entities(current.trim());
        if !text.trim().is_empty() {
            let block = if let Some(level) = kind.strip_prefix('h').and_then(|value| value.parse::<u8>().ok()) {
                DescriptionBlock::Heading(level.clamp(1, 6), text)
            } else if kind == "li" {
                DescriptionBlock::ListItem(text)
            } else if kind == "blockquote" {
                DescriptionBlock::Quote(text)
            } else if kind == "pre" {
                DescriptionBlock::Code(text)
            } else {
                DescriptionBlock::Paragraph(text)
            };
            blocks.push(block);
        }
        current.clear();
    };

    while !rest.is_empty() {
        let Some(tag_start) = rest.find('<') else {
            if skip_tag.is_none() { current.push_str(rest); }
            break;
        };
        if skip_tag.is_none() {
            current.push_str(&rest[..tag_start]);
        }
        rest = &rest[tag_start..];
        let Some(tag_end) = rest.find('>') else { break };
        let raw_tag = &rest[1..tag_end];
        let token = raw_tag.trim();
        let closing = token.starts_with('/');
        let name = token.trim_start_matches('/').split_whitespace().next().unwrap_or_default()
            .trim_end_matches('/').to_ascii_lowercase();
        rest = &rest[tag_end + 1..];

        if name == "script" || name == "style" || name == "figcaption" {
            // Captions/alt-like labels consume vertical space and do not belong
            // in the recreated project description. Keep the image itself at
            // its original position in the block sequence.
            if closing { skip_tag = None; } else { skip_tag = Some(name); }
            continue;
        }
        if skip_tag.is_some() {
            continue;
        }
        if name == "img" && !closing {
            flush(&mut current, &current_kind, &mut blocks);
            if let Some(raw_url) = html_image_source(raw_tag)
                && let Some(url) = normalize_description_image_url(&raw_url, provider)
            {
                blocks.push(DescriptionBlock::Image(url));
            }
            continue;
        }
        if name == "br" {
            current.push('\n');
            continue;
        }
        if name == "hr" && !closing {
            flush(&mut current, &current_kind, &mut blocks);
            blocks.push(DescriptionBlock::Rule);
            continue;
        }
        let block_kind = matches!(name.as_str(), "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "blockquote" | "pre");
        if block_kind {
            if closing {
                flush(&mut current, &current_kind, &mut blocks);
                current_kind = "p".into();
            } else {
                flush(&mut current, &current_kind, &mut blocks);
                current_kind = name;
            }
        }
    }
    flush(&mut current, &current_kind, &mut blocks);
    blocks
}

pub(crate) fn normalize_description_image_url(url: &str, provider: CatalogProvider) -> Option<String> {
    let raw = url.trim();
    let normalized = if raw.starts_with("//") {
        format!("https:{raw}")
    } else if let Some(rest) = raw.strip_prefix("http://") {
        // Upgrade legacy HTTP description links to HTTPS before fetching.
        format!("https://{rest}")
    } else {
        raw.to_owned()
    };
    let parsed = reqwest::Url::parse(&normalized).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host = parsed.host_str().unwrap_or_default();
    let allowed = match provider {
        CatalogProvider::Modrinth => host == "cdn.modrinth.com" || host.ends_with(".modrinth.com"),
        CatalogProvider::CurseForge => {
            host == "forgecdn.net"
                || host.ends_with(".forgecdn.net")
                || host == "curseforge.com"
                || host.ends_with(".curseforge.com")
        }
    };
    allowed.then_some(normalized)
}

fn html_image_source(tag: &str) -> Option<String> {
    // CurseForge descriptions frequently lazy-load screenshots. Prefer the
    // real data-src/data-original value over transparent placeholder src.
    for attribute in ["data-src", "data-original", "data-lazy-src", "src"] {
        if let Some(value) = html_attribute_value(tag, attribute) {
            let value = value.trim();
            if value.starts_with("data:image/") {
                continue;
            }
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }

    // Some pages expose only srcset. Take its largest/first URL candidate.
    if let Some(srcset) = html_attribute_value(tag, "srcset") {
        if let Some(candidate) = srcset.split(',').next() {
            if let Some(url) = candidate.split_whitespace().next() {
                if !url.is_empty() {
                    return Some(url.to_owned());
                }
            }
        }
    }
    None
}

fn html_attribute_value(tag: &str, attribute: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let attribute_bytes = attribute.as_bytes();
    let mut search_from = 0usize;

    while search_from + attribute_bytes.len() <= bytes.len() {
        let relative = lower[search_from..].find(attribute)?;
        let start = search_from + relative;
        let end_name = start + attribute_bytes.len();
        let before_is_boundary = start == 0 || bytes[start - 1].is_ascii_whitespace();
        let after_is_boundary = end_name >= bytes.len()
            || bytes[end_name].is_ascii_whitespace()
            || bytes[end_name] == b'=';
        if before_is_boundary && after_is_boundary {
            let mut cursor = end_name;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor >= bytes.len() {
                    return None;
                }
                let quote = bytes[cursor];
                if quote == b'\'' || quote == b'"' {
                    cursor += 1;
                    let value_start = cursor;
                    while cursor < bytes.len() && bytes[cursor] != quote {
                        cursor += 1;
                    }
                    if cursor > value_start {
                        return Some(decode_html_entities(&tag[value_start..cursor]));
                    }
                    return None;
                }
                let value_start = cursor;
                while cursor < bytes.len()
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'>'
                {
                    cursor += 1;
                }
                if cursor > value_start {
                    return Some(decode_html_entities(&tag[value_start..cursor]));
                }
                return None;
            }
        }
        search_from = end_name;
    }
    None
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

fn draw_gallery_image(
    ui: &mut egui::Ui,
    url: &str,
    key: &str,
    textures: &HashMap<String, egui::TextureHandle>,
) {
    let texture = textures.get(key);
    let max_width = ui.available_width().min(980.0).max(180.0);
    let image_size = texture.map(|texture| {
        let original = texture.resolution_vec2();
        let ratio = (original.x / original.y.max(1.0)).clamp(0.45, 2.4);
        let mut width = max_width;
        let mut height = width / ratio;
        if height > 620.0 {
            height = 620.0;
            width = height * ratio;
        }
        egui::vec2(width, height)
    }).unwrap_or(egui::vec2(max_width, (max_width * 9.0 / 16.0).min(540.0)));

    if let Some(texture) = texture {
        let response = ui.add(
            egui::Image::new((texture.id(), image_size))
                .fit_to_exact_size(image_size)
                .corner_radius(egui::CornerRadius::same(10))
                .sense(egui::Sense::click()),
        );
        let clicked = response.clicked();
        response.on_hover_text("Open original image");
        if clicked {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url.to_owned()));
        }
    } else {
        let (rect, response) = ui.allocate_exact_size(image_size, egui::Sense::click());
        let painter = ui.painter();
        painter.rect_filled(rect, egui::CornerRadius::same(10), theme::SURFACE_HI);
        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(10),
            egui::Stroke::new(1.0, theme::SURFACE_HI.gamma_multiply(1.7)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Loading image…",
            egui::FontId::proportional(13.0),
            theme::TEXT_MUTED,
        );
        if response.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url.to_owned()));
        }
    }
    ui.add_space(12.0);
}

fn decode_html_entities(value: &str) -> String {
    value
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn draw_project_versions(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    icons: &HashMap<String, egui::TextureHandle>,
    russian: bool,
) {
    let request_key = format!("detail:{}:{}", project.provider.as_str(), project.project_id);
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
            row.label(if russian { "Загружаем все версии…" } else { "Loading all versions…" });
        });
        return;
    }
    if let Some(error) = state.catalog_versions_error.as_ref() {
        ui.colored_label(theme::ERROR, error);
        if ui.button(if russian { "Повторить" } else { "Retry" }).clicked() {
            state.catalog_versions_for = None;
        }
        return;
    }
    if state.catalog_versions.is_empty() {
        ui.label(if russian { "Версии не найдены." } else { "No versions found." });
        return;
    }

    let versions = state.catalog_versions.clone();
    let mut game_versions: Vec<String> = versions.iter()
        .flat_map(|version| version.game_versions.iter().cloned())
        .collect();
    game_versions.sort_by(|left, right| compare_game_versions_desc(left, right));
    game_versions.dedup();
    let mut loaders: Vec<String> = versions.iter()
        .flat_map(|version| version.loaders.iter().cloned())
        .collect();
    loaders.sort();
    loaders.dedup();

    let filters_before = (
        state.catalog_versions_game_filter.clone(),
        state.catalog_versions_loader_filter.clone(),
    );
    ui.horizontal(|toolbar| {
        egui::ComboBox::from_id_salt("catalog-version-sort")
            .selected_text(match state.catalog_versions_sort.as_str() {
                "downloads" => if russian { "По загрузкам" } else { "Downloads" },
                "name" => if russian { "По имени" } else { "Name" },
                _ => if russian { "Дата обновления / публикации" } else { "Updated / published" },
            })
            .show_ui(toolbar, |menu| {
                menu.selectable_value(&mut state.catalog_versions_sort, "published".into(), if russian { "Дата обновления / публикации" } else { "Updated / published" });
                menu.selectable_value(&mut state.catalog_versions_sort, "downloads".into(), if russian { "По загрузкам" } else { "Downloads" });
                menu.selectable_value(&mut state.catalog_versions_sort, "name".into(), if russian { "По имени" } else { "Name" });
            });

        let response = toolbar.add_sized([38.0, 34.0], egui::Button::new(""));
        let refresh_rect = response.rect;
        let refresh_clicked = response.clicked();
        response.on_hover_text(if russian { "Обновить версии" } else { "Refresh versions" });
        paint_refresh_icon(toolbar.painter(), refresh_rect, toolbar.visuals().widgets.inactive.fg_stroke.color);
        if refresh_clicked {
            state.catalog_versions_for = None;
        }
    });

    ui.horizontal(|filters| {
        let game_filter_label = if state.catalog_versions_game_filter.trim().is_empty() {
            if russian { "Все версии игры".to_owned() } else { "All game versions".to_owned() }
        } else {
            state.catalog_versions_game_filter.clone()
        };
        egui::ComboBox::from_id_salt("catalog-version-game-filter")
            .selected_text(game_filter_label)
            .width(230.0)
            .show_ui(filters, |menu| {
                menu.add(
                    egui::TextEdit::singleline(&mut state.catalog_versions_game_filter)
                        .hint_text(if russian { "Найти или ввести версию…" } else { "Search or enter a version…" })
                        .desired_width(210.0),
                );
                let game_query = state.catalog_versions_game_filter.trim().to_ascii_lowercase();
                menu.selectable_value(
                    &mut state.catalog_versions_game_filter,
                    String::new(),
                    if russian { "Все версии игры" } else { "All game versions" },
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

        let loader_filter_label = if state.catalog_versions_loader_filter.is_empty() {
            if russian { "Все загрузчики".to_owned() } else { "All mod loaders".to_owned() }
        } else {
            loader_display(&state.catalog_versions_loader_filter)
        };
        filters.horizontal(|row| {
            draw_loader_icon(row, if state.catalog_versions_loader_filter.is_empty() { "any" } else { &state.catalog_versions_loader_filter }, 16.0, icons);
            egui::ComboBox::from_id_salt("catalog-version-loader-filter")
                .selected_text(loader_filter_label)
                .show_ui(row, |menu| {
                    draw_loader_filter_option(
                        menu,
                        &mut state.catalog_versions_loader_filter,
                        "",
                        if russian { "Все загрузчики" } else { "All mod loaders" },
                        icons,
                    );
                    for loader in &loaders {
                        draw_loader_filter_option(menu, &mut state.catalog_versions_loader_filter, loader, &loader_display(loader), icons);
                    }
                });
        });
        filters.with_layout(Layout::right_to_left(Align::Center), |right| {
            right.label(RichText::new(if russian { "R — релиз   B — бета   A — альфа" } else { "R — release   B — beta   A — alpha" }).weak().size(13.5));
        });
    });
    if filters_before != (
        state.catalog_versions_game_filter.clone(),
        state.catalog_versions_loader_filter.clone(),
    ) {
        state.catalog_versions_page = 0;
    }
    ui.add_space(8.0);

    let game_filter = state.catalog_versions_game_filter.trim().to_ascii_lowercase();
    let loader_filter = state.catalog_versions_loader_filter.clone();
    let mut filtered: Vec<&CatalogVersion> = versions.iter().filter(|version| {
        let matches_game = game_filter.is_empty()
            || version.game_versions.iter().any(|value| value.to_ascii_lowercase().contains(&game_filter));
        let matches_loader = loader_filter.is_empty()
            || version.loaders.iter().any(|value| normalized_loader(value) == normalized_loader(&loader_filter));
        matches_game && matches_loader
    }).collect();
    match state.catalog_versions_sort.as_str() {
        "downloads" => filtered.sort_by(|left, right| right.downloads.cmp(&left.downloads)
            .then_with(|| right.updated.cmp(&left.updated))),
        "name" => filtered.sort_by(|left, right| left.name.to_ascii_lowercase().cmp(&right.name.to_ascii_lowercase())),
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
        summary.label(RichText::new(if russian {
            format!("Показано {}–{} из {} версий", if total == 0 { 0 } else { start + 1 }, end, total)
        } else {
            format!("Showing {}–{} of {} versions", if total == 0 { 0 } else { start + 1 }, end, total)
        }).weak().size(13.0));
        summary.with_layout(Layout::right_to_left(Align::Center), |right| {
            if right.add_enabled(page + 1 < page_count, egui::Button::new("›")).clicked() {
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
                if right.selectable_label(target == page, (target + 1).to_string()).clicked() {
                    state.catalog_versions_page = target;
                }
            }
            if right.add_enabled(page > 0, egui::Button::new("‹")).clicked() {
                state.catalog_versions_page -= 1;
            }
        });
    });

    let instances = state.instances.clone();
    let installing = state.catalog_installing.contains(&project.title);
    egui::ScrollArea::horizontal()
        .id_salt(("catalog-versions-horizontal", project.provider.as_str(), project.project_id.as_str()))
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
                    let (header_rect, _) = header.allocate_exact_size(
                        egui::vec2(inner_width, 30.0),
                        egui::Sense::hover(),
                    );
                    let headings = [
                        if russian { "Версия" } else { "Version" },
                        if russian { "Версия игры" } else { "Game version" },
                        if russian { "Загрузчик" } else { "Loader" },
                        if russian { "Опубликовано / обновлено" } else { "Published / updated" },
                        if russian { "Вес" } else { "Size" },
                        if russian { "Загрузки" } else { "Downloads" },
                        "",
                    ];
                    for index in 0..7 {
                        let rect = version_cell_rect(header_rect, &widths, CELL_GAP, index);
                        header.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(rect)
                                .layout(Layout::left_to_right(Align::Center)),
                            |cell| {
                                cell.label(RichText::new(headings[index]).strong().size(14.5));
                            },
                        );
                    }
                });

            egui::ScrollArea::vertical()
                .id_salt(("catalog-versions", project.provider.as_str(), project.project_id.as_str()))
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
                                        cell.add_sized(
                                            [widths[0] - 40.0, 48.0],
                                            egui::Label::new(
                                                RichText::new(&version.name).strong().size(16.0),
                                            ).wrap(),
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
                                        cell.add(
                                            egui::Label::new(
                                                RichText::new(game_versions).size(15.0),
                                            ).wrap(),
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
                                            if version.loaders.is_empty() {
                                                badges.label(RichText::new("—").size(14.5));
                                            } else {
                                                for loader in &version.loaders {
                                                    draw_loader_icon(badges, loader, 17.0, icons);
                                                    badges.label(
                                                        RichText::new(loader_display(loader)).size(14.0),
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
                                        cell.add(
                                            egui::Label::new(
                                                RichText::new(format_publish_date(
                                                    &version.published,
                                                    &version.updated,
                                                    russian,
                                                ))
                                                .weak()
                                                .size(14.5),
                                            ).wrap(),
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
                                        cell.label(
                                            RichText::new(downloads).weak().size(14.5),
                                        );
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
                                        let menu_response = cell.menu_button("   ", |menu| {
                                            if instances.is_empty() {
                                                menu.label(if russian { "Нет инстансов." } else { "No instances." });
                                            }
                                            for instance in &instances {
                                                let compatible = version.game_versions.iter().any(|value| value == &instance.version)
                                                    && version.loaders.iter().any(|value| loader_matches(value, instance.loader.kind()));
                                                let enabled = compatible && !installing && instance.loader.kind() != LoaderKind::Vanilla;
                                                let response = menu.add_enabled(
                                                    enabled,
                                                    egui::Button::new(format!("{}  ·  {}", instance.name, instance.version)),
                                                );
                                                if response.clicked() {
                                                    send_manual_install(state, core, project, version, &instance.id);
                                                    menu.close();
                                                }
                                                if !compatible {
                                                    menu.label(RichText::new(if russian {
                                                        format!("{}: несовместимо", instance.name)
                                                    } else {
                                                        format!("{}: incompatible", instance.name)
                                                    }).weak().small());
                                                }
                                            }
                                        });
                                        let button_rect = menu_response.response.rect;
                                        menu_response.response.on_hover_text(if russian {
                                            "Установить эту версию"
                                        } else {
                                            "Install this version"
                                        });
                                        paint_download_icon(
                                            cell.painter(),
                                            button_rect,
                                            cell.visuals().widgets.inactive.fg_stroke.color,
                                        );
                                    },
                                );
                            });
                    }
                });
        });
    if total == 0 {
        ui.label(RichText::new(if russian { "По этим фильтрам ничего не найдено." } else { "No versions match these filters." }).weak());
    }
}


fn version_cell_rect(
    row_rect: egui::Rect,
    widths: &[f32; 7],
    gap: f32,
    index: usize,
) -> egui::Rect {
    let left = row_rect.left()
        + widths.iter().take(index).sum::<f32>()
        + gap * index as f32;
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
    painter.line_segment([egui::pos2(center.x, top), egui::pos2(center.x, bottom)], stroke);
    painter.line_segment([egui::pos2(center.x - 4.5, bottom - 4.0), egui::pos2(center.x, bottom + 0.5)], stroke);
    painter.line_segment([egui::pos2(center.x + 4.5, bottom - 4.0), egui::pos2(center.x, bottom + 0.5)], stroke);
    painter.line_segment([egui::pos2(center.x - 8.0, center.y + 8.0), egui::pos2(center.x + 8.0, center.y + 8.0)], stroke);
    painter.line_segment([egui::pos2(center.x - 8.0, center.y + 4.5), egui::pos2(center.x - 8.0, center.y + 8.0)], stroke);
    painter.line_segment([egui::pos2(center.x + 8.0, center.y + 4.5), egui::pos2(center.x + 8.0, center.y + 8.0)], stroke);
}

fn paint_refresh_icon(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let center = rect.center();
    let radius = 7.0;
    let stroke = egui::Stroke::new(1.8, color);
    let points: Vec<egui::Pos2> = (0..=18)
        .map(|step| {
            let angle = (-40.0_f32 + step as f32 * 17.0).to_radians();
            egui::pos2(center.x + radius * angle.cos(), center.y + radius * angle.sin())
        })
        .collect();
    painter.add(egui::Shape::line(points, stroke));
    let tip = egui::pos2(center.x + radius * (-40.0_f32).to_radians().cos(), center.y + radius * (-40.0_f32).to_radians().sin());
    painter.line_segment([tip, tip + egui::vec2(-5.0, -1.0)], stroke);
    painter.line_segment([tip, tip + egui::vec2(-1.0, 5.0)], stroke);
}

fn compare_game_versions_desc(left: &str, right: &str) -> std::cmp::Ordering {
    let left_parts: Vec<&str> = left.split(|character: char| !character.is_ascii_alphanumeric()).filter(|part| !part.is_empty()).collect();
    let right_parts: Vec<&str> = right.split(|character: char| !character.is_ascii_alphanumeric()).filter(|part| !part.is_empty()).collect();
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
        let longer = if left_parts.len() > common { &left_parts[common..] } else { &right_parts[common..] };
        let is_prerelease = longer.iter().any(|part| {
            let qualifier = part.to_ascii_lowercase();
            ["alpha", "beta", "pre", "preview", "rc", "snapshot"]
                .iter()
                .any(|prefix| qualifier.starts_with(prefix))
        });
        let natural_order = if left_parts.len() > right_parts.len() {
            if is_prerelease { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater }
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
        "alpha" => ("A", egui::Color32::from_rgb(165, 112, 190), "Alpha"),
        "beta" => ("B", egui::Color32::from_rgb(203, 145, 59), "Beta"),
        _ => ("R", egui::Color32::from_rgb(35, 135, 84), "Release"),
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 30.0), egui::Sense::hover());
    response.on_hover_text(description);
    ui.painter().circle_filled(rect.center(), 14.0, color.gamma_multiply(0.24));
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, letter, egui::FontId::proportional(14.0), color);
}

fn format_file_size(size: Option<u64>) -> String {
    let Some(size) = size else { return "—".into() };
    if size >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", size as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if size >= 1024 * 1024 {
        format!("{:.1} MB", size as f64 / (1024.0 * 1024.0))
    } else if size >= 1024 {
        format!("{:.0} KB", size as f64 / 1024.0)
    } else {
        format!("{size} B")
    }
}

fn format_publish_date(published: &str, updated: &str, russian: bool) -> String {
    let published = published.trim();
    let updated = updated.trim();
    if !updated.is_empty() && updated != published {
        let date = updated.split('T').next().unwrap_or(updated);
        return format!("{} {date}", if russian { "Обновлено" } else { "Updated" });
    }
    if published.is_empty() {
        return "—".into();
    }
    let date = published.split('T').next().unwrap_or(published);
    format!("{} {date}", if russian { "Опубликовано" } else { "Published" })
}


fn normalized_loader(value: &str) -> String {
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

fn loader_display(value: &str) -> String {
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
        "quilt" => "Quilt".into(),
        "any" => "Any".into(),
        "minecraft" => "Vanilla".into(),
        _ => value.to_owned(),
    }
}


fn send_auto_install(state: &mut State, core: &Core, project: &CatalogProject, instance_id: &str) {
    state.catalog_next_install_request_id = state.catalog_next_install_request_id.wrapping_add(1).max(1);
    core.send(Command::InstallCatalogAuto {
        request_id: state.catalog_next_install_request_id,
        instance: instance_id.to_owned(),
        request: CatalogAutoInstallRequest {
            provider: project.provider,
            project_id: project.project_id.clone(),
            project_title: project.title.clone(),
            kind: project.kind.clone(),
        },
    });
}

fn send_manual_install(
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    version: &CatalogVersion,
    instance_id: &str,
) {
    state.catalog_next_install_request_id = state.catalog_next_install_request_id.wrapping_add(1).max(1);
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

pub(crate) fn description_image_urls(body: &str, provider: CatalogProvider) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    parse_description_blocks(body, provider)
        .into_iter()
        .filter_map(|block| match block {
            DescriptionBlock::Image(url) if seen.insert(url.clone()) => Some(url),
            _ => None,
        })
        .collect()
}

fn draw_tag(ui: &mut egui::Ui, label: &str, color: egui::Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.16))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(label).size(11.5).color(color));
        });
}

fn draw_loader_tag(ui: &mut egui::Ui, loader: &str, icons: &HashMap<String, egui::TextureHandle>) {
    egui::Frame::new()
        .fill(theme::WARNING.gamma_multiply(0.12))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(6, 3))
        .show(ui, |frame| {
            frame.horizontal(|row| {
                draw_loader_icon(row, loader, 13.0, icons);
                row.label(RichText::new(loader_display(loader)).size(11.5).color(theme::WARNING));
            });
        });
}

fn draw_loader_filter_option(
    ui: &mut egui::Ui,
    selected: &mut String,
    value: &str,
    label: &str,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    let clicked = ui.horizontal(|row| {
        draw_loader_icon(row, if value.is_empty() { "any" } else { value }, 17.0, icons);
        row.selectable_label(selected.as_str() == value, label).clicked()
    }).inner;
    if clicked {
        *selected = value.to_owned();
    }
}

/// Draws the loader's real project mark fetched from its official project assets.
/// No substitute shapes are drawn; an empty slot is reserved until the real logo arrives.
fn draw_loader_icon(
    ui: &mut egui::Ui,
    loader: &str,
    size: f32,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let key = normalized_loader(loader);
    let Some(texture) = icons.get(&format!("loader:{key}")) else {
        // Reserve the icon slot without drawing a substitute shape: the actual
        // loader mark appears as soon as its official asset has downloaded.
        return;
    };
    egui::Image::new((texture.id(), egui::vec2(size, size)))
        .fit_to_exact_size(egui::vec2(size, size))
        .paint_at(ui, rect);
}

fn format_count(value: u64) -> String {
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

fn loader_kind_label(loader: LoaderKind) -> &'static str {
    match loader {
        LoaderKind::Vanilla => "Vanilla",
        LoaderKind::Fabric => "Fabric",
        LoaderKind::Forge => "Forge",
        LoaderKind::NeoForge => "NeoForge",
    }
}

fn loader_matches(name: &str, loader: LoaderKind) -> bool {
    if name.eq_ignore_ascii_case("any") {
        return loader != LoaderKind::Vanilla;
    }
    match loader {
        LoaderKind::Vanilla => name.eq_ignore_ascii_case("minecraft") || name.eq_ignore_ascii_case("vanilla"),
        LoaderKind::Fabric => name.eq_ignore_ascii_case("fabric"),
        LoaderKind::Forge => name.eq_ignore_ascii_case("forge"),
        LoaderKind::NeoForge => name.eq_ignore_ascii_case("neoforge"),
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
    use super::{
        DescriptionBlock, compare_game_versions_desc, format_count, format_publish_date, iso_date_days, loader_matches, parse_description_blocks,
    };
    use stl_core::CatalogProvider;

    #[test]
    fn formats_download_counts_for_cards() {
        assert_eq!(format_count(950), "950");
        assert_eq!(format_count(12_500), "12.5k");
        assert_eq!(format_count(2_400_000), "2.4M");
    }


    #[test]
    fn sorts_game_versions_from_newest_to_oldest() {
        let mut versions = vec!["1.20.1".to_owned(), "1.21.1".to_owned(), "1.21.10".to_owned(), "1.21".to_owned()];
        versions.sort_by(|left, right| compare_game_versions_desc(left, right));
        assert_eq!(versions, vec![
            "1.21.10".to_owned(),
            "1.21.1".to_owned(),
            "1.21".to_owned(),
            "1.20.1".to_owned(),
        ]);
    }

    #[test]
    fn version_date_prefers_last_update_and_falls_back_to_published() {
        assert_eq!(format_publish_date("2026-01-01T00:00:00Z", "2026-02-03T00:00:00Z", false), "Updated 2026-02-03");
        assert_eq!(format_publish_date("2026-01-01T00:00:00Z", "", false), "Published 2026-01-01");
        assert_eq!(format_publish_date("2026-01-01T00:00:00Z", "2026-01-01T00:00:00Z", true), "Опубликовано 2026-01-01");
    }

    #[test]
    fn parses_project_updated_days_from_iso_date() {
        assert_eq!(iso_date_days("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_date_days("not-a-date"), None);
    }

    #[test]
    fn markdown_description_keeps_headings_paragraphs_and_lists() {
        let blocks = parse_description_blocks(
            "# Overview\n\nA readable paragraph.\n\n- First item\n- Second item",
            CatalogProvider::Modrinth,
        );
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Heading(1, text) if text == "Overview")));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text == "A readable paragraph.")));
        assert_eq!(blocks.iter().filter(|block| matches!(block, DescriptionBlock::ListItem(_))).count(), 2);
    }

    #[test]
    fn universal_mod_loader_is_compatible_with_non_vanilla_instances() {
        assert!(loader_matches("any", stl_core::LoaderKind::Fabric));
        assert!(loader_matches("Any", stl_core::LoaderKind::Forge));
        assert!(!loader_matches("any", stl_core::LoaderKind::Vanilla));
    }

    #[test]
    fn html_description_keeps_headings_and_list_items_without_tags() {
        let blocks = parse_description_blocks(
            "<h2>Install</h2><p>Place the jar in mods.</p><ul><li>Restart</li></ul>",
            CatalogProvider::CurseForge,
        );
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Heading(2, text) if text == "Install")));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text == "Place the jar in mods.")));
        assert!(blocks.iter().any(|block| matches!(block, DescriptionBlock::ListItem(text) if text == "Restart")));
    }

    #[test]
    fn description_images_remain_in_source_order_without_caption_text() {
        let markdown = parse_description_blocks(
            "Before image.\n\n![image name](https://cdn.modrinth.com/data/test/images/demo.gif)\n\nAfter image.",
            CatalogProvider::Modrinth,
        );
        assert!(matches!(markdown.first(), Some(DescriptionBlock::Paragraph(text)) if text == "Before image."));
        assert!(matches!(markdown.get(1), Some(DescriptionBlock::Image(url)) if url.ends_with("demo.gif")));
        assert!(matches!(markdown.get(2), Some(DescriptionBlock::Paragraph(text)) if text == "After image."));

        let html = parse_description_blocks(
            "<p>Before</p><figure><img alt=\"not rendered\" src=\"data:image/gif;base64,AA==\" data-src=\"http://media.forgecdn.net/files/demo.gif\"><figcaption>Do not show this caption</figcaption></figure><p>After</p>",
            CatalogProvider::CurseForge,
        );
        assert!(matches!(html.get(1), Some(DescriptionBlock::Image(url)) if url.starts_with("https://media.forgecdn.net/")));
        assert!(!html.iter().any(|block| matches!(block, DescriptionBlock::Paragraph(text) if text.contains("Do not show this caption"))));

        let srcset = parse_description_blocks(
            "<img srcset=\"https://media.forgecdn.net/images/a.gif 1x, https://media.forgecdn.net/images/a-large.gif 2x\">",
            CatalogProvider::CurseForge,
        );
        assert!(matches!(srcset.first(), Some(DescriptionBlock::Image(url)) if url.ends_with("a.gif")));
    }
}
