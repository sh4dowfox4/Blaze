use eframe::egui::{self, Align, Layout, RichText};
use stl_core::{
    Command, Core, Instance, InstanceFile, InstanceTreeEntry, JobKind, Loader, SeasonManifest,
};

use crate::screens::{content, editor};
use crate::state::{Account, Screen, ShareFlow, State};
use crate::theme;
use crate::ui;
use stl_core::LoaderKind;

enum Action {
    Edit(Instance),
    Play(String),
    Stop,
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
    Copy(String),
    Share(Instance),
    OpenDetails(String),
    InstallSeason(SeasonManifest),
    CancelJob,
}

/// Draw a fixed-size instance tile without relying on optional Unicode icon glyphs.
pub(super) fn instance_tile(
    ui: &mut egui::Ui,
    size: f32,
    instance: Option<&Instance>,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    if let Some(path) = instance.and_then(|item| item.icon_path.as_ref()) {
        let texture_size = size.round().max(1.0) as u32;
        let id = egui::Id::unique(("instance-icon", path, texture_size));
        let cached = ui
            .ctx()
            .data_mut(|data| data.get_temp::<Option<egui::TextureHandle>>(id));
        let texture = match cached {
            Some(entry) => entry,
            None => {
                let loaded = (|| {
                    let bytes = std::fs::read(path).ok()?;
                    let decoded = image::load_from_memory(&bytes).ok()?.to_rgba8();
                    let side = decoded.width().min(decoded.height());
                    if side == 0 {
                        return None;
                    }

                    let crop_x = (decoded.width() - side) / 2;
                    let crop_y = (decoded.height() - side) / 2;
                    let square =
                        image::imageops::crop_imm(&decoded, crop_x, crop_y, side, side).to_image();
                    let mut icon = image::imageops::resize(
                        &square,
                        texture_size,
                        texture_size,
                        image::imageops::FilterType::Triangle,
                    );
                    round_image_corners(&mut icon);

                    let image_size = [icon.width() as usize, icon.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(image_size, icon.as_raw());
                    Some(ui.ctx().load_texture(
                        format!("instance-icon:{}:{texture_size}", path.display()),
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
            ui.painter().image(
                texture.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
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
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(10), theme::SURFACE_HI);
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(10),
        egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.45)),
        egui::StrokeKind::Inside,
    );
    let loader = instance
        .map(|item| item.loader.kind())
        .unwrap_or(LoaderKind::Vanilla);
    crate::loader_icons::paint_default_instance_icon(ui.painter(), rect, loader);
    response
}

fn mod_project_icon(ui: &mut egui::Ui, file: &InstanceFile, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    let texture = file.icon_path.as_ref().and_then(|path| {
        let cache_key = path.to_string_lossy().to_string();
        let id = egui::Id::unique(("installed-mod-icon", cache_key.as_str()));
        let cached = ui
            .ctx()
            .data_mut(|data| data.get_temp::<Option<egui::TextureHandle>>(id));
        match cached {
            Some(entry) => entry,
            None => {
                let loaded = (|| {
                    let bytes = std::fs::read(path).ok()?;
                    let decoded = image::load_from_memory(&bytes).ok()?.to_rgba8();
                    let side = decoded.width().min(decoded.height());
                    if side == 0 {
                        return None;
                    }
                    let crop_x = (decoded.width() - side) / 2;
                    let crop_y = (decoded.height() - side) / 2;
                    let square =
                        image::imageops::crop_imm(&decoded, crop_x, crop_y, side, side).to_image();
                    let mut icon = image::imageops::resize(
                        &square,
                        96,
                        96,
                        image::imageops::FilterType::Triangle,
                    );
                    round_image_corners(&mut icon);
                    let color = egui::ColorImage::from_rgba_unmultiplied(
                        [icon.width() as usize, icon.height() as usize],
                        icon.as_raw(),
                    );
                    Some(ui.ctx().load_texture(
                        format!("installed-mod-icon:{cache_key}"),
                        color,
                        egui::TextureOptions::LINEAR,
                    ))
                })();
                ui.ctx()
                    .data_mut(|data| data.insert_temp(id, loaded.clone()));
                loaded
            }
        }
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
            egui::CornerRadius::same(8),
            egui::Stroke::new(1.0, theme::SURFACE_HI),
            egui::StrokeKind::Inside,
        );
    } else {
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::same(8), theme::SURFACE_HI);
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(8),
            egui::Stroke::new(1.0, theme::TEXT_MUTED.gamma_multiply(0.45)),
            egui::StrokeKind::Inside,
        );
        let center = rect.center();
        let half = size * 0.22;
        let top = egui::pos2(center.x, center.y - half * 1.15);
        let left = egui::pos2(center.x - half, center.y - half * 0.55);
        let right = egui::pos2(center.x + half, center.y - half * 0.55);
        let middle = egui::pos2(center.x, center.y + half * 0.08);
        let bottom_left = egui::pos2(center.x - half, center.y + half * 0.7);
        let bottom_right = egui::pos2(center.x + half, center.y + half * 0.7);
        let bottom = egui::pos2(center.x, center.y + half * 1.2);
        let stroke = egui::Stroke::new(1.6, theme::TEXT_MUTED);
        for (start, end) in [
            (top, left),
            (top, right),
            (left, middle),
            (right, middle),
            (left, bottom_left),
            (right, bottom_right),
            (middle, bottom),
            (bottom_left, bottom),
            (bottom_right, bottom),
        ] {
            ui.painter().line_segment([start, end], stroke);
        }
    }

    if installed_file_has_page(file) {
        response
            .clone()
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(crate::i18n::tr("instances.open_project_details"));
    }
    response
}

fn installed_file_has_page(file: &InstanceFile) -> bool {
    file.project_url.is_some() || (file.provider.is_some() && file.project_id.is_some())
}

fn game_content_column_widths(available: f32) -> (f32, f32, f32) {
    // The leading area contains the selection checkbox and mod icon. Actions
    // are anchored to the far-right edge; any remaining width stays between
    // Version and Actions instead of pulling the controls toward the left.
    const LEADING_WIDTH: f32 = 108.0;
    const ACTIONS_WIDTH: f32 = 152.0;
    const COLUMN_GAP: f32 = 16.0;

    let flexible = (available - LEADING_WIDTH - ACTIONS_WIDTH - COLUMN_GAP * 2.0).max(0.0);
    let name_width = flexible * 0.52;
    let version_width = (flexible * 0.36).min(360.0);
    let actions_width = ACTIONS_WIDTH.min(available.max(0.0));
    (name_width, version_width, actions_width)
}

fn game_content_column_rects(row_rect: egui::Rect) -> (egui::Rect, egui::Rect, egui::Rect) {
    const LEADING_WIDTH: f32 = 108.0;
    const COLUMN_GAP: f32 = 16.0;

    let (name_width, version_width, actions_width) = game_content_column_widths(row_rect.width());
    let name_left = row_rect.left() + LEADING_WIDTH;
    let version_left = name_left + name_width + COLUMN_GAP;
    let actions_left = row_rect.right() - actions_width;

    let name = egui::Rect::from_min_size(
        egui::pos2(name_left, row_rect.top()),
        egui::vec2(name_width.max(0.0), row_rect.height()),
    );
    let version = egui::Rect::from_min_size(
        egui::pos2(version_left, row_rect.top()),
        egui::vec2(version_width.max(0.0), row_rect.height()),
    );
    let actions = egui::Rect::from_min_size(
        egui::pos2(actions_left, row_rect.top()),
        egui::vec2(actions_width.max(0.0), row_rect.height()),
    );
    (name, version, actions)
}

fn handle_installed_project_link(
    response: egui::Response,
    ctx: &egui::Context,
    state: &mut State,
    core: &Core,
    file: &InstanceFile,
) {
    if !installed_file_has_page(file) {
        return;
    }
    let clicked = response.clicked();
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(crate::i18n::tr("instances.open_project_details"));
    if clicked
        && !content::open_installed_project_page(state, core, file)
        && let Some(url) = file.project_url.as_deref()
    {
        open_project_page(ctx, url);
    }
}

fn open_project_page(ctx: &egui::Context, url: &str) {
    ctx.open_url(egui::OpenUrl::new_tab(url.to_owned()));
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
    let t = theme::anim_bool(ui.ctx(), response.id, enabled, 0.14);
    let off = theme::SURFACE_HI;
    let on = theme::accent();
    let fill = egui::Color32::from_rgb(
        (off.r() as f32 + (on.r() as f32 - off.r() as f32) * t) as u8,
        (off.g() as f32 + (on.g() as f32 - off.g() as f32) * t) as u8,
        (off.b() as f32 + (on.b() as f32 - off.b() as f32) * t) as u8,
    );

    let fill = if response.hovered() {
        theme::darken(fill, 0.88)
    } else {
        fill
    };
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(12), fill);
    let knob_x = rect.left() + 12.0 + (rect.width() - 24.0) * t;
    ui.painter().circle_filled(
        egui::pos2(knob_x, rect.center().y),
        9.0,
        egui::Color32::WHITE,
    );

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn toggle_bulk_icon_button(ui: &mut egui::Ui, will_enable: bool, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::click());
    let hover_t = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.12,
    );
    let tone = if will_enable {
        theme::accent()
    } else {
        theme::WARNING
    };
    let bg = egui::Color32::from_rgba_unmultiplied(
        tone.r(),
        tone.g(),
        tone.b(),
        (18.0 + 36.0 * hover_t) as u8,
    );
    let border = if response.hovered() {
        tone.gamma_multiply(0.8)
    } else {
        theme::SURFACE_HI
    };
    let icon_color = if response.hovered() || will_enable {
        tone
    } else {
        theme::TEXT_MUTED
    };
    let p = ui.painter();
    p.circle_filled(rect.center(), 17.0, bg);
    p.circle_stroke(rect.center(), 16.5, egui::Stroke::new(1.0, border));

    // Power-symbol glyph (crisp open circle + top vertical bar)
    let c = rect.center() + egui::vec2(0.0, 0.8);
    let stroke = egui::Stroke::new(1.7, icon_color);
    let radius = 6.2;
    let steps = 16;
    let start_angle = -std::f32::consts::FRAC_PI_2 + 0.65;
    let end_angle = start_angle + std::f32::consts::TAU - 1.3;
    let pts: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let a = start_angle + (end_angle - start_angle) * t;
            egui::pos2(c.x + radius * a.cos(), c.y + radius * a.sin())
        })
        .collect();
    p.add(egui::Shape::line(pts, stroke));
    p.line_segment(
        [
            egui::pos2(c.x, c.y - radius - 1.8),
            egui::pos2(c.x, c.y - 1.0),
        ],
        stroke,
    );

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn trash_icon_button(ui: &mut egui::Ui, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::click());
    let hover_t = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.12,
    );
    let bg = egui::Color32::from_rgba_unmultiplied(
        theme::ERROR.r(),
        theme::ERROR.g(),
        theme::ERROR.b(),
        (16.0 + 36.0 * hover_t) as u8,
    );
    let border = if response.hovered() {
        theme::ERROR.gamma_multiply(0.75)
    } else {
        theme::SURFACE_HI
    };
    let icon_color = if response.hovered() {
        theme::ERROR
    } else {
        theme::TEXT_MUTED
    };
    let p = ui.painter();
    p.circle_filled(rect.center(), 17.0, bg);
    p.circle_stroke(rect.center(), 16.5, egui::Stroke::new(1.0, border));

    let c = rect.center();
    let stroke = egui::Stroke::new(1.5, icon_color);
    // Lid + handle
    p.line_segment(
        [
            egui::pos2(c.x - 6.5, c.y - 4.0),
            egui::pos2(c.x + 6.5, c.y - 4.0),
        ],
        stroke,
    );
    p.line_segment(
        [
            egui::pos2(c.x - 2.5, c.y - 6.5),
            egui::pos2(c.x + 2.5, c.y - 6.5),
        ],
        stroke,
    );
    p.line_segment(
        [
            egui::pos2(c.x - 2.5, c.y - 6.5),
            egui::pos2(c.x - 2.5, c.y - 4.0),
        ],
        stroke,
    );
    p.line_segment(
        [
            egui::pos2(c.x + 2.5, c.y - 6.5),
            egui::pos2(c.x + 2.5, c.y - 4.0),
        ],
        stroke,
    );
    // Bin body
    let body = egui::Rect::from_min_max(
        egui::pos2(c.x - 5.0, c.y - 2.5),
        egui::pos2(c.x + 5.0, c.y + 6.5),
    );
    p.rect_stroke(
        body,
        egui::CornerRadius::same(1),
        stroke,
        egui::StrokeKind::Inside,
    );
    // Vertical ribs inside bin
    p.line_segment(
        [
            egui::pos2(c.x - 1.8, c.y - 0.5),
            egui::pos2(c.x - 1.8, c.y + 4.5),
        ],
        stroke,
    );
    p.line_segment(
        [
            egui::pos2(c.x + 1.8, c.y - 0.5),
            egui::pos2(c.x + 1.8, c.y + 4.5),
        ],
        stroke,
    );

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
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
        Loader::Horizon => format!("Minecraft {} | Horizon (Rust)", instance.version),
    }
}

/// Tile subtitles show the loader's own version; vanilla has no separate loader version.
fn tile_description(instance: &Instance) -> String {
    match &instance.loader {
        Loader::Vanilla => format!("Minecraft {}", instance.version),
        Loader::Fabric { version } => format!("Fabric {version}"),
        Loader::Forge { version } => format!("Forge {version}"),
        Loader::NeoForge { version } => format!("NeoForge {version}"),
        Loader::Horizon => "Horizon (Rust)".into(),
    }
}

fn playtime_label(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;

    if hours == 0 {
        crate::i18n::tr("instances.playtime_minutes").replace("{minutes}", &minutes.to_string())
    } else {
        crate::i18n::tr("instances.playtime_hours_minutes")
            .replace("{hours}", &hours.to_string())
            .replace("{minutes}", &format!("{minutes:02}"))
    }
}

fn begin_share(state: &mut State, core: &Core, instance: &Instance) {
    let author = match &state.account {
        Account::SignedIn { name, .. } | Account::Offline { name, .. } => name.clone(),
        _ => crate::i18n::tr("instances.default_author"),
    };
    state.share_flow = Some(ShareFlow {
        instance_id: instance.id.clone(),
        name: instance.name.clone(),
        description: String::new(),
        author,
        tree: Vec::new(),
        tree_loading: true,
        tree_error: None,
        current_dir: String::new(),
        selected: std::collections::HashSet::new(),
        busy: false,
        request_id: 0,
        error: None,
        version: "1.0.0".to_owned(),
        version_type: "release".to_owned(),
        update_pack_id: None,
    });
    core.send(Command::LoadInstanceTree {
        instance: instance.id.clone(),
    });
}

fn instance_menu(
    ui: &mut egui::Ui,
    instance: &Instance,
    idle: bool,
    running: bool,
    include_logs: bool,
    height: f32,
) -> Option<Action> {
    let mut action = None;

    // Exact-size borderless overflow trigger with vector dots so it matches the Play button height.
    let response = ui.add(
        theme::soft("")
            .min_size(egui::vec2(48.0, height))
            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
    );
    let center = response.rect.center();
    let dot_color = ui.visuals().text_color();
    let dot_step = if height >= 44.0 { 6.0 } else { 5.0 };
    let dot_radius = if height >= 44.0 { 2.1 } else { 1.8 };
    for offset in [-dot_step, 0.0, dot_step] {
        ui.painter().circle_filled(
            egui::pos2(center.x, center.y + offset),
            dot_radius,
            dot_color,
        );
    }
    egui::Popup::menu(&response).show(|ui| {
        let menu_width = 200.0;
        ui.set_min_width(menu_width);
        ui.set_max_width(menu_width);
        let item = |label: String| {
            theme::neutral(label)
                .truncate()
                .min_size(egui::vec2(menu_width, 30.0))
        };
        if ui.add(item(crate::i18n::tr("home.open_folder"))).clicked() {
            action = Some(Action::OpenFolder(instance.id.clone()));
            ui.close();
        }
        if ui.add(item(crate::i18n::tr("home.edit"))).clicked() {
            action = Some(Action::Edit(instance.clone()));
            ui.close();
        }
        if ui
            .add_enabled(idle, item(crate::i18n::tr("home.repair")))
            .clicked()
        {
            action = Some(Action::Repair(instance.id.clone()));
            ui.close();
        }
        if include_logs && ui.add(item(crate::i18n::tr("home.logs"))).clicked() {
            action = Some(Action::Logs(instance.id.clone()));
            ui.close();
        }
        if instance.loader.kind() != LoaderKind::Horizon
            && ui
                .add_enabled(idle, item(crate::i18n::tr("instances.share")))
                .clicked()
        {
            action = Some(Action::Share(instance.clone()));
            ui.close();
        }
        if ui
            .add_enabled(!running, item(crate::i18n::tr("home.copy")))
            .clicked()
        {
            action = Some(Action::Copy(instance.id.clone()));
            ui.close();
        }
        if ui
            .add_enabled(
                !running,
                theme::danger_soft(
                    RichText::new(crate::i18n::tr("home.delete")).color(theme::ERROR),
                )
                .truncate()
                .min_size(egui::vec2(menu_width, 30.0)),
            )
            .clicked()
        {
            action = Some(Action::AskDelete(instance.id.clone()));
            ui.close();
        }
    });

    action
}

/// Compact Home row: open the instance by clicking its icon or description.
fn card(ui: &mut egui::Ui, state: &State, instance: &Instance) -> Option<Action> {
    let mut action = None;
    let running = state.running.as_deref() == Some(instance.id.as_str());
    let idle = !state.busy() && state.running.is_none();
    let selected = state.screen == crate::state::Screen::InstanceDetails
        && state.selected_instance.as_deref() == Some(instance.id.as_str());

    let mut frame = egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::symmetric(12, 10))
        .corner_radius(egui::CornerRadius::same(12));
    frame.fill = theme::SURFACE;
    // Keep the stroke width constant so selecting an instance never changes
    // the card geometry or shifts its contents.
    frame.stroke = egui::Stroke::new(
        1.0,
        if selected {
            theme::accent().gamma_multiply(0.7)
        } else {
            theme::SURFACE_HI
        },
    );

    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let row_width = ui.available_width();
        let action_width = 86.0 + 8.0 + 48.0;
        let info_width = (row_width - 52.0 - 12.0 - 12.0 - action_width).max(90.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let icon_response = instance_tile(ui, 52.0, Some(instance));
            if icon_response.clicked() {
                action = Some(Action::OpenDetails(instance.id.clone()));
            }

            let info = ui.allocate_ui_with_layout(
                egui::vec2(info_width, 52.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.add_space(1.0);
                    ui::wrap_elided_label(ui, &instance.name, 16.0, true, None, info_width, 2);
                    ui::truncated_label(
                        ui,
                        &description(instance),
                        12.5,
                        false,
                        Some(theme::TEXT_MUTED),
                        info_width,
                    );
                    ui::truncated_label(
                        ui,
                        &playtime_label(instance.playtime_seconds),
                        11.5,
                        false,
                        Some(theme::TEXT_MUTED),
                        info_width,
                    );
                },
            );
            let info_response = ui.interact(
                info.response.rect,
                ui.scope_id()
                    .with(("open-instance-home", instance.id.as_str())),
                egui::Sense::click(),
            );
            if info_response.clicked() {
                action = Some(Action::OpenDetails(instance.id.clone()));
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if let Some(next) = instance_menu(ui, instance, idle, running, false, 40.0) {
                    action = Some(next);
                }

                if running {
                    let stop_label = crate::i18n::tr("home.stop");
                    let stop = ui.add(
                        theme::danger(
                            RichText::new(stop_label)
                                .strong()
                                .size(13.5)
                                .color(egui::Color32::WHITE),
                        )
                        .corner_radius(egui::CornerRadius::same(8))
                        .min_size(egui::vec2(86.0, 40.0)),
                    );
                    if stop.clicked() {
                        action = Some(Action::Stop);
                    }
                } else {
                    let play = ui.add_enabled(
                        idle,
                        theme::primary_with_opacity(&crate::i18n::tr("home.play"), 1.0)
                            .min_size(egui::vec2(86.0, 40.0)),
                    );
                    if play.clicked() {
                        action = Some(Action::Play(instance.id.clone()));
                    }
                }
            });
        });
    });

    action
}

/// Compact square card used by the Home tile layout.
fn tile_card(ui: &mut egui::Ui, state: &State, instance: &Instance) -> Option<Action> {
    let running = state.running.as_deref() == Some(instance.id.as_str());
    let idle = !state.busy() && state.running.is_none();
    let _ = &state.account;
    let mut action = None;
    let mut icon_rect = None;
    let mut icon_hovered = false;

    let mut frame = egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(8))
        .corner_radius(egui::CornerRadius::same(12));
    frame.fill = theme::SURFACE;
    frame.stroke = egui::Stroke::new(1.0, theme::SURFACE_HI);

    let tile = frame.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.set_width(150.0);
        ui.set_min_height(236.0);

        let icon = instance_tile(ui, 150.0, Some(instance));
        icon_rect = Some(icon.rect);
        icon_hovered = icon.hovered();
        if icon.clicked() {
            action = Some(Action::OpenDetails(instance.id.clone()));
        }

        ui.add_space(6.0);
        ui::wrap_elided_label(ui, &instance.name, 15.0, true, None, 150.0, 2);
        ui::truncated_label(
            ui,
            &tile_description(instance),
            12.5,
            false,
            Some(theme::TEXT_MUTED),
            150.0,
        );
    });

    // The whole tile opens its details on left click. The small Play affordance
    // is layered over the icon and takes priority over the tile's click target.
    let response = tile.response.interact(egui::Sense::click());
    let play_rect = icon_rect.map(|rect| {
        let center = egui::pos2(rect.right() - 18.0, rect.bottom() - 18.0);
        egui::Rect::from_center_size(center, egui::vec2(34.0, 34.0))
    });
    let play_response = play_rect.map(|rect| {
        ui.interact(
            rect,
            ui.scope_id().with(("tile-play", instance.id.as_str())),
            egui::Sense::click(),
        )
    });
    let play_hovered = play_response
        .as_ref()
        .is_some_and(|response| response.hovered());
    let tile_hovered = response.hovered() || icon_hovered || play_hovered;

    if tile_hovered {
        if let (Some(rect), Some(play_response)) = (play_rect, play_response.as_ref()) {
            let center = rect.center();
            let fill = if running {
                theme::ERROR
            } else if idle {
                theme::accent()
            } else {
                theme::SURFACE_HI
            };
            ui.painter().circle_filled(center, 16.5, fill);
            ui.painter().circle_stroke(
                center,
                16.5,
                egui::Stroke::new(1.2, egui::Color32::WHITE.gamma_multiply(0.8)),
            );
            if running {
                let sq = egui::Rect::from_center_size(center, egui::vec2(11.0, 11.0));
                ui.painter()
                    .rect_filled(sq, egui::CornerRadius::same(2), egui::Color32::WHITE);
                if play_response.clicked() {
                    action = Some(Action::Stop);
                }
            } else {
                let triangle = vec![
                    egui::pos2(center.x - 4.0, center.y - 7.0),
                    egui::pos2(center.x + 7.0, center.y),
                    egui::pos2(center.x - 4.0, center.y + 7.0),
                ];
                ui.painter().add(egui::Shape::convex_polygon(
                    triangle,
                    egui::Color32::WHITE,
                    egui::Stroke::NONE,
                ));
                if play_response.clicked() && idle {
                    action = Some(Action::Play(instance.id.clone()));
                }
            }
        }
    }

    if response.clicked()
        && !play_response
            .as_ref()
            .is_some_and(|play_response| play_response.clicked())
    {
        action = Some(Action::OpenDetails(instance.id.clone()));
    }

    response.context_menu(|ui| {
        let menu_width = 200.0;
        ui.set_min_width(menu_width);
        ui.set_max_width(menu_width);
        let item = |label: &str| {
            theme::neutral(label)
                .truncate()
                .min_size(egui::vec2(menu_width, 30.0))
        };
        if running {
            if ui
                .add(
                    theme::danger_soft(
                        RichText::new(crate::i18n::tr("home.stop")).color(theme::ERROR),
                    )
                    .truncate()
                    .min_size(egui::vec2(menu_width, 30.0)),
                )
                .clicked()
            {
                action = Some(Action::Stop);
                ui.close();
            }
        } else if ui
            .add_enabled(idle, item(&crate::i18n::tr("home.play")))
            .clicked()
        {
            action = Some(Action::Play(instance.id.clone()));
            ui.close();
        }
        if ui
            .add(item(&crate::i18n::tr("instances.open_details")))
            .clicked()
        {
            action = Some(Action::OpenDetails(instance.id.clone()));
            ui.close();
        }
        if ui.add(item(&crate::i18n::tr("home.open_folder"))).clicked() {
            action = Some(Action::OpenFolder(instance.id.clone()));
            ui.close();
        }
        if ui.add(item(&crate::i18n::tr("home.edit"))).clicked() {
            action = Some(Action::Edit(instance.clone()));
            ui.close();
        }
        if ui
            .add_enabled(idle, item(&crate::i18n::tr("home.repair")))
            .clicked()
        {
            action = Some(Action::Repair(instance.id.clone()));
            ui.close();
        }
        if instance.loader.kind() != LoaderKind::Horizon
            && ui
                .add_enabled(idle, item(&crate::i18n::tr("instances.share")))
                .clicked()
        {
            action = Some(Action::Share(instance.clone()));
            ui.close();
        }
        if ui
            .add_enabled(!running, item(&crate::i18n::tr("home.copy")))
            .clicked()
        {
            action = Some(Action::Copy(instance.id.clone()));
            ui.close();
        }
        if ui
            .add_enabled(
                !running,
                theme::danger_soft(
                    RichText::new(crate::i18n::tr("home.delete")).color(theme::ERROR),
                )
                .truncate()
                .min_size(egui::vec2(menu_width, 30.0)),
            )
            .clicked()
        {
            action = Some(Action::AskDelete(instance.id.clone()));
            ui.close();
        }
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

fn season_card(ui: &mut egui::Ui, state: &State, manifest: &SeasonManifest) -> Option<Action> {
    let season = &manifest.season;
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
        RichText::new(crate::i18n::tr("home.season_badge"))
            .small()
            .strong()
            .color(theme::accent()),
    );
    ui.add_space(4.0);

    if installing {
        egui::Frame::group(ui.style())
            .inner_margin(egui::Margin::same(16))
            .show(ui, |ui| {
                if let Some(job) = &state.job {
                    let row_width = ui.available_width();
                    let cancel_width = 86.0;
                    let text_width = (row_width - 26.0 - 12.0 - cancel_width - 12.0).max(120.0);
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.allocate_ui_with_layout(
                            egui::vec2(text_width, 0.0),
                            Layout::top_down(Align::Min),
                            |text| {
                                ui::wrap_elided_label(
                                    text,
                                    &season.name,
                                    19.0,
                                    true,
                                    None,
                                    text_width,
                                    2,
                                );
                                ui::wrap_elided_label(
                                    text,
                                    job.stage,
                                    13.0,
                                    false,
                                    Some(theme::TEXT_MUTED),
                                    text_width,
                                    2,
                                );
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(theme::neutral(crate::i18n::tr("home.cancel")))
                                .clicked()
                            {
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
                let update_text = crate::i18n::tr("instances.season_update_available")
                    .replace("{revision}", &season.revision.to_string());
                let text_width = (ui.available_width() - 190.0).max(120.0);
                ui::truncated_label(
                    ui,
                    &update_text,
                    14.0,
                    false,
                    Some(theme::WARNING),
                    text_width,
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !state.busy() && state.running.is_none(),
                            theme::primary_with_opacity(
                                &crate::i18n::tr("instances.update_season"),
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

    if state.settings.home_instance_view == "tiles" {
        egui::Frame::new()
            .fill(theme::SURFACE)
            .stroke(egui::Stroke::new(1.5, theme::accent()))
            .inner_margin(egui::Margin::same(16))
            .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
            .show(ui, |ui| {
                ui.set_min_width(220.0);
                ui.set_max_width(240.0);
                ui.vertical(|col| {
                    col.spacing_mut().item_spacing.y = 6.0;
                    let col_width = col.available_width().max(120.0);
                    ui::wrap_elided_label(
                        col,
                        &season.name,
                        16.0,
                        true,
                        Some(egui::Color32::WHITE),
                        col_width,
                        2,
                    );
                    ui::wrap_elided_label(
                        col,
                        &season_description(manifest),
                        12.0,
                        false,
                        Some(theme::TEXT_MUTED),
                        col_width,
                        2,
                    );
                    if !season.description.is_empty() {
                        ui::wrap_elided_label(
                            col,
                            &season.description,
                            11.5,
                            false,
                            Some(theme::TEXT_MUTED),
                            col_width,
                            2,
                        );
                    }
                    col.add_space(6.0);
                    if col
                        .add_enabled(
                            !state.busy(),
                            theme::primary_with_opacity(
                                &crate::i18n::tr("home.install_season"),
                                1.0,
                            )
                            .min_size(egui::vec2(col_width, 34.0)),
                        )
                        .clicked()
                    {
                        action = Some(Action::InstallSeason(manifest.clone()));
                    }
                });
            });
        return action;
    }

    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
        .inner_margin(egui::Margin::same(16))
        .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
        .show(ui, |ui| {
            let row_width = ui.available_width();
            let button_width = 176.0;
            let text_width = (row_width - button_width - 12.0).max(160.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(text_width, 0.0),
                    Layout::top_down(Align::Min),
                    |text| {
                        text.spacing_mut().item_spacing.y = 4.0;
                        ui::wrap_elided_label(text, &season.name, 19.0, true, None, text_width, 2);
                        ui::wrap_elided_label(
                            text,
                            &season_description(manifest),
                            13.0,
                            false,
                            Some(theme::TEXT_MUTED),
                            text_width,
                            1,
                        );
                        if !season.description.is_empty() {
                            text.add_space(1.0);
                            ui::wrap_elided_label(
                                text,
                                &season.description,
                                13.5,
                                false,
                                None,
                                text_width,
                                3,
                            );
                        }
                    },
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !state.busy(),
                            theme::primary_with_opacity(
                                &crate::i18n::tr("home.install_season"),
                                1.0,
                            )
                            .min_size(egui::vec2(button_width, 36.0)),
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

    // Keep the layout choice in settings so it survives launcher restarts.
    let mut home_view = if state.settings.home_instance_view == "tiles" {
        "tiles".to_owned()
    } else {
        "list".to_owned()
    };

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if view_mode_icon_button(
            ui,
            home_view == "list",
            false,
            &crate::i18n::tr("instances.view_list"),
        )
        .clicked()
        {
            home_view = "list".to_owned();
        }
        if view_mode_icon_button(
            ui,
            home_view == "tiles",
            true,
            &crate::i18n::tr("instances.view_tiles"),
        )
        .clicked()
        {
            home_view = "tiles".to_owned();
        }
        ui.add_space(4.0);
        let search_active = state.home_search_open || !state.home_search.trim().is_empty();
        if search_icon_button(ui, search_active, &crate::i18n::tr("import.search_label")).clicked()
        {
            state.home_search_open = !state.home_search_open;
            if !state.home_search_open {
                state.home_search.clear();
            }
        }
        let search_t = theme::anim_bool(
            ui.ctx(),
            egui::Id::unique("home-search-expand"),
            state.home_search_open,
            0.18,
        );
        if search_t > 0.02 {
            let search_w = 230.0 * search_t;
            ui.add_sized(
                [search_w, 34.0],
                egui::TextEdit::singleline(&mut state.home_search)
                    .align(egui::Align2::LEFT_CENTER)
                    .margin(egui::vec2(10.0, 7.0))
                    .hint_text(crate::i18n::tr("home.search_hint")),
            );
            if !state.home_search.is_empty() && search_t > 0.85 {
                if ui
                    .add_sized(
                        [28.0, 34.0],
                        theme::soft("×")
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
                    )
                    .on_hover_text(crate::i18n::tr("instances.clear"))
                    .clicked()
                {
                    state.home_search.clear();
                }
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(theme::primary_with_opacity(
                    &crate::i18n::tr("home.new_instance"),
                    1.0,
                ))
                .clicked()
            {
                action = Some(Action::Edit(Instance::default()));
            }
        });
    });

    if home_view != state.settings.home_instance_view {
        state.settings.home_instance_view = home_view.clone();
        core.send(Command::SaveSettings(state.settings.clone()));
    }

    #[cfg(feature = "test-launch")]
    ui.horizontal(|ui| {
        ui.label(crate::i18n::tr("instances.test_nickname"));
        ui.add(
            egui::TextEdit::singleline(&mut state.nickname)
                .align(egui::Align2::LEFT_CENTER)
                .char_limit(16)
                .desired_width(150.0),
        );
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
            ui.label(crate::i18n::tr("instances.loading_season"));
        });
    } else if let Some(error) = &state.season_error {
        ui.add_space(8.0);
        ui.colored_label(theme::WARNING, error);
    }

    let season_id = state
        .season_manifest
        .as_ref()
        .map(|manifest| manifest.season.id.as_str());
    let query = state.home_search.trim().to_lowercase();
    let own_instances: Vec<&Instance> = state
        .instances
        .iter()
        .filter(|instance| {
            instance
                .season
                .as_ref()
                .is_none_or(|metadata| Some(metadata.id.as_str()) != season_id)
        })
        .filter(|instance| {
            if query.is_empty() {
                return true;
            }
            instance.name.to_lowercase().contains(&query)
                || instance.version.to_lowercase().contains(&query)
                || description(instance).to_lowercase().contains(&query)
        })
        .collect();

    if own_instances.is_empty() {
        if !query.is_empty() {
            ui.add_space(24.0);
            ui.vertical_centered(|empty| {
                empty.label(RichText::new(crate::i18n::tr("instances.no_search_results")).weak());
            });
        } else if state.season_manifest.is_some() {
            ui.add_space(16.0);
            ui.heading(crate::i18n::tr("home.your_instances"));
            ui.label(RichText::new(crate::i18n::tr("home.empty_personal")).weak());
            if ui.button(crate::i18n::tr("nav.new_instance")).clicked() {
                action = Some(Action::Edit(Instance::default()));
            }
        } else if state.instances.is_empty() {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_height(160.0);
                ui.vertical_centered(|ui| {
                    ui.add_space(24.0);
                    instance_tile(ui, 64.0, None);
                    ui.heading(crate::i18n::tr("instances.first_instance_title"));
                    ui.label(crate::i18n::tr("instances.first_instance_body"));
                    if ui
                        .add(theme::primary_with_opacity(
                            &crate::i18n::tr("nav.new_instance"),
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
        ui.heading(crate::i18n::tr("home.your_instances"));

        if home_view == "tiles" {
            ui.add_space(6.0);
            const TILE_W: f32 = 168.0;
            const TILE_H: f32 = 252.0;
            const GAP: f32 = 12.0;
            let avail_w = ui.available_width().max(TILE_W);
            let cols = ((avail_w + GAP) / (TILE_W + GAP)).floor().max(1.0) as usize;
            egui::ScrollArea::vertical()
                .id_salt("home-instances-tiles-scroll")
                .auto_shrink([false, false])
                .show(ui, |scroll| {
                    for chunk in own_instances.chunks(cols) {
                        scroll.horizontal(|row| {
                            row.spacing_mut().item_spacing.x = GAP;
                            for instance in chunk {
                                row.push_id(&instance.id, |ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(TILE_W, TILE_H),
                                        Layout::top_down(Align::Min),
                                        |tile_ui| {
                                            if let Some(next) = tile_card(tile_ui, state, instance)
                                            {
                                                action = Some(next);
                                            }
                                        },
                                    );
                                });
                            }
                        });
                        scroll.add_space(GAP);
                    }
                });
        } else {
            let cols = if ui.available_width() > 700.0 { 2 } else { 1 };
            if cols == 2 {
                ui.columns(2, |columns| {
                    for (index, instance) in own_instances.iter().enumerate() {
                        let column = index % 2;
                        columns[column].push_id(&instance.id, |ui| {
                            // An outer transparent margin separates adjacent cards
                            // horizontally and vertically without changing card contents.
                            egui::Frame::NONE
                                .inner_margin(egui::Margin::symmetric(6, 6))
                                .show(ui, |card_ui| {
                                    if let Some(next) = card(card_ui, state, instance) {
                                        action = Some(next);
                                    }
                                });
                        });
                    }
                });
            } else {
                for instance in own_instances {
                    ui.push_id(&instance.id, |ui| {
                        egui::Frame::NONE
                            .inner_margin(egui::Margin::symmetric(6, 6))
                            .show(ui, |card_ui| {
                                if let Some(next) = card(card_ui, state, instance) {
                                    action = Some(next);
                                }
                            });
                    });
                }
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
        }
        Some(Action::Play(id)) => {
            if !state.account.is_signed_in() {
                state.push_notice(crate::state::Notice::error(crate::i18n::tr(
                    "instances.sign_in_to_play",
                )));
                if !state.settings_open {
                    state.settings_snapshot = Some(state.settings.clone());
                }
                state.settings_tab = crate::state::SettingsTab::General;
                state.settings_open = true;
            } else {
                core.send(Command::Play(id));
            }
        }
        Some(Action::Stop) => core.send(Command::StopGame),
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
        Some(Action::Copy(id)) => core.send(Command::CopyInstance(id)),
        Some(Action::Share(instance)) => begin_share(state, core, &instance),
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

fn paint_prism_instance_icon(ui: &egui::Ui, rect: egui::Rect, instance: &Instance) {
    let texture_size = rect.width().round().max(1.0) as u32;
    if let Some(path) = instance.icon_path.as_ref() {
        let id = egui::Id::unique(("instance-icon", path, texture_size));
        let cached = ui
            .ctx()
            .data_mut(|data| data.get_temp::<Option<egui::TextureHandle>>(id));
        let texture = match cached {
            Some(entry) => entry,
            None => {
                let loaded = (|| {
                    let bytes = std::fs::read(path).ok()?;
                    let decoded = image::load_from_memory(&bytes).ok()?.to_rgba8();
                    let side = decoded.width().min(decoded.height());
                    if side == 0 {
                        return None;
                    }
                    let crop_x = (decoded.width() - side) / 2;
                    let crop_y = (decoded.height() - side) / 2;
                    let square =
                        image::imageops::crop_imm(&decoded, crop_x, crop_y, side, side).to_image();
                    let mut icon = image::imageops::resize(
                        &square,
                        texture_size,
                        texture_size,
                        image::imageops::FilterType::Triangle,
                    );
                    round_image_corners(&mut icon);
                    let image_size = [icon.width() as usize, icon.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(image_size, icon.as_raw());
                    Some(ui.ctx().load_texture(
                        format!("instance-icon:{}:{texture_size}", path.display()),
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
            ui.painter().image(
                texture.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
            ui.painter().rect_stroke(
                rect,
                egui::CornerRadius::same(10),
                egui::Stroke::new(1.0, theme::SURFACE_HI),
                egui::StrokeKind::Inside,
            );
            return;
        }
    }
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(10), theme::SURFACE_HI);
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(10),
        egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.45)),
        egui::StrokeKind::Inside,
    );
    crate::loader_icons::paint_default_instance_icon(ui.painter(), rect, instance.loader.kind());
}

fn draw_prism_instance_tile(
    ui: &mut egui::Ui,
    instance: &Instance,
    selected: bool,
    tile_width: f32,
) -> egui::Response {
    const ICON_SIZE: f32 = 88.0;
    const TILE_HEIGHT: f32 = 154.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(tile_width, TILE_HEIGHT), egui::Sense::click());
    let fill = if selected {
        theme::accent().gamma_multiply(0.16)
    } else if response.hovered() {
        theme::SURFACE_HI
    } else {
        theme::SURFACE
    };
    let rounding = egui::CornerRadius::same(12);
    ui.painter().rect_filled(rect, rounding, fill);
    ui.painter().rect_stroke(
        rect,
        rounding,
        egui::Stroke::new(
            1.0,
            if selected {
                theme::accent().gamma_multiply(0.65)
            } else {
                theme::SURFACE_HI
            },
        ),
        egui::StrokeKind::Inside,
    );

    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + 12.0 + ICON_SIZE * 0.5),
        egui::vec2(ICON_SIZE, ICON_SIZE),
    );
    paint_prism_instance_icon(ui, icon_rect, instance);

    let name_top = icon_rect.bottom() + 8.0;
    let text_width = (tile_width - 12.0).max(60.0);
    let text_color = if selected {
        egui::Color32::from_rgb(255, 246, 232)
    } else {
        egui::Color32::from_rgb(232, 235, 240)
    };
    let galley = ui::wrap_galley(
        ui,
        &instance.name,
        13.5,
        true,
        Some(text_color),
        text_width,
        2,
    );
    let clip = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 6.0, name_top - 1.0),
        egui::pos2(rect.right() - 6.0, rect.bottom() - 4.0),
    );
    ui.painter().with_clip_rect(clip).galley(
        egui::pos2(rect.center().x - galley.size().x * 0.5, name_top),
        galley,
        text_color,
    );

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{}\n{}", instance.name, description(instance)))
}

fn prism_panel_button(ui: &mut egui::Ui, label: &str, width: f32) -> egui::Response {
    ui.add(
        theme::soft(RichText::new(label).strong().size(13.0))
            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
            .min_size(egui::vec2(width, 38.0)),
    )
}

/// Prism-style Home: instance list on the left, the selected instance and its
/// action buttons on the right.
pub fn show_prism(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let mut action = None;
    let available = ui.available_size();
    const COLUMN_GAP: f32 = 12.0;
    const RIGHT_PANEL_WIDTH: f32 = 220.0;
    let right_width = RIGHT_PANEL_WIDTH.min((available.x - 240.0).max(180.0));
    let left_width = (available.x - right_width - COLUMN_GAP).max(240.0);

    if state.selected_instance.is_none() {
        state.selected_instance = state.instances.first().map(|instance| instance.id.clone());
    }

    ui.allocate_ui_with_layout(available, Layout::left_to_right(Align::Min), |root| {
        root.spacing_mut().item_spacing.x = 0.0;
        root.allocate_ui_with_layout(
            egui::vec2(left_width, available.y),
            Layout::top_down(Align::Min),
            |left| {
                left.horizontal(|row| {
                    row.spacing_mut().item_spacing.x = 8.0;
                    let button_width = 132.0;
                    let search_width = (row.available_width() - button_width - 8.0).max(100.0);
                    row.add_sized(
                        [search_width, 32.0],
                        egui::TextEdit::singleline(&mut state.home_search)
                            .align(egui::Align2::LEFT_CENTER)
                            .margin(egui::Margin::symmetric(10, 5))
                            .hint_text(crate::i18n::tr("home.search_hint")),
                    );
                    let new_label = crate::i18n::tr("home.new_instance");
                    if row
                        .add(
                            theme::primary_sized(&new_label, 13.0)
                                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                                .min_size(egui::vec2(button_width, 32.0)),
                        )
                        .clicked()
                    {
                        action = Some(Action::Edit(Instance::default()));
                    }
                });
                left.add_space(8.0);

                if let Some(manifest) = state.season_manifest.as_ref()
                    && let Some(next) = season_card(left, state, manifest)
                {
                    action = Some(next);
                }
                if let Some(error) = &state.season_error {
                    left.colored_label(theme::WARNING, error);
                    left.add_space(6.0);
                }

                let season_id = state
                    .season_manifest
                    .as_ref()
                    .map(|manifest| manifest.season.id.as_str());
                let query = state.home_search.trim().to_lowercase();
                let own_instances: Vec<Instance> = state
                    .instances
                    .iter()
                    .filter(|instance| {
                        instance
                            .season
                            .as_ref()
                            .is_none_or(|metadata| Some(metadata.id.as_str()) != season_id)
                    })
                    .filter(|instance| {
                        query.is_empty()
                            || instance.name.to_lowercase().contains(&query)
                            || instance.version.to_lowercase().contains(&query)
                            || description(instance).to_lowercase().contains(&query)
                    })
                    .cloned()
                    .collect();

                egui::ScrollArea::vertical()
                    .id_salt("prism-instance-list")
                    .auto_shrink([false, false])
                    .show(left, |list| {
                        list.set_width(list.available_width());
                        if own_instances.is_empty() {
                            list.add_space(24.0);
                            let message = if query.is_empty() {
                                crate::i18n::tr("instances.first_instance_body")
                            } else {
                                crate::i18n::tr("instances.no_search_results")
                            };
                            list.label(RichText::new(message).weak());
                        }
                        const TILE_WIDTH: f32 = 124.0;
                        const TILE_GAP: f32 = 22.0;
                        let list_width = list.available_width().max(TILE_WIDTH);
                        let columns = ((list_width + TILE_GAP) / (TILE_WIDTH + TILE_GAP))
                            .floor()
                            .max(1.0) as usize;
                        for chunk in own_instances.chunks(columns) {
                            list.horizontal(|row| {
                                row.spacing_mut().item_spacing = egui::Vec2::ZERO;
                                for (index, instance) in chunk.iter().enumerate() {
                                    if index > 0 {
                                        row.add_space(TILE_GAP);
                                    }
                                    let selected = state.selected_instance.as_deref()
                                        == Some(instance.id.as_str());
                                    let response = draw_prism_instance_tile(
                                        row, instance, selected, TILE_WIDTH,
                                    );
                                    if response.clicked() {
                                        state.selected_instance = Some(instance.id.clone());
                                        state.screen = Screen::Instances;
                                    }
                                }
                            });
                            list.add_space(TILE_GAP);
                        }
                    });
            },
        );

        root.add_space(COLUMN_GAP);
        root.allocate_ui_with_layout(
            egui::vec2(right_width, available.y),
            Layout::top_down(Align::Min),
            |right| {
                egui::Frame::new()
                    .fill(theme::SURFACE)
                    .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(18))
                    .show(right, |panel| {
                        let inner_width = (right_width - 36.0).max(120.0);
                        panel
                            .set_min_size(egui::vec2(inner_width, (available.y - 36.0).max(120.0)));
                        panel.set_max_width(inner_width);
                        let selected = state
                            .selected_instance
                            .as_deref()
                            .and_then(|id| state.instances.iter().find(|item| item.id == id))
                            .cloned();
                        let Some(instance) = selected else {
                            panel.vertical_centered(|empty| {
                                empty.add_space(60.0);
                                empty.heading(crate::i18n::tr("prism.select_instance"));
                                empty.label(
                                    RichText::new(crate::i18n::tr("prism.select_instance_hint"))
                                        .weak(),
                                );
                            });
                            return;
                        };

                        egui::ScrollArea::vertical()
                            .id_salt("prism-instance-panel")
                            .auto_shrink([false, false])
                            .show(panel, |panel| {
                                panel.vertical_centered(|header| {
                                    header.add_space(8.0);
                                    instance_tile(header, 96.0, Some(&instance));
                                    header.add_space(8.0);
                                    header.add(
                                        egui::Label::new(
                                            RichText::new(&instance.name).strong().size(18.0),
                                        )
                                        .truncate(),
                                    );
                                    header.add(
                                        egui::Label::new(
                                            RichText::new(format!(
                                                "Minecraft {}",
                                                instance.version
                                            ))
                                            .size(12.0)
                                            .color(theme::TEXT_MUTED),
                                        )
                                        .truncate(),
                                    );
                                    header.add(
                                        egui::Label::new(
                                            RichText::new(tile_description(&instance))
                                                .size(12.0)
                                                .color(theme::TEXT_MUTED),
                                        )
                                        .truncate(),
                                    );
                                    header.add(
                                        egui::Label::new(
                                            RichText::new(playtime_label(
                                                instance.playtime_seconds,
                                            ))
                                            .size(11.5)
                                            .color(theme::TEXT_MUTED),
                                        )
                                        .truncate(),
                                    );
                                });
                                panel.add_space(12.0);

                                let full_width = panel.available_width().max(120.0);
                                let button_size = egui::vec2(full_width, 38.0);
                                let button_radius = egui::CornerRadius::same(theme::RADIUS_CONTROL);
                                let idle = !state.busy() && state.running.is_none();
                                let running =
                                    state.running.as_deref() == Some(instance.id.as_str());
                                let job_active_here = state.job.as_ref().is_some_and(|job| {
                                    job.instance == instance.id && job.result.is_none()
                                });

                                if job_active_here {
                                    if panel
                                        .add(
                                            theme::danger(
                                                RichText::new(crate::i18n::tr("home.cancel"))
                                                    .strong()
                                                    .color(egui::Color32::WHITE),
                                            )
                                            .corner_radius(button_radius)
                                            .min_size(button_size),
                                        )
                                        .clicked()
                                    {
                                        action = Some(Action::CancelJob);
                                    }
                                } else if running {
                                    if panel
                                        .add(
                                            theme::danger(
                                                RichText::new(crate::i18n::tr("home.stop"))
                                                    .strong()
                                                    .color(egui::Color32::WHITE),
                                            )
                                            .corner_radius(button_radius)
                                            .min_size(button_size),
                                        )
                                        .clicked()
                                    {
                                        action = Some(Action::Stop);
                                    }
                                } else if panel
                                    .add_enabled(
                                        idle,
                                        theme::primary_sized(&crate::i18n::tr("home.play"), 15.0)
                                            .corner_radius(button_radius)
                                            .min_size(button_size),
                                    )
                                    .clicked()
                                {
                                    action = Some(Action::Play(instance.id.clone()));
                                }
                                panel.add_space(8.0);

                                if prism_panel_button(
                                    panel,
                                    &crate::i18n::tr("home.edit"),
                                    full_width,
                                )
                                .clicked()
                                {
                                    action = Some(Action::Edit(instance.clone()));
                                }
                                panel.add_space(6.0);
                                if prism_panel_button(
                                    panel,
                                    &crate::i18n::tr("home.open_folder"),
                                    full_width,
                                )
                                .clicked()
                                {
                                    action = Some(Action::OpenFolder(instance.id.clone()));
                                }
                                panel.add_space(6.0);

                                if instance.loader.kind() != LoaderKind::Vanilla {
                                    if prism_panel_button(
                                        panel,
                                        &crate::i18n::tr("home.mods"),
                                        full_width,
                                    )
                                    .clicked()
                                    {
                                        state.catalog_target_instance = Some(instance.id.clone());
                                        state.catalog_kind = "mods".to_owned();
                                        state.catalog_game_version = instance.version.clone();
                                        if instance.loader.kind() == LoaderKind::Horizon {
                                            state.catalog_provider = "horizon".to_owned();
                                            state.catalog_loader.clear();
                                            state.catalog_environment.clear();
                                        } else {
                                            state.catalog_provider = "modrinth".to_owned();
                                            state.catalog_loader = match instance.loader.kind() {
                                                LoaderKind::Fabric => "Fabric".to_owned(),
                                                LoaderKind::Forge => "Forge".to_owned(),
                                                LoaderKind::NeoForge => "NeoForge".to_owned(),
                                                _ => String::new(),
                                            };
                                        }
                                        state.catalog_page = 0;
                                        state.catalog_selected_project = None;
                                        state.catalog_return_screen = Some(Screen::Instances);
                                        state.screen = Screen::Content;
                                    }
                                    panel.add_space(6.0);
                                }

                                if instance.loader.kind() != LoaderKind::Horizon {
                                    let share_clicked = prism_panel_button(
                                        panel,
                                        &crate::i18n::tr("instances.share"),
                                        full_width,
                                    )
                                    .clicked();
                                    if share_clicked {
                                        begin_share(state, core, &instance);
                                    }
                                    panel.add_space(6.0);
                                }

                                if panel
                                    .add_enabled(
                                        idle,
                                        theme::soft(
                                            RichText::new(crate::i18n::tr("home.repair"))
                                                .strong()
                                                .size(13.0),
                                        )
                                        .corner_radius(button_radius)
                                        .min_size(button_size),
                                    )
                                    .clicked()
                                {
                                    action = Some(Action::Repair(instance.id.clone()));
                                }
                                panel.add_space(6.0);
                                if prism_panel_button(
                                    panel,
                                    &crate::i18n::tr("home.logs"),
                                    full_width,
                                )
                                .clicked()
                                {
                                    action = Some(Action::Logs(instance.id.clone()));
                                }
                                panel.add_space(6.0);
                                if panel
                                    .add_enabled(
                                        !running,
                                        theme::soft(
                                            RichText::new(crate::i18n::tr("home.copy"))
                                                .strong()
                                                .size(13.0),
                                        )
                                        .corner_radius(button_radius)
                                        .min_size(button_size),
                                    )
                                    .clicked()
                                {
                                    action = Some(Action::Copy(instance.id.clone()));
                                }
                                panel.add_space(6.0);
                                if panel
                                    .add_enabled(
                                        !running,
                                        theme::danger_soft(
                                            RichText::new(crate::i18n::tr("home.delete"))
                                                .strong()
                                                .size(13.0),
                                        )
                                        .corner_radius(button_radius)
                                        .min_size(button_size),
                                    )
                                    .clicked()
                                {
                                    action = Some(Action::AskDelete(instance.id.clone()));
                                }
                            });
                    });
            },
        );
    });

    match action {
        Some(Action::Edit(instance)) => {
            if instance.id.is_empty() {
                editor::open_chooser(state, core);
            } else {
                editor::open(state, core, instance);
            }
        }
        Some(Action::Play(id)) => {
            if !state.account.is_signed_in() {
                state.push_notice(crate::state::Notice::error(crate::i18n::tr(
                    "instances.sign_in_to_play",
                )));
                if !state.settings_open {
                    state.settings_snapshot = Some(state.settings.clone());
                }
                state.settings_tab = crate::state::SettingsTab::General;
                state.settings_open = true;
            } else {
                core.send(Command::Play(id));
            }
        }
        Some(Action::Stop) => core.send(Command::StopGame),
        Some(Action::Repair(id)) => core.send(Command::Repair(id)),
        Some(Action::AskDelete(id)) => state.confirm_delete = Some(id),
        Some(Action::OpenFolder(id)) => open_instance_folder(&core.instance_folder(&id)),
        Some(Action::Logs(id)) => {
            state.log_instance_id = Some(id);
            state.screen = Screen::Log;
        }
        Some(Action::Copy(id)) => core.send(Command::CopyInstance(id)),
        Some(Action::Share(instance)) => begin_share(state, core, &instance),
        Some(Action::CancelJob) => core.send(Command::CancelJob),
        Some(Action::InstallSeason(manifest)) => core.send(Command::InstallSeason(manifest)),
        _ => {}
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
    let screen_width = ui.available_width();
    ui.set_width(screen_width);
    let idle = !state.busy() && state.running.is_none();
    let running = state.running.as_deref() == Some(instance.id.as_str());

    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::same(16))
        .corner_radius(egui::CornerRadius::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let row_width = ui.available_width();
            let show_mods = instance.loader.kind() != LoaderKind::Vanilla;
            let action_width = 118.0;
            let actions_width =
                48.0 + 8.0 + if show_mods { 82.0 + 8.0 } else { 0.0 } + action_width;
            let details_width = (row_width - 84.0 - 12.0 - actions_width - 12.0).max(120.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                instance_tile(ui, 84.0, Some(&instance));

                ui.allocate_ui_with_layout(
                    egui::vec2(details_width, 96.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.add_space(4.0);
                        ui::wrap_elided_label(
                            ui,
                            &instance.name,
                            27.0,
                            true,
                            Some(egui::Color32::WHITE),
                            details_width,
                            2,
                        );
                        ui.add_space(2.0);
                        let version_and_playtime = format!(
                            "{}  |  {}",
                            description(&instance),
                            playtime_label(instance.playtime_seconds),
                        );
                        ui::truncated_label(
                            ui,
                            &version_and_playtime,
                            14.5,
                            false,
                            Some(egui::Color32::from_rgb(186, 192, 202)),
                            details_width,
                        );
                    },
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if let Some(next) = instance_menu(ui, &instance, idle, running, true, 46.0) {
                        action = Some(next);
                    }

                    if show_mods {
                        let mods_btn = ui.add(
                            theme::soft(
                                RichText::new(crate::i18n::tr("home.mods"))
                                    .strong()
                                    .size(14.0)
                                    .color(egui::Color32::WHITE),
                            )
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                            .min_size(egui::vec2(82.0, 46.0)),
                        );
                        if mods_btn.clicked() {
                            state.catalog_target_instance = Some(instance.id.clone());
                            state.catalog_kind = "mods".to_owned();
                            state.catalog_game_version = instance.version.clone();
                            if instance.loader.kind() == LoaderKind::Horizon {
                                state.catalog_provider = "horizon".to_owned();
                                state.catalog_loader.clear();
                                state.catalog_environment.clear();
                            } else {
                                state.catalog_provider = "modrinth".to_owned();
                                state.catalog_loader = match instance.loader.kind() {
                                    LoaderKind::Fabric => "Fabric".to_owned(),
                                    LoaderKind::Forge => "Forge".to_owned(),
                                    LoaderKind::NeoForge => "NeoForge".to_owned(),
                                    _ => String::new(),
                                };
                            }
                            state.catalog_page = 0;
                            state.catalog_selected_project = None;
                            state.catalog_return_screen = Some(Screen::InstanceDetails);
                            state.screen = Screen::Content;
                        }
                    }

                    let job_active_here = state
                        .job
                        .as_ref()
                        .is_some_and(|j| j.instance == instance.id && j.result.is_none());
                    if job_active_here {
                        let cancel_btn = ui.add(
                            theme::danger(
                                RichText::new(crate::i18n::tr("home.cancel"))
                                    .strong()
                                    .size(15.0)
                                    .color(egui::Color32::WHITE),
                            )
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                            .min_size(egui::vec2(118.0, 46.0)),
                        );
                        if cancel_btn.clicked() {
                            action = Some(Action::CancelJob);
                        }
                    } else if running {
                        let stop_label = format!("■ {}", crate::i18n::tr("home.stop"));
                        let stop = ui.add(
                            theme::danger(
                                RichText::new(stop_label)
                                    .strong()
                                    .size(16.5)
                                    .color(egui::Color32::WHITE),
                            )
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                            .min_size(egui::vec2(118.0, 46.0)),
                        );
                        if stop.clicked() {
                            action = Some(Action::Stop);
                        }
                    } else {
                        let play = ui.add_enabled(
                            idle,
                            theme::primary_sized(&crate::i18n::tr("home.play"), 17.5)
                                .min_size(egui::vec2(118.0, 46.0)),
                        );
                        if play.clicked() {
                            action = Some(Action::Play(instance.id.clone()));
                        }
                    }
                });
            });
        });

    ui.add_space(16.0);
    ui.allocate_ui_with_layout(
        egui::vec2(screen_width, 36.0),
        Layout::left_to_right(Align::Center),
        |header_row| {
            header_row.set_width(screen_width);
            header_row.heading(crate::i18n::tr("instances.game_content_title"));
            header_row.with_layout(Layout::right_to_left(Align::Center), |right| {
                if right
                    .add(
                        theme::neutral(crate::i18n::tr("instances.refresh"))
                            .min_size(egui::vec2(0.0, 32.0)),
                    )
                    .clicked()
                {
                    state.files_loading = true;
                    action = Some(Action::RefreshFiles(instance.id.clone()));
                }
            });
        },
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.label(
            RichText::new(crate::i18n::tr("instances.search_label"))
                .strong()
                .size(13.5),
        );
        ui.add_sized(
            [340.0, 34.0],
            egui::TextEdit::singleline(&mut state.content_search)
                .align(egui::Align2::LEFT_CENTER)
                .margin(egui::vec2(10.0, 7.0))
                .hint_text(crate::i18n::tr("instances.content_search_hint")),
        );
        let clear_label = crate::i18n::tr("instances.clear");
        if !state.content_search.is_empty()
            && ui
                .add(
                    theme::neutral(clear_label)
                        .min_size(egui::vec2(0.0, 34.0))
                        .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
                )
                .clicked()
        {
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
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        let tabs = [
            ("mods", crate::i18n::tr("game_content.mods")),
            ("shaderpacks", crate::i18n::tr("game_content.shaderpacks")),
            (
                "resourcepacks",
                crate::i18n::tr("game_content.resourcepacks"),
            ),
            ("texturepacks", crate::i18n::tr("game_content.texturepacks")),
        ];
        for (key, label) in tabs {
            let active = active_tab == key;
            let font = egui::FontId::proportional(13.0);
            let galley =
                ui.painter()
                    .layout_no_wrap(label.clone(), font.clone(), theme::TEXT_MUTED);
            let (rect, resp) = ui.allocate_exact_size(
                egui::vec2((galley.size().x + 22.0).ceil(), 30.0),
                egui::Sense::click(),
            );
            let hover_t = theme::anim_bool(ui.ctx(), resp.id.with("hover"), resp.hovered(), 0.14);
            let sel_t = theme::anim_bool(ui.ctx(), resp.id.with("sel"), active, 0.16);
            let fill = if sel_t > 0.01 {
                theme::accent().gamma_multiply(0.18 * sel_t)
            } else if hover_t > 0.01 {
                theme::SURFACE_HI.gamma_multiply(hover_t)
            } else {
                egui::Color32::TRANSPARENT
            };
            let active_t = hover_t.max(sel_t);
            let text_color = egui::Color32::from_rgb(
                (theme::TEXT_MUTED.r() as f32
                    + (theme::accent().r() as f32 - theme::TEXT_MUTED.r() as f32) * active_t)
                    as u8,
                (theme::TEXT_MUTED.g() as f32
                    + (theme::accent().g() as f32 - theme::TEXT_MUTED.g() as f32) * active_t)
                    as u8,
                (theme::TEXT_MUTED.b() as f32
                    + (theme::accent().b() as f32 - theme::TEXT_MUTED.b() as f32) * active_t)
                    as u8,
            );
            let rounding = egui::CornerRadius::same(theme::RADIUS_CONTROL);
            ui.painter().rect_filled(rect, rounding, fill);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &label,
                font,
                text_color,
            );
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                state.content_tab = key.to_owned();
            }
        }
    });
    ui.separator();
    let query = state.content_search.trim().to_lowercase();
    // Keep compact indices instead of cloning every InstanceFile on each frame.
    // The visible rows are cloned lazily below, only when they are actually drawn.
    let files: Vec<usize> = state
        .instance_files
        .iter()
        .enumerate()
        .filter(|(_, file)| file.category == active_tab.as_str())
        .filter(|(_, file)| {
            query.is_empty()
                || [
                    file.name.as_str(),
                    file.version.as_str(),
                    file.filename.as_str(),
                    file.author.as_deref().unwrap_or_default(),
                ]
                .iter()
                .any(|value| value.to_lowercase().contains(&query))
        })
        .map(|(index, _)| index)
        .collect();
    let needs_refresh =
        state.files_instance.as_deref() != Some(instance.id.as_str()) && !state.files_loading;
    if needs_refresh {
        state.files_loading = true;
        action = Some(Action::RefreshFiles(instance.id.clone()));
    }

    // Header and rows share one viewport and the exact same absolute cell
    // rectangles. This avoids egui's nested horizontal layouts shrinking the
    // text cells to their contents and leaving the action controls mid-row.
    let content_list_height = ui.available_height().max(0.0);
    egui::ScrollArea::vertical()
        .id_salt(("instance-game-content", instance.id.as_str()))
        .max_height(content_list_height)
        .auto_shrink([false, false])
        .show(ui, |list_ui| {
            let list_width = list_ui.available_width().max(0.0);
            list_ui.set_width(list_width);
            list_ui.set_min_width(list_width);
            list_ui.set_max_width(list_width);
            let list_item_spacing_y = list_ui.spacing().item_spacing.y;

            const FRAME_HORIZONTAL_MARGIN: f32 = 12.0;
            let row_inner_width = (list_width - FRAME_HORIZONTAL_MARGIN * 2.0).max(0.0);

            if !state.files_loading && !needs_refresh && !files.is_empty() {
                let visible_keys: Vec<(String, String)> = files
                    .iter()
                    .map(|&index| {
                        let file = &state.instance_files[index];
                        (file.category.clone(), file.filename.clone())
                    })
                    .collect();
                let selected_visible_count = visible_keys
                    .iter()
                    .filter(|key| state.selected_content_files.contains(*key))
                    .count();
                let all_visible_selected =
                    !visible_keys.is_empty() && selected_visible_count == visible_keys.len();
                let some_visible_selected = selected_visible_count > 0 && !all_visible_selected;
                let selected_count = state.selected_content_files.len();

                egui::Frame::new()
                    .fill(theme::SURFACE_HI)
                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                    .inner_margin(egui::Margin::symmetric(12, 7))
                    .show(list_ui, |header| {
                        header.set_min_width(row_inner_width);
                        header.set_max_width(row_inner_width);
                        let (header_rect, _) = header.allocate_exact_size(
                            egui::vec2(row_inner_width, 42.0),
                            egui::Sense::hover(),
                        );
                        let (name_rect, version_rect, actions_rect) =
                            game_content_column_rects(header_rect);

                        // Master checkbox aligned identically to the per-row checkboxes.
                        let master_rect = egui::Rect::from_center_size(
                            egui::pos2(header_rect.left() + 18.0, header_rect.center().y),
                            egui::vec2(22.0, 22.0),
                        );
                        let master_resp = header.interact(
                            master_rect.expand(4.0),
                            header.scope_id().with("master-select-all"),
                            egui::Sense::click(),
                        );
                        let fill = if all_visible_selected {
                            theme::accent()
                        } else if some_visible_selected {
                            theme::accent().gamma_multiply(0.35)
                        } else {
                            theme::BG
                        };
                        let border_color = if all_visible_selected
                            || some_visible_selected
                            || master_resp.hovered()
                        {
                            theme::accent()
                        } else {
                            theme::TEXT_MUTED.gamma_multiply(0.55)
                        };
                        let painter = header.painter();
                        painter.rect_filled(master_rect, egui::CornerRadius::same(5), fill);
                        painter.rect_stroke(
                            master_rect,
                            egui::CornerRadius::same(5),
                            egui::Stroke::new(1.5, border_color),
                            egui::StrokeKind::Inside,
                        );
                        let glyph_color = egui::Color32::from_rgb(16, 18, 22);
                        let c = master_rect.center();
                        if all_visible_selected {
                            let s = egui::Stroke::new(2.2, glyph_color);
                            painter.line_segment(
                                [
                                    egui::pos2(c.x - 5.0, c.y + 0.5),
                                    egui::pos2(c.x - 1.5, c.y + 4.0),
                                ],
                                s,
                            );
                            painter.line_segment(
                                [
                                    egui::pos2(c.x - 1.5, c.y + 4.0),
                                    egui::pos2(c.x + 5.5, c.y - 4.0),
                                ],
                                s,
                            );
                        } else if some_visible_selected {
                            painter.line_segment(
                                [egui::pos2(c.x - 5.0, c.y), egui::pos2(c.x + 5.0, c.y)],
                                egui::Stroke::new(2.2, egui::Color32::WHITE),
                            );
                        }
                        if master_resp
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .on_hover_text(if all_visible_selected {
                                crate::i18n::tr("game_content.deselect_all")
                            } else {
                                crate::i18n::tr("game_content.select_all")
                            })
                            .clicked()
                        {
                            if all_visible_selected {
                                for key in &visible_keys {
                                    state.selected_content_files.remove(key);
                                }
                            } else {
                                state.selected_content_files.extend(visible_keys);
                            }
                        }

                        header.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(name_rect)
                                .layout(Layout::left_to_right(Align::Center)),
                            |cell| {
                                cell.label(
                                    RichText::new(crate::i18n::tr("game_content.name"))
                                        .strong()
                                        .size(13.5),
                                );
                            },
                        );
                        header.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(version_rect)
                                .layout(Layout::left_to_right(Align::Center)),
                            |cell| {
                                cell.label(
                                    RichText::new(crate::i18n::tr("game_content.version"))
                                        .strong()
                                        .size(13.5),
                                );
                            },
                        );
                        header.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(actions_rect)
                                .layout(Layout::right_to_left(Align::Center)),
                            |cell| {
                                if selected_count > 0 {
                                    cell.spacing_mut().item_spacing.x = 8.0;
                                    let selected_files: Vec<InstanceFile> = state
                                        .instance_files
                                        .iter()
                                        .filter(|file| {
                                            state.selected_content_files.contains(&(
                                                file.category.clone(),
                                                file.filename.clone(),
                                            ))
                                        })
                                        .cloned()
                                        .collect();
                                    let will_enable = selected_files.iter().any(|f| !f.enabled);

                                    if trash_icon_button(
                                        cell,
                                        &crate::i18n::tr("game_content.delete_selected"),
                                    )
                                    .clicked()
                                    {
                                        action = Some(Action::DeleteFiles(
                                            instance.id.clone(),
                                            selected_files.clone(),
                                        ));
                                    }
                                    let bulk_tooltip = if will_enable {
                                        crate::i18n::tr("game_content.enable_selected")
                                    } else {
                                        crate::i18n::tr("game_content.disable_selected")
                                    };
                                    if toggle_bulk_icon_button(cell, will_enable, &bulk_tooltip)
                                        .clicked()
                                    {
                                        action = Some(Action::SetFilesEnabled(
                                            instance.id.clone(),
                                            selected_files,
                                            will_enable,
                                        ));
                                    }
                                    cell.label(
                                        RichText::new(format!("{selected_count}"))
                                            .size(12.5)
                                            .strong()
                                            .color(theme::accent()),
                                    );
                                } else {
                                    cell.label(
                                        RichText::new(crate::i18n::tr("game_content.actions"))
                                            .strong()
                                            .size(13.5),
                                    );
                                }
                            },
                        );
                    });
                list_ui.add_space(5.0);
            }

            if state.files_loading || needs_refresh {
                list_ui.label(crate::i18n::tr("instances.loading_files"));
            } else if files.is_empty() {
                let message = if query.is_empty() {
                    crate::i18n::tr("instances.no_category_files")
                        .replace("{category}", &active_tab)
                } else {
                    crate::i18n::tr("instances.no_matching_content")
                };
                list_ui.label(RichText::new(message).weak());
            } else {
                // Virtualize the installed-file list without adding a second
                // nested ScrollArea: only rows intersecting the current clip
                // rectangle are laid out. This keeps the original shared header
                // and list viewport while avoiding per-frame work for off-screen
                // mods during live window resizing.
                // Match the original row stride: 48 px content + 20 px vertical
                // frame margin + the frame stroke, followed by egui's normal
                // item spacing and the existing explicit 7 px gap.
                const CONTENT_FRAME_HEIGHT: f32 = 70.0;
                const CONTENT_ROW_GAP: f32 = 7.0;
                let content_row_stride =
                    CONTENT_FRAME_HEIGHT + CONTENT_ROW_GAP + list_item_spacing_y;
                let rows_start_y = list_ui.next_widget_position().y;
                let clip_rect = list_ui.clip_rect();
                let first_row = (((clip_rect.top() - rows_start_y).max(0.0) / content_row_stride)
                    .floor() as usize)
                    .min(files.len());
                let last_row = (((clip_rect.bottom() - rows_start_y).max(0.0) / content_row_stride)
                    .ceil() as usize)
                    .clamp(first_row, files.len());

                // From here on each virtual row is one fixed-height slot, so
                // disable layout spacing and bake the previous gaps into the slot.
                list_ui.spacing_mut().item_spacing.y = 0.0;
                list_ui.add_space(first_row as f32 * content_row_stride);
                for file_index in first_row..last_row {
                    let file = state.instance_files[files[file_index]].clone();
                    // Stable per-file IDs are essential because the visible
                    // range changes while scrolling and during window resizing.
                    list_ui.push_id((&file.category, &file.filename), |row_slot| {
                        let (_, slot_rect) =
                            row_slot.allocate_space(egui::vec2(list_width, content_row_stride));
                        row_slot.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(slot_rect)
                                .layout(Layout::top_down(Align::Min)),
                            |slot_ui| {
                                egui::Frame::group(slot_ui.style())
                                    .inner_margin(egui::Margin::symmetric(12, 10))
                                    .corner_radius(egui::CornerRadius::same(10))
                                    .show(slot_ui, |row_ui| {
                                        row_ui.set_min_width(row_inner_width);
                                        row_ui.set_max_width(row_inner_width);
                                        let (row_rect, _) = row_ui.allocate_exact_size(
                                            egui::vec2(row_inner_width, 48.0),
                                            egui::Sense::hover(),
                                        );
                                        let (name_rect, version_rect, actions_rect) =
                                            game_content_column_rects(row_rect);

                                        // Selection has a fixed slot, so the icon and Name
                                        // column never shift when egui changes checkbox sizing.
                                        let selection_key =
                                            (file.category.clone(), file.filename.clone());
                                        let mut selected =
                                            state.selected_content_files.contains(&selection_key);
                                        let checkbox_rect = egui::Rect::from_center_size(
                                            egui::pos2(row_rect.left() + 18.0, row_rect.center().y),
                                            egui::vec2(24.0, 24.0),
                                        );
                                        row_ui.scope_builder(
                                            egui::UiBuilder::new()
                                                .max_rect(checkbox_rect)
                                                .layout(Layout::left_to_right(Align::Center)),
                                            |cell| {
                                                cell.spacing_mut().icon_width = 21.0;
                                                cell.spacing_mut().icon_width_inner = 13.0;
                                                if cell.checkbox(&mut selected, "").changed() {
                                                    if selected {
                                                        state
                                                            .selected_content_files
                                                            .insert(selection_key.clone());
                                                    } else {
                                                        state
                                                            .selected_content_files
                                                            .remove(&selection_key);
                                                    }
                                                }
                                            },
                                        );

                                        let icon_rect = egui::Rect::from_center_size(
                                            egui::pos2(row_rect.left() + 71.0, row_rect.center().y),
                                            egui::vec2(48.0, 48.0),
                                        );
                                        let icon_response = row_ui
                                            .scope_builder(
                                                egui::UiBuilder::new()
                                                    .max_rect(icon_rect)
                                                    .layout(Layout::left_to_right(Align::Center)),
                                                |icon_ui| mod_project_icon(icon_ui, &file, 48.0),
                                            )
                                            .inner;
                                        if installed_file_has_page(&file) && icon_response.clicked()
                                        {
                                            if !content::open_installed_project_page(
                                                state, core, &file,
                                            ) && let Some(url) = file.project_url.as_deref()
                                            {
                                                open_project_page(row_ui.ctx(), url);
                                            }
                                        }
                                        if installed_file_has_page(&file) {
                                            icon_response
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text(crate::i18n::tr(
                                                    "instances.open_project_details",
                                                ));
                                        }

                                        row_ui.scope_builder(
                                            egui::UiBuilder::new()
                                                .max_rect(name_rect)
                                                .layout(Layout::top_down(Align::LEFT)),
                                            |name_ui| {
                                                name_ui.add_space(2.0);
                                                let name_response = name_ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&file.name)
                                                            .strong()
                                                            .size(14.5),
                                                    )
                                                    .truncate()
                                                    .sense(if installed_file_has_page(&file) {
                                                        egui::Sense::click()
                                                    } else {
                                                        egui::Sense::hover()
                                                    }),
                                                );
                                                handle_installed_project_link(
                                                    name_response,
                                                    name_ui.ctx(),
                                                    state,
                                                    core,
                                                    &file,
                                                );
                                                name_ui.add_space(3.0);
                                                let local_author;
                                                let author = match file.author.as_deref() {
                                                    Some(author) => author,
                                                    None => {
                                                        local_author =
                                                            crate::i18n::tr("instances.local_file");
                                                        &local_author
                                                    }
                                                };
                                                let author_response = name_ui.add(
                                                    egui::Label::new(
                                                        RichText::new(author).weak().size(12.5),
                                                    )
                                                    .truncate()
                                                    .sense(if installed_file_has_page(&file) {
                                                        egui::Sense::click()
                                                    } else {
                                                        egui::Sense::hover()
                                                    }),
                                                );
                                                handle_installed_project_link(
                                                    author_response,
                                                    name_ui.ctx(),
                                                    state,
                                                    core,
                                                    &file,
                                                );
                                            },
                                        );

                                        row_ui.scope_builder(
                                            egui::UiBuilder::new()
                                                .max_rect(version_rect)
                                                .layout(Layout::top_down(Align::LEFT)),
                                            |version_ui| {
                                                version_ui.add_space(2.0);
                                                let version_text = if file.version.trim().is_empty()
                                                {
                                                    "—"
                                                } else {
                                                    &file.version
                                                };
                                                let version_response = version_ui.add(
                                                    egui::Label::new(
                                                        RichText::new(version_text)
                                                            .strong()
                                                            .size(13.5),
                                                    )
                                                    .truncate()
                                                    .sense(if installed_file_has_page(&file) {
                                                        egui::Sense::click()
                                                    } else {
                                                        egui::Sense::hover()
                                                    }),
                                                );
                                                handle_installed_project_link(
                                                    version_response,
                                                    version_ui.ctx(),
                                                    state,
                                                    core,
                                                    &file,
                                                );
                                                version_ui.add_space(3.0);
                                                let filename_response = version_ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&file.filename)
                                                            .weak()
                                                            .size(12.0),
                                                    )
                                                    .truncate()
                                                    .sense(if installed_file_has_page(&file) {
                                                        egui::Sense::click()
                                                    } else {
                                                        egui::Sense::hover()
                                                    }),
                                                );
                                                handle_installed_project_link(
                                                    filename_response,
                                                    version_ui.ctx(),
                                                    state,
                                                    core,
                                                    &file,
                                                );
                                            },
                                        );

                                        row_ui.scope_builder(
                                            egui::UiBuilder::new()
                                                .max_rect(actions_rect)
                                                .layout(Layout::right_to_left(Align::Center)),
                                            |actions_ui| {
                                                actions_ui.spacing_mut().item_spacing.x = 10.0;
                                                if trash_icon_button(
                                                    actions_ui,
                                                    &crate::i18n::tr("instances.delete_file"),
                                                )
                                                .clicked()
                                                {
                                                    action = Some(Action::DeleteFile(
                                                        instance.id.clone(),
                                                        file.clone(),
                                                    ));
                                                }
                                                let toggle =
                                                    toggle_switch(actions_ui, file.enabled)
                                                        .on_hover_text(if file.enabled {
                                                            crate::i18n::tr(
                                                                "instances.disable_file",
                                                            )
                                                        } else {
                                                            crate::i18n::tr("instances.enable_file")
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
                            },
                        );
                    });
                }
                list_ui.add_space((files.len() - last_row) as f32 * content_row_stride);
            }
        });

    let any_modal_open =
        state.share_flow.is_some() || state.settings_open || state.create_flow.is_some();
    if !any_modal_open {
        let hovering_files = ui.ctx().input(|input| !input.raw.hovered_files.is_empty());
        if hovering_files {
            let rect = ui.ctx().content_rect();
            let painter = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::NULL.with("blaze-drop-overlay"),
            ));
            painter.rect_filled(
                rect,
                egui::CornerRadius::ZERO,
                egui::Color32::from_black_alpha(150),
            );
            painter.rect_stroke(
                rect.shrink(14.0),
                egui::CornerRadius::same(14),
                egui::Stroke::new(2.0, theme::accent()),
                egui::StrokeKind::Inside,
            );
            let hint = match (active_tab.as_str(), instance.loader.kind()) {
                ("mods", LoaderKind::Horizon) => crate::i18n::tr("instances.drop_horizon_mods"),
                ("mods", _) => crate::i18n::tr("instances.drop_mods"),
                ("shaderpacks", _) => crate::i18n::tr("instances.drop_shaderpacks"),
                ("resourcepacks", _) => crate::i18n::tr("instances.drop_resourcepacks"),
                _ => crate::i18n::tr("instances.drop_texturepacks"),
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &hint,
                egui::FontId::proportional(20.0),
                egui::Color32::WHITE,
            );
        }
        let dropped: Vec<std::path::PathBuf> = ui.ctx().input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            core.send(Command::ImportDroppedFiles {
                instance: instance.id.clone(),
                category: active_tab.clone(),
                paths: dropped,
            });
        }
    }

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
        }
        Some(Action::Play(id)) => {
            if !state.account.is_signed_in() {
                state.push_notice(crate::state::Notice::error(crate::i18n::tr(
                    "instances.sign_in_to_play",
                )));
                if !state.settings_open {
                    state.settings_snapshot = Some(state.settings.clone());
                }
                state.settings_tab = crate::state::SettingsTab::General;
                state.settings_open = true;
            } else {
                core.send(Command::Play(id));
            }
        }
        Some(Action::Stop) => core.send(Command::StopGame),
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
        Some(Action::Copy(id)) => core.send(Command::CopyInstance(id)),
        Some(Action::Share(instance)) => begin_share(state, core, &instance),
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

    let response =
        egui::Modal::new(egui::Id::unique("delete-content-files")).show(ui.ctx(), |ui| {
            ui.set_max_width(360.0);
            ui.heading(crate::i18n::tr("instances.delete_files_title"));
            ui.label(
                crate::i18n::tr("instances.delete_files_body")
                    .replace("{count}", &files.len().to_string()),
            );
            ui.horizontal(|ui| {
                let delete = ui
                    .add(theme::danger(crate::i18n::tr("home.delete")))
                    .clicked();
                let cancel = ui
                    .add(theme::neutral(crate::i18n::tr("common.cancel")))
                    .clicked();
                (delete, cancel)
            })
            .inner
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
        let title = format!(
            "{} {}?",
            crate::i18n::tr("delete.title_prefix"),
            state.instance_name(&id)
        );
        ui::wrap_elided_label(ui, &title, 18.0, true, None, 280.0, 3);
        ui.label(crate::i18n::tr("delete.body"));
        ui.horizontal(|ui| {
            let delete = ui
                .add(theme::danger(crate::i18n::tr("home.delete")))
                .clicked();
            let keep = ui
                .add(theme::neutral(crate::i18n::tr("delete.keep")))
                .clicked();
            (delete, keep)
        })
        .inner
    });
    let (delete, keep) = response.inner;
    if delete {
        core.send(Command::DeleteInstance(id));
    }
    if delete || keep || response.backdrop_response.clicked() {
        state.confirm_delete = None;
    }
}

fn view_mode_icon_button(
    ui: &mut egui::Ui,
    active: bool,
    tiles: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 36.0), egui::Sense::click());
    let hover_t = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.14,
    );
    let active_t = theme::anim_bool(ui.ctx(), response.id.with("active"), active, 0.16);
    let fill = if active_t > 0.01 {
        theme::accent().gamma_multiply(0.18 * active_t)
    } else if hover_t > 0.01 {
        theme::SURFACE_HI.gamma_multiply(hover_t)
    } else {
        theme::SURFACE
    };
    let stroke = if active_t > 0.01 {
        theme::accent().gamma_multiply(0.75 * active_t)
    } else {
        theme::SURFACE_HI
    };
    let fg = if active_t > 0.5 {
        theme::accent()
    } else if response.hovered() {
        egui::Color32::WHITE
    } else {
        theme::TEXT_MUTED
    };
    let p = ui.painter();
    p.rect_filled(rect, egui::CornerRadius::same(8), fill);
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(8),
        egui::Stroke::new(1.0, stroke),
        egui::StrokeKind::Inside,
    );

    let c = rect.center();
    if tiles {
        // 2x2 grid of mini rounded squares
        for dx in [-4.5_f32, 4.5_f32] {
            for dy in [-4.5_f32, 4.5_f32] {
                let cell = egui::Rect::from_center_size(
                    egui::pos2(c.x + dx, c.y + dy),
                    egui::vec2(6.5, 6.5),
                );
                p.rect_filled(cell, egui::CornerRadius::same(1), fg);
            }
        }
    } else {
        // 3 horizontal list lines with leading dots
        for dy in [-5.5_f32, 0.0_f32, 5.5_f32] {
            p.circle_filled(egui::pos2(c.x - 6.5, c.y + dy), 1.4, fg);
            let bar = egui::Rect::from_min_max(
                egui::pos2(c.x - 3.0, c.y + dy - 1.2),
                egui::pos2(c.x + 8.0, c.y + dy + 1.2),
            );
            p.rect_filled(bar, egui::CornerRadius::same(1), fg);
        }
    }

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

fn search_icon_button(ui: &mut egui::Ui, active: bool, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(36.0, 36.0), egui::Sense::click());
    let hover_t = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.14,
    );
    let active_t = theme::anim_bool(ui.ctx(), response.id.with("active"), active, 0.16);
    let fill = if active_t > 0.01 {
        theme::accent().gamma_multiply(0.18 * active_t)
    } else if hover_t > 0.01 {
        theme::SURFACE_HI.gamma_multiply(hover_t)
    } else {
        theme::SURFACE
    };
    let stroke = if active_t > 0.01 {
        theme::accent().gamma_multiply(0.75 * active_t)
    } else {
        theme::SURFACE_HI
    };
    let fg = if active_t > 0.5 {
        theme::accent()
    } else if response.hovered() {
        egui::Color32::WHITE
    } else {
        theme::TEXT_MUTED
    };
    let p = ui.painter();
    p.rect_filled(rect, egui::CornerRadius::same(8), fill);
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(8),
        egui::Stroke::new(1.0, stroke),
        egui::StrokeKind::Inside,
    );
    // Magnifying glass vector icon
    let lens_center = rect.center() + egui::vec2(-1.8, -1.8);
    let s = egui::Stroke::new(1.8, fg);
    p.circle_stroke(lens_center, 5.5, s);
    p.line_segment(
        [
            lens_center + egui::vec2(4.0, 4.0),
            lens_center + egui::vec2(8.5, 8.5),
        ],
        s,
    );
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tooltip)
}

pub(super) fn open_instance_folder(path: &std::path::Path) {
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

enum SharePending {
    Export {
        request_id: u64,
        selection: Vec<String>,
        name: String,
        description: String,
        destination: std::path::PathBuf,
    },
    Share {
        request_id: u64,
        selection: Vec<String>,
        name: String,
        description: String,
        author: String,
        version: String,
        version_type: String,
    },
    Update {
        request_id: u64,
        pack_id: String,
        selection: Vec<String>,
        name: String,
        description: String,
        author: String,
        version: String,
        version_type: String,
    },
}

fn tree_parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(index) => &path[..index],
        None => "",
    }
}

fn tree_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn dir_file_paths(tree: &[InstanceTreeEntry], dir: &str) -> Vec<String> {
    tree.iter()
        .filter(|entry| {
            !entry.is_dir
                && entry
                    .path
                    .strip_prefix(dir)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .map(|entry| entry.path.clone())
        .collect()
}

fn format_share_size(bytes: u64) -> String {
    match bytes {
        bytes if bytes >= 1024 * 1024 => {
            format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
        }
        bytes if bytes >= 1024 => format!("{:.0} KB", bytes as f64 / 1024.0),
        bytes => format!("{bytes} B"),
    }
}

fn default_mrpack_filename(name: &str) -> String {
    let mut out = String::with_capacity(72);
    let mut prev_dash = false;
    for character in name.trim().chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
            out.push(character.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    let start = out.len() - out.trim_start_matches(['-', '_']).len();
    out.drain(..start);
    out.truncate(out.trim_end_matches(['-', '_']).len());
    if out.is_empty() {
        out.push_str("modpack");
    }
    out.push_str(".mrpack");
    out
}

pub(crate) fn valid_custom_pack_version(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+' | b'_'))
}

pub fn show_share_modal(ctx: &egui::Context, state: &mut State, core: &Core) {
    if state.share_flow.is_none() {
        return;
    }
    let update_mode = state
        .share_flow
        .as_ref()
        .and_then(|flow| flow.update_pack_id.clone());
    let instance_snapshot = state
        .share_flow
        .as_ref()
        .and_then(|flow| {
            state
                .instances
                .iter()
                .find(|instance| instance.id == flow.instance_id)
        })
        .cloned();
    let screen_rect = ctx.content_rect();
    let size = egui::vec2(
        660.0_f32.min((screen_rect.width() - 28.0).max(460.0)),
        750.0_f32.min((screen_rect.height() - 28.0).max(460.0)),
    );
    let inner_size = egui::vec2((size.x - 36.0).max(240.0), (size.y - 36.0).max(240.0));
    let mut close = false;
    let mut pending: Option<SharePending> = None;
    let mut retry_tree = false;
    let mut next_request_id = state.catalog_next_install_request_id;

    let modal_response = egui::Modal::new(egui::Id::unique("blaze-share-modpack-modal"))
        .backdrop_color(egui::Color32::from_black_alpha(178))
        .frame(
            egui::Frame::new()
                .fill(theme::SURFACE)
                .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::same(18)),
        )
        .show(ctx, |ui| {
            ui.set_min_size(inner_size);
            ui.set_max_size(inner_size);

            ui.horizontal(|row| {
                row.heading(if update_mode.is_some() {
                    crate::i18n::tr("instances.share_update_title")
                } else {
                    crate::i18n::tr("instances.share_title")
                });
                row.with_layout(Layout::right_to_left(Align::Center), |right| {
                    if theme::modal_close_button(right, &crate::i18n::tr("common.close")) {
                        close = true;
                    }
                });
            });
            ui.separator();
            ui.add_space(8.0);

            let Some(flow) = state.share_flow.as_mut() else {
                return;
            };

            // Preview + editable fields
            ui.horizontal(|top| {
                top.spacing_mut().item_spacing.x = 14.0;
                instance_tile(top, 72.0, instance_snapshot.as_ref());
                top.vertical(|fields| {
                    fields.set_width((inner_size.x - 96.0).max(200.0));
                    fields.spacing_mut().item_spacing.y = 6.0;
                    fields.label(
                        RichText::new(crate::i18n::tr("instances.pack_name_label"))
                            .strong()
                            .size(13.0),
                    );
                    fields.add(
                        egui::TextEdit::singleline(&mut flow.name)
                            .desired_width(fields.available_width())
                            .hint_text(crate::i18n::tr("instances.pack_name_hint")),
                    );
                    fields.label(
                        RichText::new(crate::i18n::tr("content.tab_description"))
                            .strong()
                            .size(13.0),
                    );
                    fields.add(
                        egui::TextEdit::multiline(&mut flow.description)
                            .desired_width(fields.available_width())
                            .desired_rows(2)
                            .hint_text(crate::i18n::tr("instances.pack_description_hint")),
                    );
                    fields.label(
                        RichText::new(crate::i18n::tr("game_content.version"))
                            .strong()
                            .size(13.0),
                    );
                    fields.horizontal(|row| {
                        row.spacing_mut().item_spacing.x = 6.0;
                        row.add(
                            egui::TextEdit::singleline(&mut flow.version)
                                .desired_width(108.0)
                                .hint_text(if flow.update_pack_id.is_some() {
                                    crate::i18n::tr("instances.pack_version_auto")
                                } else {
                                    "1.0.0".to_owned()
                                }),
                        );
                        row.add_space(4.0);
                        for (key, label) in [
                            ("release", crate::i18n::tr("instances.version_release")),
                            ("beta", crate::i18n::tr("instances.version_beta")),
                            ("alpha", crate::i18n::tr("instances.version_alpha")),
                        ] {
                            let active = flow.version_type == key;
                            let palette = theme::ButtonPalette {
                                fill: if active {
                                    theme::accent().gamma_multiply(0.24)
                                } else {
                                    theme::SURFACE_HI
                                },
                                hover_fill: if active {
                                    theme::accent().gamma_multiply(0.32)
                                } else {
                                    theme::TEXT_MUTED.gamma_multiply(0.30)
                                },
                                active_fill: theme::accent().gamma_multiply(0.38),
                                stroke: egui::Stroke::new(
                                    1.0,
                                    if active {
                                        theme::accent().gamma_multiply(0.85)
                                    } else {
                                        theme::SURFACE_HI
                                    },
                                ),
                                hover_stroke: egui::Stroke::new(
                                    1.0,
                                    theme::accent().gamma_multiply(0.85),
                                ),
                                active_stroke: egui::Stroke::new(1.0, theme::accent()),
                            };
                            let text = RichText::new(label).strong().size(12.0).color(if active {
                                egui::Color32::WHITE
                            } else {
                                theme::TEXT_MUTED
                            });
                            let resp = row.add(
                                theme::HoverButton::new(text, palette)
                                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_BADGE))
                                    .min_size(egui::vec2(66.0, 30.0)),
                            );
                            if resp.clicked() {
                                flow.version_type = key.to_owned();
                            }
                        }
                    });
                });
            });
            ui.add_space(8.0);

            if let Some(instance) = instance_snapshot.as_ref() {
                let loader = crate::screens::content::loader_kind_label(instance.loader.kind());
                let loader_version = instance.loader.version().unwrap_or("");
                let loader_text = if loader_version.is_empty() {
                    loader.to_owned()
                } else {
                    format!("{loader} {loader_version}")
                };
                ui.horizontal_wrapped(|info| {
                    info.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    content::draw_tag(
                        info,
                        &format!("Minecraft {}", instance.version),
                        theme::TEXT_MUTED,
                    );
                    content::draw_tag(info, &loader_text, theme::TEXT_MUTED);
                    content::draw_tag(
                        info,
                        &crate::i18n::tr("instances.pack_author_tag")
                            .replace("{author}", &flow.author),
                        theme::accent(),
                    );
                });
            }
            ui.add_space(10.0);

            // File selector
            ui.horizontal(|row| {
                row.label(
                    RichText::new(crate::i18n::tr("instances.pack_files_label"))
                        .strong()
                        .size(14.0),
                );
                row.with_layout(Layout::right_to_left(Align::Center), |right| {
                    let selected_count = flow.selected.len();
                    right.label(
                        RichText::new(
                            crate::i18n::tr("instances.pack_files_selected")
                                .replace("{count}", &selected_count.to_string()),
                        )
                        .weak()
                        .size(12.5),
                    );
                });
            });
            ui.add_space(4.0);

            egui::Frame::new()
                .fill(theme::BG.gamma_multiply(0.65))
                .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |panel| {
                    panel.set_min_width(panel.available_width());
                    // Path bar
                    panel.horizontal(|row| {
                        row.spacing_mut().item_spacing.x = 8.0;
                        if !flow.current_dir.is_empty()
                            && row
                                .add(
                                    theme::neutral(crate::i18n::tr("instances.up"))
                                        .corner_radius(egui::CornerRadius::same(
                                            theme::RADIUS_CONTROL,
                                        ))
                                        .min_size(egui::vec2(0.0, 28.0)),
                                )
                                .clicked()
                        {
                            flow.current_dir = tree_parent(&flow.current_dir).to_owned();
                        }
                        let path_label = if flow.current_dir.is_empty() {
                            "/".to_owned()
                        } else {
                            format!("/{}", flow.current_dir)
                        };
                        ui::truncated_label(
                            row,
                            &path_label,
                            13.0,
                            true,
                            Some(theme::accent()),
                            row.available_width().max(80.0),
                        );
                    });
                    panel.separator();
                    let list_height = (inner_size.y - 390.0).clamp(160.0, 300.0);
                    egui::ScrollArea::vertical()
                        .id_salt("share-modpack-tree")
                        .max_height(list_height)
                        .min_scrolled_height(list_height)
                        .auto_shrink([false, false])
                        .show(panel, |list| {
                            if flow.tree_loading {
                                list.horizontal(|row| {
                                    row.spinner();
                                    row.label(crate::i18n::tr("instances.pack_files_loading"));
                                });
                                return;
                            }
                            if let Some(error) = flow.tree_error.as_ref() {
                                list.colored_label(theme::ERROR, error);
                                if list.button(crate::i18n::tr("common.retry")).clicked() {
                                    retry_tree = true;
                                }
                                return;
                            }
                            let current = flow.current_dir.clone();
                            let children: Vec<(String, bool, u64)> = flow
                                .tree
                                .iter()
                                .filter(|entry| tree_parent(&entry.path) == current)
                                .map(|entry| (entry.path.clone(), entry.is_dir, entry.size))
                                .collect();
                            if children.is_empty() {
                                list.label(
                                    RichText::new(crate::i18n::tr("instances.pack_folder_empty"))
                                        .weak(),
                                );
                                return;
                            }
                            for (path, is_dir, size) in children {
                                let name = tree_name(&path).to_owned();
                                let mut enter_dir = false;
                                list.horizontal(|row| {
                                    row.spacing_mut().item_spacing.x = 8.0;
                                    if is_dir {
                                        let files = dir_file_paths(&flow.tree, &path);
                                        let selected_count = files
                                            .iter()
                                            .filter(|file| flow.selected.contains(*file))
                                            .count();
                                        let all_selected =
                                            !files.is_empty() && selected_count == files.len();
                                        let partial =
                                            selected_count > 0 && selected_count < files.len();
                                        let mut checked = all_selected;
                                        if row.checkbox(&mut checked, "").changed() {
                                            for file in &files {
                                                if checked {
                                                    flow.selected.insert(file.clone());
                                                } else {
                                                    flow.selected.remove(file);
                                                }
                                            }
                                        }
                                        let label = if partial {
                                            format!("{name}/  ({selected_count}/{})", files.len())
                                        } else if files.is_empty() {
                                            format!("{name}/  (0)")
                                        } else {
                                            format!("{name}/")
                                        };
                                        let label_resp = row
                                            .add(
                                                egui::Button::new(
                                                    RichText::new(label).strong().size(13.5),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text(crate::i18n::tr("home.open_folder"));
                                        if label_resp.clicked() {
                                            enter_dir = true;
                                        }
                                        if partial {
                                            row.label(
                                                RichText::new(crate::i18n::tr(
                                                    "instances.pack_partial",
                                                ))
                                                .weak()
                                                .size(11.5),
                                            );
                                        }
                                    } else {
                                        let mut checked = flow.selected.contains(&path);
                                        if row.checkbox(&mut checked, "").changed() {
                                            if checked {
                                                flow.selected.insert(path.clone());
                                            } else {
                                                flow.selected.remove(&path);
                                            }
                                        }
                                        row.label(RichText::new(&name).size(13.5));
                                        row.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |r| {
                                                r.label(
                                                    RichText::new(format_share_size(size))
                                                        .weak()
                                                        .size(11.5),
                                                );
                                            },
                                        );
                                    }
                                });
                                if enter_dir {
                                    flow.current_dir = path;
                                }
                            }
                        });
                });
            ui.add_space(8.0);

            if let Some(error) = flow.error.as_ref() {
                ui.colored_label(theme::ERROR, error);
                ui.add_space(4.0);
            }

            ui.horizontal(|buttons| {
                buttons.spacing_mut().item_spacing.x = 10.0;
                if buttons
                    .add_enabled(
                        !flow.busy,
                        theme::neutral(crate::i18n::tr("common.cancel"))
                            .min_size(egui::vec2(0.0, 36.0))
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
                    )
                    .clicked()
                {
                    close = true;
                }
                if flow.busy {
                    buttons.spinner();
                    buttons.label(crate::i18n::tr("instances.pack_preparing"));
                }
                buttons.with_layout(Layout::right_to_left(Align::Center), |right| {
                    right.spacing_mut().item_spacing.x = 10.0;
                    let share_label = if update_mode.is_some() {
                        crate::i18n::tr("instances.update_modpack")
                    } else {
                        crate::i18n::tr("instances.share")
                    };
                    let share_clicked = right
                        .add_enabled(
                            !flow.busy,
                            theme::primary_sized(&share_label, 14.5)
                                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                                .min_size(egui::vec2(128.0, 36.0)),
                        )
                        .clicked();
                    let export_clicked = right
                        .add_enabled(
                            !flow.busy,
                            theme::neutral(crate::i18n::tr("instances.download_mrpack"))
                                .min_size(egui::vec2(150.0, 36.0))
                                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
                        )
                        .clicked();
                    if share_clicked {
                        let name = flow.name.trim().to_owned();
                        let version = flow.version.trim().to_owned();
                        let update_mode_active =
                            flow.update_pack_id.is_some() || update_mode.is_some();
                        if name.is_empty() {
                            flow.error = Some(crate::i18n::tr("instances.pack_error_name"));
                        } else if flow.selected.is_empty() {
                            flow.error = Some(crate::i18n::tr("instances.pack_error_selection"));
                        } else if (!update_mode_active && version.is_empty())
                            || (!version.is_empty() && !valid_custom_pack_version(&version))
                        {
                            flow.error = Some(crate::i18n::tr("instances.pack_error_version"));
                        } else {
                            next_request_id = next_request_id.wrapping_add(1).max(1);
                            flow.request_id = next_request_id;
                            flow.busy = true;
                            flow.error = None;
                            let selection: Vec<String> = flow.selected.iter().cloned().collect();
                            let version_type = flow.version_type.clone();
                            pending = Some(
                                if let Some(pack_id) =
                                    flow.update_pack_id.clone().or_else(|| update_mode.clone())
                                {
                                    SharePending::Update {
                                        request_id: next_request_id,
                                        pack_id,
                                        selection,
                                        name,
                                        description: flow.description.clone(),
                                        author: flow.author.clone(),
                                        version,
                                        version_type,
                                    }
                                } else {
                                    SharePending::Share {
                                        request_id: next_request_id,
                                        selection,
                                        name,
                                        description: flow.description.clone(),
                                        author: flow.author.clone(),
                                        version,
                                        version_type,
                                    }
                                },
                            );
                        }
                    }
                    if export_clicked {
                        let name = flow.name.trim().to_owned();
                        if name.is_empty() {
                            flow.error = Some(crate::i18n::tr("instances.pack_error_name"));
                        } else if flow.selected.is_empty() {
                            flow.error = Some(crate::i18n::tr("instances.pack_error_selection"));
                        } else if let Some(destination) = rfd::FileDialog::new()
                            .add_filter(&crate::i18n::tr("instances.mrpack_filter"), &["mrpack"])
                            .set_file_name(default_mrpack_filename(&name))
                            .save_file()
                        {
                            let destination = if destination
                                .extension()
                                .and_then(|ext| ext.to_str())
                                .is_some_and(|ext| ext.eq_ignore_ascii_case("mrpack"))
                            {
                                destination
                            } else {
                                destination.with_extension("mrpack")
                            };
                            next_request_id = next_request_id.wrapping_add(1).max(1);
                            flow.request_id = next_request_id;
                            flow.busy = true;
                            flow.error = None;
                            pending = Some(SharePending::Export {
                                request_id: next_request_id,
                                selection: flow.selected.iter().cloned().collect(),
                                name,
                                description: flow.description.clone(),
                                destination,
                            });
                        }
                    }
                });
            });
        });

    state.catalog_next_install_request_id = next_request_id;
    if modal_response.should_close() {
        close = true;
    }
    if let Some(pending) = pending {
        match pending {
            SharePending::Export {
                request_id,
                selection,
                name,
                description,
                destination,
            } => {
                if let Some(flow) = state.share_flow.as_ref() {
                    core.send(Command::ExportCustomModpack {
                        request_id,
                        instance: flow.instance_id.clone(),
                        selection,
                        name,
                        description,
                        destination,
                    });
                }
            }
            SharePending::Share {
                request_id,
                selection,
                name,
                description,
                author,
                version,
                version_type,
            } => {
                if let Some(flow) = state.share_flow.as_ref() {
                    core.send(Command::ShareCustomModpack {
                        request_id,
                        instance: flow.instance_id.clone(),
                        selection,
                        name,
                        description,
                        author,
                        version,
                        version_type,
                    });
                }
            }
            SharePending::Update {
                request_id,
                pack_id,
                selection,
                name,
                description,
                author,
                version,
                version_type,
            } => {
                if let Some(flow) = state.share_flow.as_ref() {
                    core.send(Command::UpdateCustomModpack {
                        request_id,
                        pack_id,
                        instance: flow.instance_id.clone(),
                        selection,
                        name,
                        description,
                        author,
                        version,
                        version_type,
                    });
                }
            }
        }
    }
    if retry_tree {
        if let Some(flow) = state.share_flow.as_mut() {
            flow.tree_loading = true;
            flow.tree_error = None;
            core.send(Command::LoadInstanceTree {
                instance: flow.instance_id.clone(),
            });
        }
    }
    if close && !state.share_flow.as_ref().is_some_and(|flow| flow.busy) {
        state.share_flow = None;
    }
}

#[cfg(test)]
mod home_tile_tests {
    use super::{Instance, Loader, game_content_column_widths, tile_description};

    #[test]
    fn tile_subtitle_uses_loader_version_for_modded_instances() {
        let mut instance = Instance::default();
        instance.version = "1.21.1".into();

        instance.loader = Loader::Fabric {
            version: "0.16.9".into(),
        };
        assert_eq!(tile_description(&instance), "Fabric 0.16.9");

        instance.loader = Loader::Forge {
            version: "52.0.1".into(),
        };
        assert_eq!(tile_description(&instance), "Forge 52.0.1");

        instance.loader = Loader::NeoForge {
            version: "21.1.1".into(),
        };
        assert_eq!(tile_description(&instance), "NeoForge 21.1.1");
    }

    #[test]
    fn tile_subtitle_uses_minecraft_version_for_vanilla() {
        let mut instance = Instance::default();
        instance.version = "1.21.1".into();
        instance.loader = Loader::Vanilla;

        assert_eq!(tile_description(&instance), "Minecraft 1.21.1");
    }

    #[test]
    fn game_content_columns_keep_actions_anchored_right() {
        for available in [520.0_f32, 720.0, 980.0, 1524.0] {
            let (name, version, actions) = game_content_column_widths(available);
            assert!(name >= 0.0);
            assert!(version >= 0.0);
            assert!(actions <= 152.0);
            let spacer = available - 108.0 - 32.0 - name - version - actions;
            assert!(spacer >= -0.01);
        }
    }
}
