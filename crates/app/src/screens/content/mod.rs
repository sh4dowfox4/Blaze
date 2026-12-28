//! Live mod catalog browser for Modrinth and the server-side CurseForge proxy.

mod details;
mod parser;
mod versions;

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, RichText};
use stl_core::{
    CatalogAutoInstallRequest, CatalogDetailsRequest, CatalogInstallRequest,
    CatalogProvider, CatalogProject, CatalogVersion, Command, Core,
    Instance, InstanceFile, Loader, LoaderKind,
};

use crate::screens::editor;
use crate::state::{Screen, State};
use crate::theme;
use crate::ui;

use details::draw_project_page;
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

pub fn show(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    icons: &HashMap<String, egui::TextureHandle>,
    description_blocks: &[DescriptionBlock],
) {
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

    let russian = state.settings.language == "ru";
    if state.catalog_selected_project.is_some() {
        draw_project_page(ui, state, core, icons, russian, description_blocks);
    } else {
        draw_header(ui, russian);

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
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(
            RichText::new(if russian { "Контент" } else { "Content" })
                .strong()
                .size(24.0),
        );
        ui.label(
            RichText::new(if russian {
                "Находи моды, сборки, ресурспаки, датапаки и шейдеры для своих инстансов."
            } else {
                "Discover mods, modpacks, resource packs, data packs and shaders for your instances."
            })
            .weak()
            .size(13.0),
        );
    });
    ui.add_space(16.0);
}

fn draw_catalog_toolbar(ui: &mut egui::Ui, state: &mut State, russian: bool) {
    egui::ScrollArea::horizontal()
        .id_salt("content-catalog-toolbar")
        .auto_shrink([false, true])
        .show(ui, |toolbar| {
            toolbar.horizontal(|row| {
                row.spacing_mut().item_spacing.x = 6.0;
                // Source pill group
                egui::Frame::new()
                    .fill(theme::SURFACE)
                    .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
                    .inner_margin(egui::Margin::symmetric(5, 4))
                    .show(row, |group| {
                        group.spacing_mut().item_spacing.x = 4.0;
                        provider_button(group, state, "modrinth", "Modrinth");
                        provider_button(group, state, "curseforge", "CurseForge");
                    });

                row.add_space(8.0);

                // Category pill group
                egui::Frame::new()
                    .fill(theme::SURFACE)
                    .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
                    .inner_margin(egui::Margin::symmetric(5, 4))
                    .show(row, |group| {
                        group.spacing_mut().item_spacing.x = 4.0;
                        for (key, english) in TYPE_FILTERS.iter().copied() {
                            let label = if russian {
                                match key {
                                    "mods" => "Моды",
                                    "modpacks" => "Сборки",
                                    "resourcepacks" => "Ресурспаки",
                                    "datapacks" => "Датапаки",
                                    "shaders" => "Шейдеры",
                                    _ => english,
                                }
                            } else {
                                english
                            };
                            let active = state.catalog_kind == key;
                            if toolbar_pill(group, label, active, theme::accent()).clicked() {
                                state.catalog_kind = key.to_owned();
                                // Each content type has its own loader semantics.
                                state.catalog_loader.clear();
                                state.catalog_environment.clear();
                                state.catalog_page = 0;
                            }
                        }
                    });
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
    let hover_t = theme::anim_bool(ui.ctx(), response.id.with("hover"), response.hovered(), 0.14);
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
        (theme::TEXT_MUTED.r() as f32 + (accent.r() as f32 - theme::TEXT_MUTED.r() as f32) * active_t) as u8,
        (theme::TEXT_MUTED.g() as f32 + (accent.g() as f32 - theme::TEXT_MUTED.g() as f32) * active_t) as u8,
        (theme::TEXT_MUTED.b() as f32 + (accent.b() as f32 - theme::TEXT_MUTED.b() as f32) * active_t) as u8,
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
    russian: bool,
    width: f32,
    icons: &HashMap<String, egui::TextureHandle>,
) {
    let any_active = state.catalog_target_instance.is_some()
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
                        draw_tag(
                            right,
                            &crate::i18n::tr("content.active"),
                            theme::accent(),
                        );
                    });
                }
            });
            panel.add_space(10.0);
            panel.separator();
            panel.add_space(12.0);

            // 0. Target Instance dropdown (icon · name · loader · version)
            panel.label(
                RichText::new(crate::i18n::tr("content.target_instance"))
                    .strong()
                    .size(13.0),
            );
            panel.add_space(4.0);
            let target_summary = state
                .catalog_target_instance
                .as_deref()
                .and_then(|tid| state.instances.iter().find(|i| i.id == tid))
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
            let clip = egui::Rect::from_min_max(
                egui::pos2(ir.left() + 10.0, ir.top()),
                egui::pos2(ir.right() - 24.0, ir.bottom()),
            );
            panel.painter().with_clip_rect(clip).galley(
                egui::pos2(ir.left() + 12.0, ir.center().y - galley.size().y * 0.5),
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
                if !state.instances.is_empty() {
                    menu.separator();
                    let instances = state.instances.clone();
                    for inst in &instances {
                        let loader = loader_kind_label(inst.loader.kind());
                        let is_selected =
                            state.catalog_target_instance.as_deref() == Some(inst.id.as_str());
                        if draw_instance_picker_row(menu, inst, loader, is_selected, true).clicked()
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
                - if clear_width > 0.0 { input_gap * 2.0 } else { input_gap })
                .max(60.0);

            panel.horizontal(|row| {
                row.spacing_mut().item_spacing.x = input_gap;
                row.spacing_mut().interact_size.y = 30.0;
                row.add_sized(
                    [text_width, 30.0],
                    egui::TextEdit::singleline(&mut state.catalog_game_version)
                        .align(egui::Align2::LEFT_CENTER)
                        .margin(egui::Margin::symmetric(10, 4))
                        .hint_text(if russian { "Любая (1.21.1)" } else { "Any (1.21.1)" }),
                );

                if !typed_version.is_empty()
                    && row
                        .add_sized(
                            [28.0, 30.0],
                            theme::soft(egui::RichText::new("×"))
                                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
                        )
                        .on_hover_text(if russian { "Очистить версию" } else { "Clear version" })
                        .clicked()
                {
                    state.catalog_game_version.clear();
                    state.catalog_page = 0;
                }

                let arrow_resp = row.add_sized(
                    [dropdown_width, 30.0],
                    theme::soft("")
                        .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
                );
                let ar = arrow_resp.rect;
                let tri = vec![
                    egui::pos2(ar.center().x - 4.5, ar.center().y - 2.0),
                    egui::pos2(ar.center().x + 4.5, ar.center().y - 2.0),
                    egui::pos2(ar.center().x, ar.center().y + 3.0),
                ];
                row.painter().add(egui::Shape::convex_polygon(
                    tri,
                    if arrow_resp.hovered() { egui::Color32::WHITE } else { theme::TEXT_MUTED },
                    egui::Stroke::NONE,
                ));
                let menu_width = 180.0;
                egui::Popup::menu(&arrow_resp).show(|menu| {
                    menu.set_min_width(menu_width);
                    menu.set_max_width(menu_width);
                    if draw_filter_menu_row(
                        menu,
                        state.catalog_game_version.trim().is_empty(),
                        if russian { "Любая версия" } else { "Any version" },
                        None,
                    )
                    .clicked()
                    {
                        state.catalog_game_version.clear();
                        state.catalog_page = 0;
                        menu.close();
                    }
                    menu.separator();
                    let releases: Vec<String> = state
                        .versions
                        .iter()
                        .filter(|v| {
                            v.kind == stl_core::VersionKind::Release
                                && (typed_version.is_empty()
                                    || v.id.to_ascii_lowercase().contains(&typed_version))
                        })
                        .map(|v| v.id.clone())
                        .collect();
                    if releases.is_empty() {
                        menu.label(
                            RichText::new(if russian {
                                "Совпадений нет"
                            } else {
                                "No matches"
                            })
                            .weak()
                            .size(12.0),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .max_height(240.0)
                            .show(menu, |scroll| {
                                for ver in releases {
                                    let selected = state.catalog_game_version.trim() == ver;
                                    if draw_filter_menu_row(scroll, selected, &ver, None).clicked() {
                                        state.catalog_game_version = ver;
                                        state.catalog_page = 0;
                                        scroll.close();
                                    }
                                }
                            });
                    }
                });
            });

            // 2. Loader dropdown
            match state.catalog_kind.as_str() {
                "mods" | "modpacks" => {
                    panel.add_space(14.0);
                    panel.label(
                        RichText::new(if russian { "Загрузчик модов" } else { "Mod loader" })
                            .strong()
                            .size(13.0),
                    );
                    panel.add_space(4.0);
                    let loader_options = ["", "Fabric", "Forge", "NeoForge"];
                    let loader_labels: Vec<(&str, &str)> = loader_options
                        .iter()
                        .map(|&l| {
                            let lbl = if l.is_empty() {
                                if russian { "Любой" } else { "Any" }
                            } else {
                                l
                            };
                            (l, lbl)
                        })
                        .collect();
                    draw_loader_dropdown(
                        panel,
                        "catalog-loader-filter",
                        &mut state.catalog_loader,
                        &loader_labels,
                        if russian { "Любой" } else { "Any" },
                        inner_width,
                        icons,
                    );

                    if state.catalog_kind == "mods" {
                        panel.add_space(14.0);
                        panel.label(
                            RichText::new(if russian { "Среда (Environment)" } else { "Environment" })
                                .strong()
                                .size(13.0),
                        );
                        panel.add_space(4.0);
                        let env_options = [
                            ("", if russian { "Любая" } else { "Any" }),
                            ("Client", if russian { "Только клиент" } else { "Client only" }),
                            ("Server", if russian { "Только сервер" } else { "Server only" }),
                            (
                                "Client and Server",
                                if russian { "Клиент и сервер" } else { "Client and Server" },
                            ),
                        ];
                        let before_env = state.catalog_environment.clone();
                        draw_simple_dropdown(
                            panel,
                            "catalog-environment-filter",
                            &mut state.catalog_environment,
                            &env_options,
                            if russian { "Любая" } else { "Any" },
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
                        RichText::new(if russian {
                            "Загрузчик шейдеров"
                        } else {
                            "Shader loader"
                        })
                        .strong()
                        .size(13.0),
                    );
                    panel.add_space(4.0);
                    let loader_options = ["", "Iris", "OptiFine", "Vanilla", "Canvas"];
                    let loader_labels: Vec<(&str, &str)> = loader_options
                        .iter()
                        .map(|&l| {
                            let lbl = if l.is_empty() {
                                if russian { "Любой" } else { "Any" }
                            } else {
                                l
                            };
                            (l, lbl)
                        })
                        .collect();
                    draw_loader_dropdown(
                        panel,
                        "catalog-shader-loader-filter",
                        &mut state.catalog_loader,
                        &loader_labels,
                        if russian { "Любой" } else { "Any" },
                        inner_width,
                        icons,
                    );
                }
                "resourcepacks" | "datapacks" => {}
                _ => {}
            }

            panel.add_space(16.0);
            panel.separator();
            panel.add_space(12.0);
            let clear_btn = theme::tonal(
                RichText::new(if russian { "Сбросить фильтры" } else { "Clear filters" })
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
    let accent = if provider == "curseforge" {
        egui::Color32::from_rgb(241, 134, 64)
    } else {
        egui::Color32::from_rgb(27, 217, 106)
    };
    if toolbar_pill(ui, label, selected, accent).clicked() {
        state.catalog_provider = provider.to_owned();
        state.catalog_page = 0;
    }
}

fn draw_search(ui: &mut egui::Ui, state: &mut State, russian: bool) {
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
                    .hint_text(if russian {
                        "Поиск по названию, автору или категории..."
                    } else {
                        "Search mods, authors or categories..."
                    }),
            );

            egui::ComboBox::from_id_salt("catalog-page-size")
                .selected_text(format!("{} / {}", if russian { "На стр." } else { "Per page" }, state.catalog_page_size))
                .width(112.0)
                .truncate()
                .show_ui(bar, |menu| {
                    for amount in [5_usize, 10, 15, 20, 50, 100] {
                        menu.selectable_value(&mut state.catalog_page_size, amount, amount.to_string());
                    }
                });

            if state.catalog_sort == "published" {
                state.catalog_sort = "relevance".into();
            }
            egui::ComboBox::from_id_salt("catalog-sort")
                .selected_text(if russian {
                    format!("Сортировка: {}", match state.catalog_sort.as_str() {
                        "downloads" => "По загрузкам",
                        "updated" => "Дата обновления",
                        _ => "По релевантности",
                    })
                } else {
                    format!("Sort by: {}", match state.catalog_sort.as_str() {
                        "downloads" => "Downloads",
                        "updated" => "Date updated",
                        _ => "Relevance",
                    })
                })
                .width(224.0)
                .truncate()
                .show_ui(bar, |menu| {
                    menu.selectable_value(&mut state.catalog_sort, "relevance".into(), if russian { "По релевантности" } else { "Relevance" });
                    menu.selectable_value(&mut state.catalog_sort, "downloads".into(), if russian { "По загрузкам" } else { "Downloads" });
                    menu.selectable_value(&mut state.catalog_sort, "updated".into(), if russian { "Дата обновления" } else { "Date updated" });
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
    // Reserve a dedicated rectangle at the very bottom of the results column for
    // pagination. The pager is positioned from the column's actual bounds, not
    // placed after the scroll area's content, so it cannot be pushed below view.
    const PAGER_FOOTER_HEIGHT: f32 = 56.0;
    const LIST_FOOTER_GAP: f32 = 8.0;
    const PAGER_BOTTOM_INSET: f32 = 14.0;
    let region_size = ui.available_size();
    ui.allocate_ui_with_layout(
        region_size,
        Layout::top_down(Align::Min),
        |panel| {
            let bounds = panel.max_rect();
            let pager_bottom = (bounds.bottom() - PAGER_BOTTOM_INSET).max(bounds.top());
            let pager_top = (pager_bottom - PAGER_FOOTER_HEIGHT).max(bounds.top());
            let list_bottom = (pager_top - LIST_FOOTER_GAP).max(bounds.top());
            let list_rect = egui::Rect::from_min_max(
                bounds.min,
                egui::pos2(bounds.right(), list_bottom),
            );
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
                                draw_item(list, state, core, project, icons, russian);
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
                    draw_catalog_pagination(footer, state, russian);
                },
            );
        },
    );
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

    egui::Frame::new()
        .fill(theme::SURFACE_HI)
        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI.gamma_multiply(1.8)))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 6))
        .show(ui, |footer| {
            footer.set_min_width(footer.available_width());
            footer.set_min_height(38.0);
            footer.horizontal(|pager| {
                pager.label(RichText::new(if russian {
                    format!("Страница {} из {}", current_page, page_count)
                } else {
                    format!("Page {} of {}", current_page, page_count)
                }).strong().size(13.5).color(theme::TEXT_MUTED));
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
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 32.0), sense);
    let visuals = ui.visuals();
    let fill = if !enabled {
        theme::SURFACE
    } else if response.hovered() {
        theme::SURFACE_HI
    } else {
        theme::SURFACE
    };
    ui.painter().rect_filled(rect, egui::CornerRadius::same(8), fill);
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
    let color = if enabled { visuals.text_color() } else { theme::TEXT_MUTED };
    let center = rect.center();
    // The previous-page control must visibly point left; next-page points right.
    let (tip_x, tail_x) = if left {
        (center.x - 3.5, center.x + 3.5)
    } else {
        (center.x + 3.5, center.x - 3.5)
    };
    let stroke = egui::Stroke::new(1.8, color);
    let tip = egui::pos2(tip_x, center.y);
    ui.painter().line_segment(
        [egui::pos2(tail_x, center.y - 5.0), tip],
        stroke,
    );
    ui.painter().line_segment(
        [tip, egui::pos2(tail_x, center.y + 5.0)],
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
    const AVATAR_SIZE: f32 = 92.0;
    const CARD_HEIGHT: f32 = MOD_CARD_HEIGHT;
    const ACTIONS_WIDTH: f32 = 198.0;
    const ROW_GAP: f32 = 16.0;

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
        (theme::SURFACE_HI.r() as f32 + (theme::accent().r() as f32 - theme::SURFACE_HI.r() as f32) * 0.55 * hover_t) as u8,
        (theme::SURFACE_HI.g() as f32 + (theme::accent().g() as f32 - theme::SURFACE_HI.g() as f32) * 0.55 * hover_t) as u8,
        (theme::SURFACE_HI.b() as f32 + (theme::accent().b() as f32 - theme::SURFACE_HI.b() as f32) * 0.55 * hover_t) as u8,
    );

    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(egui::Stroke::new(1.0, border_color))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .corner_radius(egui::CornerRadius::same(12))
        .show(ui, |card| {
            let min_card_width = AVATAR_SIZE + ACTIONS_WIDTH + 140.0 + ROW_GAP * 2.0;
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
                        .on_hover_text(if russian {
                            "Открыть страницу мода"
                        } else {
                            "Open project page"
                        });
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
                        egui::pos2(row_rect.right() - ACTIONS_WIDTH, row_rect.top()),
                        egui::vec2(ACTIONS_WIDTH, CARD_HEIGHT),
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
                            tags_top = draw_item_info(info, item, russian, icons);
                        },
                    );
                    row.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(action_rect)
                            .layout(Layout::top_down(Align::Max)),
                        |actions| {
                            actions.set_min_width(ACTIONS_WIDTH);
                            actions.set_max_width(ACTIONS_WIDTH);

                            let button_rect = egui::Rect::from_min_size(
                                action_rect.min,
                                egui::vec2(ACTIONS_WIDTH, 42.0),
                            );
                            actions.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(button_rect)
                                    .layout(Layout::right_to_left(Align::Center)),
                                |button_row| {
                                    draw_add_to_instance_button(
                                        button_row,
                                        state,
                                        core,
                                        item,
                                        russian,
                                        188.0,
                                        40.0,
                                    );
                                },
                            );

                            const STATS_HEIGHT: f32 = 22.0;
                            // Align the metrics row with the category chips on the
                            // left side of the card.
                            let stats_rect = egui::Rect::from_min_size(
                                egui::pos2(
                                    action_rect.right() - ACTIONS_WIDTH,
                                    action_rect.top() + tags_top,
                                ),
                                egui::vec2(ACTIONS_WIDTH, STATS_HEIGHT),
                            );
                            actions.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(stats_rect)
                                    .layout(Layout::right_to_left(Align::Center)),
                                |stats| draw_project_stats(stats, item, russian),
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
    russian: bool,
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
    let author = format!(
        "{} {}",
        if russian { "от" } else { "by" },
        item.author
    );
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
                if russian { "Клиент" } else { "Client" }
            } else if item.environment == "Server" {
                if russian { "Сервер" } else { "Server" }
            } else if item.environment == "Client and Server" {
                if russian { "Клиент и сервер" } else { "Client & Server" }
            } else {
                "—"
            };
            if environment != "—" {
                draw_tag(tags_row, environment, theme::accent());
            }

            let mut shown_loaders = Vec::new();
            let mut shown_categories = 0usize;
            for category in &item.categories {
                if let Some(loader) = loader_category_name(category) {
                    if loader != "quilt" && !shown_loaders.contains(&loader) && shown_loaders.len() < 3 {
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
    let words: Vec<String> = raw
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() {
        raw.to_owned()
    } else {
        words.join(" ")
    }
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
        ui.painter().rect_filled(rect, egui::CornerRadius::same(12), theme::SURFACE_HI);
    }
}

pub(super) fn draw_project_stats(ui: &mut egui::Ui, project: &CatalogProject, russian: bool) {
    // Keep the three metrics inside the fixed action column. Each metric gets
    // one third of the row, truncates its value when needed, and is right-aligned
    // within that cell so large values can never escape the tile bounds.
    let metrics = [
        (MetricIcon::Update, format_days_ago(&project.updated, russian)),
        (
            MetricIcon::Like,
            if project.follows > 0 {
                format_count(project.follows)
            } else {
                "—".to_owned()
            },
        ),
        (MetricIcon::Download, format_count(project.downloads)),
    ];
    let color = theme::TEXT_MUTED;
    let font_id = egui::FontId::proportional(11.5);
    let icon_width = 12.0;
    let icon_gap = 3.0;
    let bounds = ui.max_rect();
    let cell_width = (bounds.width() / metrics.len() as f32).max(0.0);
    let center_y = bounds.center().y;
    let painter = ui.painter().with_clip_rect(bounds);

    for (index, (icon, value)) in metrics.iter().enumerate() {
        let cell_left = bounds.left() + cell_width * index as f32;
        let cell_right = if index + 1 == metrics.len() {
            bounds.right()
        } else {
            cell_left + cell_width
        };
        let text_max_width = (cell_right - cell_left - icon_width - icon_gap - 3.0).max(0.0);
        let fitted_value = fit_metric_text(ui, value, &font_id, color, text_max_width);
        let galley = painter.layout_no_wrap(fitted_value.clone(), font_id.clone(), color);
        let group_width = icon_width + icon_gap + galley.size().x;
        let x = (cell_right - group_width).max(cell_left);
        let icon_rect = egui::Rect::from_min_size(
            egui::pos2(x, center_y - icon_width * 0.5),
            egui::vec2(icon_width, icon_width),
        );
        paint_project_metric_icon(&painter, icon_rect, *icon, color);
        let response = ui.interact(
            icon_rect,
            ui.scope_id().with(("project-metric", index)),
            egui::Sense::hover(),
        );
        response.on_hover_text(match icon {
            MetricIcon::Download => format!("Downloads: {value}"),
            MetricIcon::Like => format!("Likes / follows: {value}"),
            MetricIcon::Update => format!("Last updated: {value}"),
        });
        painter.text(
            egui::pos2(x + icon_width + icon_gap, center_y),
            egui::Align2::LEFT_CENTER,
            fitted_value,
            font_id.clone(),
            color,
        );
    }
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
            .x <= max_width
    };
    if fits(value) {
        return value.to_owned();
    }

    let mut chars: Vec<char> = value.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let candidate = format!("{}…", chars.iter().collect::<String>());
        if fits(&candidate) {
            return candidate;
        }
    }
    if fits("…") { "…".to_owned() } else { String::new() }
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
                [egui::pos2(c.x, rect.top() + 1.0), egui::pos2(c.x, rect.bottom() - 5.0)],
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
                [egui::pos2(rect.left() + 1.0, rect.bottom() - 1.0), egui::pos2(rect.right() - 1.0, rect.bottom() - 1.0)],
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
}

pub(super) fn format_days_ago(timestamp: &str, russian: bool) -> String {
    let Some(date_days) = iso_date_days(timestamp) else {
        return "—".to_owned();
    };
    let today = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| (duration.as_secs() / 86_400) as i64)
        .unwrap_or(date_days);
    let days = today.saturating_sub(date_days).max(0);
    if russian {
        format!("{days}д")
    } else {
        format!("{days}d")
    }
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
    let era = if adjusted_year >= 0 { adjusted_year } else { adjusted_year - 399 } / 400;
    let year_of_era = adjusted_year - era * 400;
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

pub(super) fn draw_add_to_instance_button(
    ui: &mut egui::Ui,
    state: &mut State,
    core: &Core,
    project: &CatalogProject,
    russian: bool,
    min_width: f32,
    height: f32,
) {
    let label_text = if russian {
        "+ Добавить в инстанс"
    } else {
        "+ Add to instance"
    };
    if project.kind == "modpacks" {
        let install_label = if russian {
            "+ Установить сборку"
        } else {
            "+ Install modpack"
        };
        let installing = state.is_catalog_installing(&project.title);
        let clicked = ui
            .allocate_ui_with_layout(
                egui::vec2(min_width, height),
                Layout::centered_and_justified(egui::Direction::LeftToRight),
                |slot| {
                    slot.add_enabled(
                        !installing,
                        theme::primary_sized(install_label, 13.5)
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
                    theme::primary_sized(label_text, 13.5)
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
        let instances = state.instances.clone();
        if instances.is_empty() {
            menu.label(crate::i18n::tr("content.no_instances"));
        }
        for instance in &instances {
            let loader = loader_kind_label(instance.loader.kind());
            let requires_mod_loader = project.kind == "mods";
            let supported_loader = !requires_mod_loader
                || !matches!(instance.loader.kind(), LoaderKind::Vanilla | LoaderKind::Horizon);
            let metadata_suggests_compatible = (project.game_versions.is_empty()
                || project.game_versions.iter().any(|version| version == &instance.version))
                && (!requires_mod_loader
                    || project.loaders.is_empty()
                    || project.loaders.iter().any(|loader| loader_matches(loader, instance.loader.kind())));
            let enabled = supported_loader && !instance.version.is_empty();
            if draw_instance_picker_row(menu, instance, loader, false, enabled).clicked() {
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
                let note = if russian {
                    format!("{}: совместимость будет проверена перед загрузкой", instance.name)
                } else {
                    format!("{}: compatibility will be verified before download", instance.name)
                };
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
                theme::neutral(if russian {
                    "Создать новый инстанс и добавить"
                } else {
                    "Create new instance and add"
                })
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
            draft.version = project.game_versions.iter()
                .find(|supported| state.versions.iter().any(|version| {
                    version.id.as_str() == supported.as_str() && version.kind == stl_core::VersionKind::Release
                }))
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
        author: file.author.clone().unwrap_or_else(|| "Unknown author".to_owned()),
        description: String::new(),
        icon_url: None,
        downloads: 0,
        follows: 0,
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

pub(super) fn ensure_project_details_loaded(state: &mut State, core: &Core, project: &CatalogProject) {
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
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, height),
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


pub(super) fn send_auto_install(state: &mut State, core: &Core, project: &CatalogProject, instance_id: &str) {
    state.catalog_next_install_request_id = state.catalog_next_install_request_id.wrapping_add(1).max(1);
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

pub(super) fn draw_tag(ui: &mut egui::Ui, label: &str, color: egui::Color32) {
    const TAG_HEIGHT: f32 = 22.0;
    let font = egui::FontId::proportional(11.5);
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, color);
    let width = galley.size().x + 16.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, TAG_HEIGHT), egui::Sense::hover());
    ui.painter().rect_filled(rect, egui::CornerRadius::same(theme::RADIUS_BADGE), color.gamma_multiply(0.16));
    ui.painter().galley(
        egui::pos2(rect.left() + 8.0, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
}

pub(super) fn draw_loader_tag(ui: &mut egui::Ui, loader: &str, icons: &HashMap<String, egui::TextureHandle>) {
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
    ui.painter().rect_filled(rect, egui::CornerRadius::same(6), color.gamma_multiply(0.14));
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 7.0 + ICON_SIZE * 0.5, rect.center().y),
        egui::vec2(ICON_SIZE, ICON_SIZE),
    );
    paint_loader_icon_at(ui, icon_rect, loader, icons);
    ui.painter().galley(
        egui::pos2(icon_rect.right() + 5.0, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
}

/// Renders one instance choice as: `[icon]  Name   Loader   Version`.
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

    // Compact rounded icon square with instance initial (or loader color)
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        egui::vec2(20.0, 20.0),
    );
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
        if enabled { badge_color } else { theme::TEXT_MUTED },
    );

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
        theme::outline("")
            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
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
    let galley = ui.painter().layout_no_wrap(
        current_label,
        egui::FontId::proportional(13.0),
        fg,
    );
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
    ui.painter().line_segment([egui::pos2(cx - 4.0, cy - 2.0), egui::pos2(cx, cy + 2.5)], chev);
    ui.painter().line_segment([egui::pos2(cx, cy + 2.5), egui::pos2(cx + 4.0, cy - 2.0)], chev);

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
        .unwrap_or(if selected.is_empty() { any_label } else { selected.as_str() });
    let height = 30.0;
    let response = ui.add_sized(
        [width, height],
        theme::outline("")
            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
    );
    let r = response.rect;
    let fg = if response.hovered() {
        egui::Color32::from_rgb(245, 247, 250)
    } else {
        ui.visuals().text_color()
    };
    let galley = ui
        .painter()
        .layout_no_wrap(current_label.to_owned(), egui::FontId::proportional(13.0), fg);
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
    ui.painter()
        .line_segment([egui::pos2(cx - 4.0, cy - 2.0), egui::pos2(cx, cy + 2.5)], chev);
    ui.painter()
        .line_segment([egui::pos2(cx, cy + 2.5), egui::pos2(cx + 4.0, cy - 2.0)], chev);

    let menu_width = width.max(170.0);
    egui::Popup::menu(&response).show(|menu| {
        menu.set_min_width(menu_width);
        menu.set_max_width(menu_width);
        for (val, lbl) in options {
            if draw_filter_menu_row(
                menu,
                selected.as_str() == *val,
                lbl,
                None,
            )
            .clicked()
            {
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
    ui.painter().circle_filled(rect.center(), rect.width() * 0.46, color.gamma_multiply(0.22));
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
    if draw_filter_menu_row(
        ui,
        selected.as_str() == value,
        label,
        leading,
    )
    .clicked()
    {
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
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, ROW_HEIGHT),
        egui::Sense::click(),
    );
    let hovered = response.hovered();
    let fill = if selected {
        theme::accent().gamma_multiply(0.20)
    } else if hovered {
        theme::SURFACE_HI
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(theme::RADIUS_BADGE),
        fill,
    );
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
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(13.0),
        color,
    );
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
    ui.painter().rect_filled(rect, egui::CornerRadius::same(4), color);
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

pub(super) fn loader_kind_label(loader: LoaderKind) -> &'static str {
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
        LoaderKind::Vanilla => name.eq_ignore_ascii_case("minecraft") || name.eq_ignore_ascii_case("vanilla"),
        LoaderKind::Fabric => name.eq_ignore_ascii_case("fabric"),
        LoaderKind::Forge => name.eq_ignore_ascii_case("forge"),
        LoaderKind::NeoForge => name.eq_ignore_ascii_case("neoforge"),
        LoaderKind::Horizon => name.eq_ignore_ascii_case("horizon"),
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
    use super::*;
    use super::versions::loader_category_name;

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
            description: "This is a fairly long description that should wrap into two lines inside the card.".into(),
            icon_url: None,
            downloads: 1234,
            follows: 12,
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
                        tags_top = draw_item_info(info, project, false, &icons);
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
        assert!((offsets[0] - offsets[1]).abs() < 0.5, "description height must not move tags");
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
        assert_eq!(loader_category_name("NeoForge"), Some("neoforge".to_owned()));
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
