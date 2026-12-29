use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui;
use stl_core::{CatalogProvider, CatalogSearchRequest, Command, Config, Core};

use crate::catalog_images::{CatalogImageCache, round_icon_corners};
use crate::screens;
use crate::season_config::SEASON_MANIFEST_URL;
use crate::state::{Account, Screen, State};
use crate::theme;
use crate::ui;

const SIDEBAR_ICON_SIZE: f32 = 40.0;
const SIDEBAR_ITEM_GAP: f32 = 14.0;
const SIDEBAR_BOTTOM_INSET: f32 = 20.0;
const UI_MUTED: egui::Color32 = egui::Color32::from_rgb(145, 145, 145);

pub struct App {
    core: Core,
    state: State,
    skin_request: Option<String>,
    skin_tx: Sender<(String, std::result::Result<Vec<u8>, String>)>,
    skin_rx: Receiver<(String, std::result::Result<Vec<u8>, String>)>,
    skin_texture: Option<(String, egui::TextureHandle)>,
    bg_path_loaded: Option<String>,
    bg_source: Option<(String, image::RgbaImage, image::RgbaImage)>,
    bg_blur_applied: i32,
    bg_tx: Sender<(
        String,
        std::result::Result<(image::RgbaImage, image::RgbaImage), String>,
    )>,
    bg_rx: Receiver<(
        String,
        std::result::Result<(image::RgbaImage, image::RgbaImage), String>,
    )>,
    bg_texture: Option<egui::TextureHandle>,
    catalog_images: CatalogImageCache,
    applied_accent: Option<[u8; 3]>,
    base_style: egui::Style,
    active_playtime: Option<ActivePlaytime>,
    sidebar_width: f32,
    sidebar_drag_start: Option<(f32, f32)>,
}

struct ActivePlaytime {
    instance: String,
    last_saved: Instant,
}

#[derive(Clone)]
enum SidebarAction {
    Screen(Screen),
    SelectInstance(String),
    NewInstance,
    Settings,
}

impl App {
    pub fn new(ctx: egui::Context, data: PathBuf) -> Result<Self> {
        // Keep a stable copy of the stock dark theme for each UI frame.
        let base_style = (*ctx.style_of(egui::Theme::Dark)).clone();
        // Coalesces bursts of game output into one repaint per frame or so.
        let notify_ctx = ctx.clone();
        let notify = move || notify_ctx.request_repaint_after(Duration::from_millis(30));
        let core = Core::start(Config::new(data), notify)?;
        let (skin_tx, skin_rx) = mpsc::channel();
        let (bg_tx, bg_rx) = mpsc::channel();
        let mut state = State::default();
        state.startup_stage = "local_data".into();
        state.versions_loading = true;
        core.send(Command::LoadVersions);
        if !SEASON_MANIFEST_URL.trim().is_empty() {
            state.season_loading = true;
            core.send(Command::LoadSeasonManifest(SEASON_MANIFEST_URL.to_owned()));
        }
        core.send(Command::CheckForUpdate { manual: false });
        #[cfg(feature = "test-launch")]
        {
            state.nickname = "Tester".into();
        }
        Ok(Self {
            core,
            state,
            skin_request: None,
            skin_tx,
            skin_rx,
            skin_texture: None,
            bg_path_loaded: None,
            bg_source: None,
            bg_blur_applied: -1,
            bg_tx,
            bg_rx,
            bg_texture: None,
            catalog_images: CatalogImageCache::new(),
            applied_accent: None,
            base_style,
            active_playtime: None,
            sidebar_width: 64.0,
            sidebar_drag_start: None,
        })
    }

    fn record_playtime(&mut self, force: bool) {
        let Some(active) = self.active_playtime.as_mut() else {
            return;
        };

        let elapsed = active.last_saved.elapsed().as_secs();
        if elapsed == 0 || (!force && elapsed < 60) {
            return;
        }

        self.core.send(Command::AddPlaytime {
            instance: active.instance.clone(),
            seconds: elapsed,
        });
        active.last_saved = Instant::now();
    }

    fn title(&self) -> String {
        match self.state.screen {
            Screen::Instances => crate::i18n::tr("nav.home"),
            Screen::Content => crate::i18n::tr("nav.content"),
            Screen::InstanceDetails => crate::i18n::tr("app.title_instance"),
            Screen::SignIn => crate::i18n::tr("app.title_sign_in"),
            Screen::Editor => crate::i18n::tr("app.title_create_instance"),
            Screen::Log => crate::i18n::tr("app.title_game_log"),
        }
    }

    fn show_toast_notice(&mut self, ctx: &egui::Context) {
        self.state.notices.retain(|n| {
            let lifetime = if n.error { 9.0_f32 } else { 5.0_f32 };
            n.expanded || n.created_at.elapsed().as_secs_f32() < lifetime
        });
        if self.state.notices.is_empty() {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(40));

        let offset_y = -18.0_f32;

        let mut dismiss_ids: Vec<u64> = Vec::new();
        let mut toggle_expand_ids: Vec<u64> = Vec::new();
        let mut copy_ids: Vec<u64> = Vec::new();

        // Oldest on top, newest at bottom; since the Area is anchored RIGHT_BOTTOM,
        // the stack grows upward naturally without stretching any card vertically.
        let snapshot: Vec<(u64, String, Option<String>, bool, bool, bool, f32)> = self
            .state
            .notices
            .iter()
            .map(|n| {
                (
                    n.id,
                    n.text.clone(),
                    n.details.clone(),
                    n.expanded,
                    n.copied,
                    n.error,
                    n.created_at.elapsed().as_secs_f32(),
                )
            })
            .collect();

        egui::Area::new(egui::Id::unique("global-toast-notice-queue"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-18.0, offset_y))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.vertical(|stack| {
                    stack.spacing_mut().item_spacing.y = 10.0;
                    for (id, text, details, expanded, copied, is_error, elapsed) in snapshot {
                        let lifetime = if is_error { 9.0_f32 } else { 5.0_f32 };
                        let remaining_ratio = if expanded {
                            1.0
                        } else {
                            (1.0 - elapsed / lifetime).clamp(0.0, 1.0)
                        };
                        let slide_in = if theme::animations_enabled() {
                            let t = (elapsed / 0.20).clamp(0.0, 1.0);
                            1.0 - (1.0 - t).powi(3)
                        } else {
                            1.0
                        };
                        let fade_out = if !expanded
                            && theme::animations_enabled()
                            && elapsed > lifetime - 0.35
                        {
                            ((lifetime - elapsed) / 0.35).clamp(0.0, 1.0)
                        } else {
                            1.0
                        };
                        let alpha = slide_in * fade_out;
                        let accent_color = if is_error {
                            theme::ERROR
                        } else {
                            theme::accent()
                        };
                        let toast_width = if expanded { 480.0 } else { 360.0 };
                        let has_actions = is_error || details.is_some();

                        let frame_resp = egui::Frame::new()
                            .fill(theme::SURFACE.gamma_multiply(alpha.clamp(0.1, 1.0)))
                            .stroke(egui::Stroke::new(
                                1.0,
                                accent_color.gamma_multiply(0.55 * alpha),
                            ))
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_PANEL))
                            .inner_margin(egui::Margin::symmetric(14, 11))
                            .show(stack, |ui| {
                                ui.set_width(toast_width);
                                ui.vertical(|col| {
                                    col.spacing_mut().item_spacing.y = 8.0;
                                    col.horizontal(|row| {
                                        row.spacing_mut().item_spacing.x = 10.0;
                                        let dot_color = accent_color.gamma_multiply(alpha);
                                        let (dot_rect, _) = row.allocate_exact_size(
                                            egui::vec2(10.0, 22.0),
                                            egui::Sense::hover(),
                                        );
                                        row.painter().circle_filled(
                                            dot_rect.center(),
                                            4.5,
                                            dot_color,
                                        );

                                        let msg_width = (toast_width - 52.0).max(120.0);
                                        row.allocate_ui_with_layout(
                                            egui::vec2(msg_width, 0.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |msg| {
                                                msg.set_min_height(22.0);
                                                msg.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(&text)
                                                            .size(13.0)
                                                            .color(
                                                                egui::Color32::from_rgb(
                                                                    240, 243, 248,
                                                                )
                                                                .gamma_multiply(alpha),
                                                            ),
                                                    )
                                                    .wrap(),
                                                );
                                            },
                                        );

                                        if row
                                            .add(
                                                theme::HoverButton::new(
                                                    egui::RichText::new("×").size(15.0).color(
                                                        theme::TEXT_MUTED.gamma_multiply(alpha),
                                                    ),
                                                    theme::ButtonPalette {
                                                        fill: egui::Color32::TRANSPARENT,
                                                        hover_fill: theme::SURFACE_HI
                                                            .gamma_multiply(0.7 * alpha),
                                                        active_fill: theme::SURFACE_HI
                                                            .gamma_multiply(0.9 * alpha),
                                                        stroke: egui::Stroke::NONE,
                                                        hover_stroke: egui::Stroke::NONE,
                                                        active_stroke: egui::Stroke::NONE,
                                                    },
                                                )
                                                .min_size(egui::vec2(22.0, 22.0)),
                                            )
                                            .clicked()
                                        {
                                            dismiss_ids.push(id);
                                        }
                                    });

                                    if has_actions {
                                        col.horizontal(|actions| {
                                            actions.spacing_mut().item_spacing.x = 8.0;
                                            let expand_label = if expanded {
                                                crate::i18n::tr("notice.hide_logs")
                                            } else {
                                                crate::i18n::tr("notice.details")
                                            };
                                            let expand_fill =
                                                accent_color.gamma_multiply(0.14 * alpha);
                                            if actions
                                                .add(
                                                    theme::HoverButton::new(
                                                        egui::RichText::new(expand_label)
                                                            .size(11.5)
                                                            .color(
                                                                accent_color.gamma_multiply(alpha),
                                                            ),
                                                        theme::ButtonPalette {
                                                            fill: expand_fill,
                                                            hover_fill: theme::darken(
                                                                expand_fill,
                                                                0.72,
                                                            ),
                                                            active_fill: theme::darken(
                                                                expand_fill,
                                                                0.58,
                                                            ),
                                                            stroke: egui::Stroke::new(
                                                                1.0,
                                                                accent_color
                                                                    .gamma_multiply(0.35 * alpha),
                                                            ),
                                                            hover_stroke: egui::Stroke::new(
                                                                1.0,
                                                                accent_color
                                                                    .gamma_multiply(0.55 * alpha),
                                                            ),
                                                            active_stroke: egui::Stroke::new(
                                                                1.0,
                                                                accent_color.gamma_multiply(alpha),
                                                            ),
                                                        },
                                                    )
                                                    .corner_radius(egui::CornerRadius::same(
                                                        theme::RADIUS_BADGE,
                                                    ))
                                                    .min_size(egui::vec2(0.0, 24.0)),
                                                )
                                                .clicked()
                                            {
                                                toggle_expand_ids.push(id);
                                            }

                                            let copy_label = if copied {
                                                crate::i18n::tr("notice.copied")
                                            } else {
                                                crate::i18n::tr("notice.copy_logs")
                                            };
                                            let copy_fill =
                                                theme::SURFACE_HI.gamma_multiply(0.8 * alpha);
                                            if actions
                                                .add(
                                                    theme::HoverButton::new(
                                                        egui::RichText::new(copy_label)
                                                            .size(11.5)
                                                            .color(
                                                                egui::Color32::from_rgb(
                                                                    226, 232, 240,
                                                                )
                                                                .gamma_multiply(alpha),
                                                            ),
                                                        theme::ButtonPalette {
                                                            fill: copy_fill,
                                                            hover_fill: theme::darken(
                                                                copy_fill, 0.78,
                                                            ),
                                                            active_fill: theme::darken(
                                                                copy_fill, 0.64,
                                                            ),
                                                            stroke: egui::Stroke::new(
                                                                1.0,
                                                                theme::SURFACE_HI
                                                                    .gamma_multiply(alpha),
                                                            ),
                                                            hover_stroke: egui::Stroke::new(
                                                                1.0,
                                                                theme::SURFACE_HI
                                                                    .gamma_multiply(alpha),
                                                            ),
                                                            active_stroke: egui::Stroke::new(
                                                                1.0,
                                                                theme::accent()
                                                                    .gamma_multiply(alpha),
                                                            ),
                                                        },
                                                    )
                                                    .corner_radius(egui::CornerRadius::same(
                                                        theme::RADIUS_BADGE,
                                                    ))
                                                    .min_size(egui::vec2(0.0, 24.0)),
                                                )
                                                .clicked()
                                            {
                                                copy_ids.push(id);
                                            }
                                        });
                                    }

                                    if expanded {
                                        let full_log = details.as_deref().unwrap_or(&text);
                                        egui::Frame::new()
                                            .fill(theme::BG)
                                            .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                                            .corner_radius(egui::CornerRadius::same(
                                                theme::RADIUS_CONTROL,
                                            ))
                                            .inner_margin(egui::Margin::same(10))
                                            .show(col, |log_box| {
                                                log_box.set_min_width(toast_width - 22.0);
                                                egui::ScrollArea::vertical()
                                                    .id_salt(("global-toast-notice-logs", id))
                                                    .max_height(220.0)
                                                    .auto_shrink([false, true])
                                                    .show(log_box, |scroll| {
                                                        scroll.add(
                                                            egui::Label::new(
                                                                egui::RichText::new(full_log)
                                                                    .monospace()
                                                                    .size(11.0)
                                                                    .color(
                                                                        egui::Color32::from_rgb(
                                                                            220, 224, 232,
                                                                        ),
                                                                    ),
                                                            )
                                                            .wrap()
                                                            .selectable(true),
                                                        );
                                                    });
                                            });
                                    }
                                });
                            });
                        let r = frame_resp.response.rect;
                        let bar_h = 2.5;
                        let bar_rect = egui::Rect::from_min_max(
                            egui::pos2(r.left() + 8.0, r.bottom() - bar_h - 1.0),
                            egui::pos2(
                                r.left() + 8.0 + (r.width() - 16.0) * remaining_ratio,
                                r.bottom() - 1.0,
                            ),
                        );
                        stack.painter().rect_filled(
                            bar_rect,
                            egui::CornerRadius::same(2),
                            accent_color.gamma_multiply(0.85 * alpha),
                        );
                    }
                });
            });

        if !dismiss_ids.is_empty() {
            self.state.notices.retain(|n| !dismiss_ids.contains(&n.id));
        }
        for notice in &mut self.state.notices {
            if toggle_expand_ids.contains(&notice.id) {
                notice.expanded = !notice.expanded;
                if !notice.expanded {
                    notice.created_at = Instant::now();
                }
            }
            if copy_ids.contains(&notice.id) {
                let to_copy = notice.details.as_deref().unwrap_or(&notice.text).to_owned();
                ctx.copy_text(to_copy);
                notice.copied = true;
            }
        }
    }

    fn sync_background(&mut self, ctx: &egui::Context) {
        let path = self.state.settings.background_image_path.trim().to_owned();
        let blur = self.state.settings.background_blur.clamp(0.0, 24.0);
        let blur_q = (blur * 2.0).round() as i32;

        if path.is_empty() {
            if self.bg_path_loaded.is_some()
                || self.bg_source.is_some()
                || self.bg_texture.is_some()
            {
                self.bg_path_loaded = None;
                self.bg_source = None;
                self.bg_blur_applied = -1;
                self.bg_texture = None;
            }
            return;
        }

        // Decode & downscale each image path only once on a background thread.
        if self.bg_path_loaded.as_deref() != Some(path.as_str()) {
            self.bg_path_loaded = Some(path.clone());
            self.bg_blur_applied = -1;
            let tx = self.bg_tx.clone();
            let req_path = path.clone();
            let repaint_ctx = ctx.clone();
            std::thread::spawn(move || {
                let result =
                    (|| -> std::result::Result<(image::RgbaImage, image::RgbaImage), String> {
                        let img = image::open(&req_path).map_err(|e| e.to_string())?;
                        let display = if img.width() > 1280 || img.height() > 1280 {
                            img.resize(1280, 1280, image::imageops::FilterType::Triangle)
                                .to_rgba8()
                        } else {
                            img.to_rgba8()
                        };
                        let blur_base = if display.width() > 320 || display.height() > 320 {
                            image::imageops::resize(
                                &display,
                                ((display.width() as f32 * 320.0
                                    / display.width().max(display.height()) as f32)
                                    .round() as u32)
                                    .max(1),
                                ((display.height() as f32 * 320.0
                                    / display.width().max(display.height()) as f32)
                                    .round() as u32)
                                    .max(1),
                                image::imageops::FilterType::Triangle,
                            )
                        } else {
                            display.clone()
                        };
                        Ok((display, blur_base))
                    })();
                let _ = tx.send((req_path, result));
                repaint_ctx.request_repaint();
            });
        }

        while let Ok((resp_path, result)) = self.bg_rx.try_recv() {
            if self.bg_path_loaded.as_deref() != Some(resp_path.as_str()) {
                continue;
            }
            match result {
                Ok((display, blur_base)) => {
                    self.bg_source = Some((resp_path, display, blur_base));
                    self.bg_blur_applied = -1;
                }
                Err(_) => {
                    self.bg_source = None;
                    self.bg_texture = None;
                    self.bg_blur_applied = -1;
                }
            }
        }

        // Apply blur in real time (~1-2 ms) using a 3-pass separable box blur on `blur_base`.
        if let Some((_, display, blur_base)) = &self.bg_source
            && self.bg_blur_applied != blur_q
        {
            self.bg_blur_applied = blur_q;
            let color = if blur_q == 0 {
                let size = [display.width() as usize, display.height() as usize];
                egui::ColorImage::from_rgba_unmultiplied(size, display.as_raw())
            } else {
                let req_blur = blur_q as f32 / 2.0;
                // Scale radius proportionally to the 320px blur buffer so it visually matches full-res blur.
                let radius = ((req_blur * 0.45).round() as usize).clamp(1, 18);
                let blurred = fast_box_blur_rgba(blur_base, radius);
                let size = [blurred.width() as usize, blurred.height() as usize];
                egui::ColorImage::from_rgba_unmultiplied(size, blurred.as_raw())
            };
            if let Some(tex) = &mut self.bg_texture {
                tex.set(color, egui::TextureOptions::LINEAR);
            } else {
                self.bg_texture =
                    Some(ctx.load_texture("blaze-custom-bg", color, egui::TextureOptions::LINEAR));
            }
        }
    }

    fn sync_skin(&mut self, ctx: &egui::Context) {
        let uuid = match &self.state.account {
            Account::SignedIn { uuid, .. } => Some(uuid.clone()),
            _ => None,
        };

        if uuid != self.skin_request {
            self.skin_request = uuid.clone();
            self.skin_texture = None;
            if let Some(uuid) = uuid {
                // The profile id is a 32-character hexadecimal UUID. Keep the
                // URL path constrained even though it comes from the server.
                let id: String = uuid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
                if id.len() == 32 {
                    let sender = self.skin_tx.clone();
                    std::thread::spawn(move || {
                        let result =
                            crate::catalog_images::shared_blocking_client().and_then(|client| {
                                client
                                    .get(format!("https://mc-heads.net/avatar/{id}/64"))
                                    .send()
                                    .and_then(|r| r.error_for_status())
                                    .and_then(|r| r.bytes())
                                    .map(|bytes| bytes.to_vec())
                                    .map_err(|error| error.to_string())
                            });
                        let _ = sender.send((uuid, result));
                    });
                }
            }
        }

        while let Ok((uuid, result)) = self.skin_rx.try_recv() {
            if self.skin_request.as_deref() != Some(uuid.as_str()) {
                continue;
            }
            if let Ok(bytes) = result {
                if let Ok(image) = image::load_from_memory(&bytes) {
                    let mut rgba = image.to_rgba8();
                    round_icon_corners(&mut rgba);
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                    self.skin_texture = Some((
                        uuid,
                        ctx.load_texture("player-skin-head", color, egui::TextureOptions::NEAREST),
                    ));
                }
            }
        }
    }

    fn sync_catalog_search(&mut self, ctx: &egui::Context) {
        if self.state.screen != Screen::Content {
            return;
        }
        let Some(due) = self.state.catalog_search_due else {
            return;
        };
        let now = Instant::now();
        if now < due {
            ctx.request_repaint_after(due.duration_since(now));
            return;
        }

        self.state.catalog_search_due = None;
        self.state.catalog_request_id = self.state.catalog_request_id.wrapping_add(1).max(1);
        let request_id = self.state.catalog_request_id;
        self.state.catalog_active_request_id = request_id;
        self.state.catalog_loading = true;
        self.state.catalog_error = None;

        let provider = match self.state.catalog_provider.as_str() {
            "curseforge" => CatalogProvider::CurseForge,
            "custom" => CatalogProvider::Custom,
            "custom-mine" => CatalogProvider::CustomMine,
            "horizon" => CatalogProvider::Horizon,
            _ => CatalogProvider::Modrinth,
        };
        self.core.send(Command::SearchCatalog {
            request_id,
            request: CatalogSearchRequest {
                provider,
                kind: self.state.catalog_kind.clone(),
                query: self.state.catalog_search.trim().to_owned(),
                game_version: self.state.catalog_game_version.trim().to_owned(),
                loader: self.state.catalog_loader.clone(),
                environment: self.state.catalog_environment.clone(),
                account: match &self.state.account {
                    Account::SignedIn { name, .. } | Account::Offline { name, .. } => name.clone(),
                    _ => self.state.settings.offline_username.clone(),
                },
                limit: self.state.catalog_page_size.clamp(5, 100),
                offset: self
                    .state
                    .catalog_page
                    .saturating_mul(self.state.catalog_page_size.clamp(5, 100)),
                sort: self.state.catalog_sort.clone(),
            },
        });
    }

    fn show_downloads_button(&self, ui: &mut egui::Ui) {
        let tasks = self.core.download_tasks();
        let active = !tasks.is_empty();
        if active {
            ui.ctx().request_repaint_after(Duration::from_millis(120));
        }
        let size = egui::vec2(34.0, 34.0);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        let accent = theme::accent();
        let bg = if active {
            accent.gamma_multiply(if response.hovered() { 0.24 } else { 0.16 })
        } else if response.hovered() {
            theme::SURFACE_HI
        } else {
            theme::SURFACE_HI.gamma_multiply(0.55)
        };
        let border = if active {
            accent.gamma_multiply(0.55)
        } else {
            theme::SURFACE_HI
        };
        let painter = ui.painter();
        painter.rect_filled(rect, egui::CornerRadius::same(theme::RADIUS_CONTROL), bg);
        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(theme::RADIUS_CONTROL),
            egui::Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );

        let icon_color = if active { accent } else { theme::TEXT_MUTED };
        let c = rect.center();
        let stroke = egui::Stroke::new(1.7, icon_color);
        painter.line_segment(
            [egui::pos2(c.x, c.y - 7.0), egui::pos2(c.x, c.y + 3.0)],
            stroke,
        );
        painter.line_segment(
            [egui::pos2(c.x - 4.0, c.y - 1.0), egui::pos2(c.x, c.y + 3.5)],
            stroke,
        );
        painter.line_segment(
            [egui::pos2(c.x + 4.0, c.y - 1.0), egui::pos2(c.x, c.y + 3.5)],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(c.x - 6.0, c.y + 6.5),
                egui::pos2(c.x + 6.0, c.y + 6.5),
            ],
            stroke,
        );

        if active {
            let mut total = 0u64;
            let mut done = 0u64;
            for task in &tasks {
                total += task
                    .progress
                    .files_total
                    .load(std::sync::atomic::Ordering::Relaxed);
                done += task
                    .progress
                    .files_done
                    .load(std::sync::atomic::Ordering::Relaxed);
            }
            let frac = if total > 0 {
                (done as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let bar_rect = egui::Rect::from_min_max(
                egui::pos2(rect.left() + 4.0, rect.bottom() - 3.5),
                egui::pos2(
                    rect.left() + 4.0 + (rect.width() - 8.0) * frac,
                    rect.bottom() - 1.5,
                ),
            );
            painter.rect_filled(bar_rect, egui::CornerRadius::same(1), accent);

            let badge_center = egui::pos2(rect.right() - 5.0, rect.top() + 5.0);
            painter.circle_filled(badge_center, 7.0, accent);
            painter.text(
                badge_center,
                egui::Align2::CENTER_CENTER,
                tasks.len().to_string(),
                egui::FontId::proportional(9.5),
                egui::Color32::BLACK,
            );
        }

        let response = response.on_hover_text(crate::i18n::tr("downloads.title"));
        egui::Popup::menu(&response)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(360.0);
                ui.horizontal(|ui| {
                    ui.heading(crate::i18n::tr("downloads.title"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if active {
                            ui.label(egui::RichText::new(tasks.len().to_string()).weak());
                        }
                    });
                });
                ui.separator();
                if tasks.is_empty() {
                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(crate::i18n::tr("downloads.empty")).weak());
                    ui.add_space(6.0);
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for task in &tasks {
                                let is_import = task.title.starts_with("Importing ");
                                let task_title = localized_download_title(&task.title);
                                let stage_label = task
                                    .stage
                                    .as_deref()
                                    .map(localized_download_stage)
                                    .unwrap_or_else(|| {
                                        if is_import {
                                            crate::i18n::tr("downloads.default_copying_instances")
                                        } else {
                                            crate::i18n::tr("downloads.default_downloading_files")
                                        }
                                    });
                                ui.horizontal(|row| {
                                    row.spacing_mut().item_spacing.x = 8.0;
                                    let cancel_width = 86.0;
                                    let title_width =
                                        (row.available_width() - cancel_width - 8.0).max(120.0);
                                    row.allocate_ui_with_layout(
                                        egui::vec2(title_width, 0.0),
                                        egui::Layout::top_down(egui::Align::Min),
                                        |title| {
                                            // Force the title column to a fixed width so the
                                            // cancel button always aligns at the same x.
                                            title.set_min_width(title_width);
                                            ui::wrap_elided_label(
                                                title,
                                                &task_title,
                                                13.5,
                                                true,
                                                Some(theme::accent()),
                                                title_width,
                                                3,
                                            );
                                        },
                                    );
                                    if task.can_cancel {
                                        if row
                                            .add(
                                                theme::neutral(crate::i18n::tr("common.cancel"))
                                                    .corner_radius(egui::CornerRadius::same(
                                                        theme::RADIUS_BADGE,
                                                    ))
                                                    .min_size(egui::vec2(cancel_width, 34.0)),
                                            )
                                            .on_hover_text(crate::i18n::tr(
                                                "downloads.cancel_download",
                                            ))
                                            .clicked()
                                        {
                                            self.core.send(Command::CancelDownloadTask(task.id));
                                        }
                                    }
                                });
                                let item_unit = if is_import {
                                    crate::i18n::tr("downloads.unit_instances")
                                } else {
                                    crate::i18n::tr("downloads.unit_files")
                                };
                                draw_progress_row(
                                    ui,
                                    &stage_label,
                                    &task.progress,
                                    !is_import,
                                    false,
                                    &item_unit,
                                    false,
                                );
                                ui.add_space(8.0);
                            }
                        });
                    if self.state.busy() {
                        ui.separator();
                        if ui.button(crate::i18n::tr("home.cancel")).clicked() {
                            self.core.send(Command::CancelJob);
                        }
                    }
                }
            });
    }
}

fn draw_progress_row(
    ui: &mut egui::Ui,
    label: &str,
    progress: &stl_core::Progress,
    active: bool,
    complete: bool,
    item_unit: &str,
    per_item_bytes: bool,
) {
    let files_done = progress.files_done.load(Ordering::Relaxed);
    let files_total = progress.files_total.load(Ordering::Relaxed);
    let bytes_done = progress.bytes_done.load(Ordering::Relaxed);
    let bytes_total = progress.bytes_total.load(Ordering::Relaxed);

    ui.label(egui::RichText::new(label).strong());
    let fraction = if complete {
        Some(1.0)
    } else if per_item_bytes && files_total > 0 && bytes_total > 0 {
        let current_item = (bytes_done as f32 / bytes_total as f32).clamp(0.0, 1.0);
        Some(((files_done as f32 + current_item) / files_total as f32).clamp(0.0, 1.0))
    } else if bytes_total > 0 {
        Some((bytes_done as f32 / bytes_total as f32).clamp(0.0, 1.0))
    } else if files_total > 0 {
        // Many metadata/CDN downloads do not publish a file size. In that case,
        // keep the bar useful by tracking completed files instead of showing an
        // endless indeterminate spinner while the file counter is advancing.
        Some((files_done as f32 / files_total as f32).clamp(0.0, 1.0))
    } else if active {
        None
    } else {
        None
    };

    if let Some(fraction) = fraction {
        ui.add(egui::ProgressBar::new(fraction).show_percentage());
    } else if active {
        ui.add(egui::ProgressBar::new(0.0).animate(true));
    } else {
        ui.add(egui::ProgressBar::new(0.0));
    }

    if files_total > 0 {
        let detail = if bytes_total > 0 {
            format!(
                "{files_done}/{files_total} · {:.1}/{:.1} MB",
                bytes_done as f64 / 1_048_576.0,
                bytes_total as f64 / 1_048_576.0
            )
        } else {
            format!("{files_done}/{files_total} {item_unit}")
        };
        ui.label(egui::RichText::new(detail).small().weak());
    } else if complete {
        ui.label(
            egui::RichText::new(crate::i18n::tr("downloads.complete"))
                .small()
                .weak(),
        );
    } else if active {
        ui.label(
            egui::RichText::new(crate::i18n::tr("downloads.preparing"))
                .small()
                .weak(),
        );
    } else {
        ui.label(
            egui::RichText::new(crate::i18n::tr("downloads.waiting"))
                .small()
                .weak(),
        );
    }
}

fn localized_download_stage(stage: &str) -> String {
    let key = match stage {
        "Fetching modpack versions" => "downloads.stage_fetching_versions",
        "Downloading modpack archive" => "downloads.stage_downloading_archive",
        "Installing modpack & downloading mods…" => "downloads.stage_installing_modpack",
        "Saving modpack icon…" => "downloads.stage_saving_icon",
        "Applying modpack overrides" => "downloads.stage_applying_overrides",
        "Reading CurseForge manifest" => "downloads.stage_reading_manifest",
        "Resolving mod files metadata" => "downloads.stage_resolving_metadata",
        "Downloading modpack files" => "downloads.stage_downloading_files",
        "Installing Minecraft and mod loader" => "downloads.stage_installing_minecraft",
        "Downloading season mods and configuration" => "downloads.stage_downloading_season",
        "Downloading season icon" => "downloads.stage_downloading_season_icon",
        "Finishing season setup" => "downloads.stage_finishing_season",
        other => return other.to_owned(),
    };
    crate::i18n::tr(key)
}

fn localized_download_title(title: &str) -> String {
    if let Some(name) = title.strip_prefix("Installing season · ") {
        return crate::i18n::tr("downloads.task_installing_season").replace("{name}", name);
    }
    if let Some(name) = title.strip_prefix("Installing modpack · ") {
        return crate::i18n::tr("downloads.task_installing_modpack").replace("{name}", name);
    }
    if let Some(id) = title.strip_prefix("Repairing Minecraft · ") {
        return crate::i18n::tr("downloads.task_repairing_minecraft").replace("{name}", id);
    }
    if let Some(id) = title.strip_prefix("Preparing Minecraft · ") {
        return crate::i18n::tr("downloads.task_preparing_minecraft").replace("{name}", id);
    }
    if let Some(rest) = title.strip_prefix("Importing ")
        && let Some(count) = rest.strip_suffix(" instance(s)")
    {
        return crate::i18n::tr("downloads.task_importing_instances").replace("{count}", count);
    }
    if let Some(name) = title.strip_prefix("Installing ") {
        return crate::i18n::tr("downloads.task_installing").replace("{name}", name);
    }
    title.to_owned()
}

#[derive(Clone, Copy)]
enum SidebarGlyph {
    Home,
    Content,
    Settings,
    Add,
}

#[derive(Clone, Copy)]
enum WindowControl {
    Minimize,
    Maximize,
    Close,
}

fn paint_sidebar_glyph(
    painter: &egui::Painter,
    rect: egui::Rect,
    glyph: SidebarGlyph,
    color: egui::Color32,
) {
    let center = rect.center();
    let stroke = egui::Stroke::new(2.0, color);

    match glyph {
        SidebarGlyph::Home => {
            let roof_top = egui::pos2(center.x, rect.top() + 9.0);
            let roof_left = egui::pos2(rect.left() + 10.0, center.y - 1.0);
            let roof_right = egui::pos2(rect.right() - 10.0, center.y - 1.0);
            painter.line_segment([roof_top, roof_left], stroke);
            painter.line_segment([roof_top, roof_right], stroke);
            painter.line_segment(
                [
                    egui::pos2(rect.left() + 13.0, center.y - 2.0),
                    egui::pos2(rect.left() + 13.0, rect.bottom() - 9.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(rect.right() - 13.0, center.y - 2.0),
                    egui::pos2(rect.right() - 13.0, rect.bottom() - 9.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(rect.left() + 13.0, rect.bottom() - 9.0),
                    egui::pos2(rect.right() - 13.0, rect.bottom() - 9.0),
                ],
                stroke,
            );
            painter.rect_stroke(
                egui::Rect::from_min_max(
                    egui::pos2(center.x - 3.0, center.y + 4.0),
                    egui::pos2(center.x + 3.0, rect.bottom() - 9.0),
                ),
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        SidebarGlyph::Content => {
            painter.circle_stroke(center, 9.0, stroke);
            painter.circle_filled(center, 2.0, color);
            painter.line_segment(
                [
                    egui::pos2(center.x + 1.0, center.y - 1.0),
                    egui::pos2(center.x + 7.0, center.y - 7.0),
                ],
                egui::Stroke::new(2.4, color),
            );
            painter.line_segment(
                [
                    egui::pos2(center.x + 7.0, center.y - 7.0),
                    egui::pos2(center.x + 5.0, center.y - 1.0),
                ],
                stroke,
            );
        }
        SidebarGlyph::Settings => {
            let outer = 10.0;
            let inner = 6.8;
            for index in 0..8 {
                let angle = std::f32::consts::TAU * index as f32 / 8.0;
                let direction = egui::vec2(angle.cos(), angle.sin());
                painter.line_segment(
                    [center + direction * inner, center + direction * outer],
                    stroke,
                );
            }
            painter.circle_stroke(center, 7.0, stroke);
            painter.circle_filled(center, 2.5, color);
        }
        SidebarGlyph::Add => {
            painter.line_segment(
                [
                    egui::pos2(center.x - 8.0, center.y),
                    egui::pos2(center.x + 8.0, center.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(center.x, center.y - 8.0),
                    egui::pos2(center.x, center.y + 8.0),
                ],
                stroke,
            );
        }
    }
}

fn sidebar_icon_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    glyph: SidebarGlyph,
    expanded: bool,
    sidebar_width: f32,
) -> egui::Response {
    // Always allocate the full rail width, but keep the icon in the fixed
    // left-hand slot. Expanding the rail only reveals the label area; it must
    // never change the icon's horizontal origin.
    let row_width = sidebar_width.max(SIDEBAR_ICON_SIZE);
    let (row_rect, response) = ui.allocate_exact_size(
        egui::vec2(row_width, SIDEBAR_ICON_SIZE),
        egui::Sense::click(),
    );
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(row_rect.left(), row_rect.top()),
        egui::vec2(SIDEBAR_ICON_SIZE, SIDEBAR_ICON_SIZE),
    );
    let hover_t = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.14,
    );
    let sel_t = theme::anim_bool(ui.ctx(), response.id.with("sel"), selected, 0.16);
    let fill = if sel_t > 0.01 {
        theme::accent().gamma_multiply(0.22 * sel_t)
    } else if hover_t > 0.01 {
        theme::SURFACE_HI.gamma_multiply(hover_t)
    } else {
        egui::Color32::TRANSPARENT
    };
    let active_t = hover_t.max(sel_t);
    let color = egui::Color32::from_rgb(
        (UI_MUTED.r() as f32 + (theme::accent().r() as f32 - UI_MUTED.r() as f32) * active_t) as u8,
        (UI_MUTED.g() as f32 + (theme::accent().g() as f32 - UI_MUTED.g() as f32) * active_t) as u8,
        (UI_MUTED.b() as f32 + (theme::accent().b() as f32 - UI_MUTED.b() as f32) * active_t) as u8,
    );
    ui.painter()
        .rect_filled(row_rect, egui::CornerRadius::same(8), fill);
    if sel_t > 0.02 {
        let bar_h = 20.0 * sel_t;
        let bar = egui::Rect::from_center_size(
            egui::pos2(row_rect.left() + 1.5, row_rect.center().y),
            egui::vec2(3.0, bar_h),
        );
        ui.painter()
            .rect_filled(bar, egui::CornerRadius::same(2), theme::accent());
    }
    ui.painter()
        .circle_filled(icon_rect.center(), SIDEBAR_ICON_SIZE * 0.46, fill);
    paint_sidebar_glyph(ui.painter(), icon_rect, glyph, color);
    if expanded {
        ui.painter().text(
            egui::pos2(icon_rect.right() + 10.0, row_rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(14.0),
            if selected { theme::accent() } else { UI_MUTED },
        );
    }
    response.on_hover_text(label)
}

fn sidebar_instance_icon(
    ui: &mut egui::Ui,
    instance: &stl_core::Instance,
    size: f32,
    selected: bool,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    paint_sidebar_instance_icon(ui, rect, instance, size, selected, response.hovered());
    response.on_hover_text(&instance.name)
}

/// Expanded sidebar row: highlights the full row on hover/selection like the
/// Home and Content navigation buttons and keeps the whole row clickable.
fn sidebar_instance_row(
    ui: &mut egui::Ui,
    instance: &stl_core::Instance,
    selected: bool,
) -> egui::Response {
    let row_width = ui.available_width().max(SIDEBAR_ICON_SIZE);
    let (row_rect, response) = ui.allocate_exact_size(
        egui::vec2(row_width, SIDEBAR_ICON_SIZE),
        egui::Sense::click(),
    );
    let hover_t = theme::anim_bool(
        ui.ctx(),
        response.id.with("hover"),
        response.hovered(),
        0.14,
    );
    let sel_t = theme::anim_bool(ui.ctx(), response.id.with("sel"), selected, 0.16);
    let fill = if sel_t > 0.01 {
        theme::accent().gamma_multiply(0.22 * sel_t)
    } else if hover_t > 0.01 {
        theme::SURFACE_HI.gamma_multiply(hover_t)
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(row_rect, egui::CornerRadius::same(8), fill);
    if sel_t > 0.02 {
        let bar = egui::Rect::from_center_size(
            egui::pos2(row_rect.left() + 1.5, row_rect.center().y),
            egui::vec2(3.0, 20.0 * sel_t),
        );
        ui.painter()
            .rect_filled(bar, egui::CornerRadius::same(2), theme::accent());
    }

    let icon_rect = egui::Rect::from_min_size(
        row_rect.min,
        egui::vec2(SIDEBAR_ICON_SIZE, SIDEBAR_ICON_SIZE),
    );
    // The full-row highlight already communicates hover; keep the icon tile
    // itself steady so it blends into the highlighted row like Home/Content.
    paint_sidebar_instance_icon(ui, icon_rect, instance, SIDEBAR_ICON_SIZE, selected, false);

    let name_left = icon_rect.right() + 10.0;
    let name_right = row_rect.right() - 8.0;
    let name_width = (name_right - name_left).max(40.0);
    let name_rect = egui::Rect::from_min_size(
        egui::pos2(name_left, row_rect.top()),
        egui::vec2(name_width, row_rect.height()),
    );
    let name_color = if selected { theme::accent() } else { UI_MUTED };
    let galley = ui::wrap_galley(
        ui,
        &instance.name,
        14.0,
        selected,
        Some(name_color),
        name_width,
        2,
    );
    ui.painter().with_clip_rect(name_rect).galley(
        egui::pos2(name_left, row_rect.center().y - galley.size().y * 0.5),
        galley,
        name_color,
    );
    response.on_hover_text(&instance.name)
}

fn paint_sidebar_instance_icon(
    ui: &egui::Ui,
    rect: egui::Rect,
    instance: &stl_core::Instance,
    size: f32,
    selected: bool,
    hovered: bool,
) {
    let rounding = egui::CornerRadius::same(10);
    let background = if selected {
        theme::accent().gamma_multiply(0.18)
    } else if hovered {
        theme::SURFACE_HI.gamma_multiply(1.06)
    } else {
        theme::SURFACE_HI
    };

    ui.painter().rect_filled(rect, rounding, background);

    if let Some(path) = instance.icon_path.as_ref() {
        let texture_id = ui.scope_id().with((
            "sidebar-instance-icon",
            path.display().to_string(),
            size as u32,
        ));
        let mut texture = ui
            .ctx()
            .data_mut(|data| data.get_temp::<egui::TextureHandle>(texture_id));

        if texture.is_none() {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(decoded) = image::load_from_memory(&bytes) {
                    let decoded = decoded.to_rgba8();
                    let side = decoded.width().min(decoded.height());
                    if side > 0 {
                        let left = (decoded.width() - side) / 2;
                        let top = (decoded.height() - side) / 2;
                        let square =
                            image::imageops::crop_imm(&decoded, left, top, side, side).to_image();
                        let mut square = image::imageops::resize(
                            &square,
                            128,
                            128,
                            image::imageops::FilterType::Lanczos3,
                        );
                        round_icon_corners(&mut square);

                        let image_size = [128, 128];
                        let color =
                            egui::ColorImage::from_rgba_unmultiplied(image_size, square.as_raw());
                        let loaded = ui.ctx().load_texture(
                            format!("sidebar-instance:{}", path.display()),
                            color,
                            egui::TextureOptions::LINEAR,
                        );
                        ui.ctx()
                            .data_mut(|data| data.insert_temp(texture_id, loaded.clone()));
                        texture = Some(loaded);
                    }
                }
            }
        }

        if let Some(texture) = texture {
            ui.painter().image(
                texture.id(),
                rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            crate::loader_icons::paint_default_instance_icon(
                ui.painter(),
                rect,
                instance.loader.kind(),
            );
        }
    } else {
        crate::loader_icons::paint_default_instance_icon(
            ui.painter(),
            rect,
            instance.loader.kind(),
        );
    }

    if hovered && !selected {
        ui.painter()
            .rect_filled(rect, rounding, egui::Color32::from_white_alpha(9));
    }

    let border = if selected {
        theme::accent()
    } else if hovered {
        UI_MUTED.gamma_multiply(0.7)
    } else {
        theme::SURFACE_HI
    };
    ui.painter().rect_stroke(
        rect,
        rounding,
        egui::Stroke::new(if selected { 1.8 } else { 1.0 }, border),
        egui::StrokeKind::Inside,
    );
}

pub(crate) fn profile_avatar(ui: &mut egui::Ui, skin: Option<&egui::TextureHandle>, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let rounding = egui::CornerRadius::same(8);
    ui.painter().rect_filled(rect, rounding, theme::SURFACE_HI);

    if let Some(texture) = skin {
        ui.painter().image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else {
        let center = rect.center();
        let color = UI_MUTED;
        ui.painter().circle_stroke(
            egui::pos2(center.x, rect.top() + size * 0.36),
            size * 0.16,
            egui::Stroke::new(1.8, color),
        );
        let shoulder_left = egui::pos2(center.x - size * 0.25, rect.bottom() - size * 0.12);
        let shoulder_center = egui::pos2(center.x, center.y + size * 0.08);
        let shoulder_right = egui::pos2(center.x + size * 0.25, rect.bottom() - size * 0.12);
        let body_stroke = egui::Stroke::new(1.8, color);
        ui.painter()
            .line_segment([shoulder_left, shoulder_center], body_stroke);
        ui.painter()
            .line_segment([shoulder_center, shoulder_right], body_stroke);
    }

    ui.painter().rect_stroke(
        rect,
        rounding,
        egui::Stroke::new(1.0, theme::SURFACE_HI),
        egui::StrokeKind::Inside,
    );
}

fn window_controls(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.x = 4.0;
    let maximized = ui.input(|input| input.viewport().maximized.unwrap_or(false));

    // In a right-to-left row, the first control is the rightmost one.
    window_control_button(ui, WindowControl::Close, maximized);
    window_control_button(ui, WindowControl::Maximize, maximized);
    window_control_button(ui, WindowControl::Minimize, maximized);
}

fn window_control_button(ui: &mut egui::Ui, control: WindowControl, maximized: bool) {
    let size = egui::vec2(38.0, 32.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());

    let close_hovered = matches!(control, WindowControl::Close) && response.hovered();
    let fill = if close_hovered {
        egui::Color32::from_rgb(190, 55, 60)
    } else if response.hovered() {
        theme::SURFACE_HI
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(rect.shrink(2.0), egui::CornerRadius::same(8), fill);

    let center = rect.center();
    let stroke = egui::Stroke::new(1.6, ui.visuals().text_color());

    match control {
        WindowControl::Minimize => {
            ui.painter().line_segment(
                [
                    center + egui::vec2(-5.0, 4.0),
                    center + egui::vec2(5.0, 4.0),
                ],
                stroke,
            );
        }
        WindowControl::Maximize if maximized => {
            let back =
                egui::Rect::from_center_size(center + egui::vec2(-1.5, 1.5), egui::vec2(10.0, 9.0));
            let front =
                egui::Rect::from_center_size(center + egui::vec2(2.0, -2.0), egui::vec2(10.0, 9.0));
            ui.painter().rect_stroke(
                back,
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
            ui.painter().rect_stroke(
                front,
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        WindowControl::Maximize => {
            let square = egui::Rect::from_center_size(center, egui::vec2(12.0, 11.0));
            ui.painter().rect_stroke(
                square,
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        WindowControl::Close => {
            ui.painter().line_segment(
                [
                    center + egui::vec2(-4.5, -4.5),
                    center + egui::vec2(4.5, 4.5),
                ],
                stroke,
            );
            ui.painter().line_segment(
                [
                    center + egui::vec2(4.5, -4.5),
                    center + egui::vec2(-4.5, 4.5),
                ],
                stroke,
            );
        }
    }

    if response.clicked() {
        let command = match control {
            WindowControl::Minimize => egui::ViewportCommand::Minimized(true),
            WindowControl::Maximize => egui::ViewportCommand::Maximized(!maximized),
            WindowControl::Close => egui::ViewportCommand::Close,
        };
        ui.ctx().send_viewport_cmd(command);
    }
}

fn handle_window_resize(ui: &mut egui::Ui) {
    let rect = ui.max_rect();
    let edge = 6.0;
    let corner = 10.0;
    let left = rect.left();
    let right = rect.right();
    let top = rect.top();
    let bottom = rect.bottom();

    let handles = [
        (
            egui::ResizeDirection::NorthWest,
            egui::Rect::from_min_max(
                egui::pos2(left, top),
                egui::pos2(left + corner, top + corner),
            ),
        ),
        (
            egui::ResizeDirection::NorthEast,
            egui::Rect::from_min_max(
                egui::pos2(right - corner, top),
                egui::pos2(right, top + corner),
            ),
        ),
        (
            egui::ResizeDirection::SouthWest,
            egui::Rect::from_min_max(
                egui::pos2(left, bottom - corner),
                egui::pos2(left + corner, bottom),
            ),
        ),
        (
            egui::ResizeDirection::SouthEast,
            egui::Rect::from_min_max(
                egui::pos2(right - corner, bottom - corner),
                egui::pos2(right, bottom),
            ),
        ),
        (
            egui::ResizeDirection::North,
            egui::Rect::from_min_max(
                egui::pos2(left + corner, top),
                egui::pos2(right - corner, top + edge),
            ),
        ),
        (
            egui::ResizeDirection::South,
            egui::Rect::from_min_max(
                egui::pos2(left + corner, bottom - edge),
                egui::pos2(right - corner, bottom),
            ),
        ),
        (
            egui::ResizeDirection::West,
            egui::Rect::from_min_max(
                egui::pos2(left, top + corner),
                egui::pos2(left + edge, bottom - corner),
            ),
        ),
        (
            egui::ResizeDirection::East,
            egui::Rect::from_min_max(
                egui::pos2(right - edge, top + corner),
                egui::pos2(right, bottom - corner),
            ),
        ),
    ];

    for (index, (direction, handle_rect)) in handles.into_iter().enumerate() {
        let handle_id = ui.scope_id().with(("blaze-window-resize", index));
        let response = ui.interact(handle_rect, handle_id, egui::Sense::drag());
        if response.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
        }
    }
}

fn sidebar(ui: &mut egui::Ui, state: &State, sidebar_width: f32) -> Option<SidebarAction> {
    let mut action = None;
    let expanded = sidebar_width >= 150.0;
    let sidebar_height = ui.available_height();

    ui.set_min_width(sidebar_width);
    ui.set_max_width(sidebar_width);

    ui.allocate_ui_with_layout(
        egui::vec2(sidebar_width, sidebar_height),
        egui::Layout::top_down(egui::Align::Min),
        |rail| {
            rail.spacing_mut().item_spacing = egui::Vec2::ZERO;

            let home_label = crate::i18n::tr("nav.home");

            if sidebar_icon_button(
                rail,
                &home_label,
                state.screen == Screen::Instances,
                SidebarGlyph::Home,
                expanded,
                sidebar_width,
            )
            .clicked()
            {
                action = Some(SidebarAction::Screen(Screen::Instances));
            }

            rail.add_space(SIDEBAR_ITEM_GAP);

            if sidebar_icon_button(
                rail,
                &crate::i18n::tr("nav.content"),
                state.screen == Screen::Content,
                SidebarGlyph::Content,
                expanded,
                sidebar_width,
            )
            .clicked()
            {
                action = Some(SidebarAction::Screen(Screen::Content));
            }

            rail.add_space(SIDEBAR_ITEM_GAP);

            // Reserve a fixed footer and generous bottom padding. The icon list
            // gets only the remaining height and can scroll independently.
            let footer_height = SIDEBAR_ICON_SIZE + SIDEBAR_ITEM_GAP + SIDEBAR_BOTTOM_INSET;
            let instances_height = (rail.available_height() - footer_height).max(0.0);

            rail.allocate_ui_with_layout(
                egui::vec2(sidebar_width, instances_height),
                egui::Layout::top_down(egui::Align::Min),
                |list_ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("sidebar-instance-icons")
                        .max_height(instances_height)
                        .auto_shrink([false, false])
                        .show(list_ui, |list_ui| {
                            // Keep the instance icon column anchored to the same
                            // left edge as Home and Content while the rail grows.
                            list_ui.vertical(|list_ui| {
                                for instance in &state.instances {
                                    let selected = state.screen == Screen::InstanceDetails
                                        && state.selected_instance.as_deref()
                                            == Some(instance.id.as_str());

                                    let clicked = if expanded {
                                        sidebar_instance_row(list_ui, instance, selected).clicked()
                                    } else {
                                        let mut clicked = false;
                                        list_ui.horizontal(|item_row| {
                                            clicked = sidebar_instance_icon(
                                                item_row,
                                                instance,
                                                SIDEBAR_ICON_SIZE,
                                                selected,
                                            )
                                            .clicked();
                                        });
                                        clicked
                                    };
                                    if clicked {
                                        action = Some(SidebarAction::SelectInstance(
                                            instance.id.clone(),
                                        ));
                                    }
                                    list_ui.add_space(SIDEBAR_ITEM_GAP + 3.0);
                                }

                                let add_label = crate::i18n::tr("nav.new_instance");

                                if sidebar_icon_button(
                                    list_ui,
                                    &add_label,
                                    false,
                                    SidebarGlyph::Add,
                                    expanded,
                                    sidebar_width,
                                )
                                .clicked()
                                {
                                    action = Some(SidebarAction::NewInstance);
                                }
                            });
                        });
                },
            );

            rail.add_space(SIDEBAR_ITEM_GAP);

            let settings_label = crate::i18n::tr("nav.settings");

            if sidebar_icon_button(
                rail,
                &settings_label,
                state.settings_open,
                SidebarGlyph::Settings,
                expanded,
                sidebar_width,
            )
            .clicked()
            {
                action = Some(SidebarAction::Settings);
            }

            // Keep the settings button clear of the window/frame edge.
            rail.add_space(SIDEBAR_BOTTOM_INSET);
        },
    );

    action
}

fn paint_blaze_mark(painter: &egui::Painter, rect: egui::Rect, accent: egui::Color32) {
    let rounding = egui::CornerRadius::same((rect.width() * 0.24).round() as u8);
    let gold = egui::Color32::from_rgb(255, 204, 64);
    let deep_orange = egui::Color32::from_rgb(214, 88, 18);
    let eye_glow = egui::Color32::from_rgb(255, 246, 173);

    // Emblem backdrop with warm amber gradient border.
    painter.rect_filled(rect, rounding, egui::Color32::from_rgb(36, 22, 12));
    painter.rect_filled(rect, rounding, accent.gamma_multiply(0.18));
    painter.rect_stroke(
        rect,
        rounding,
        egui::Stroke::new(
            (rect.width() * 0.045).clamp(1.0, 2.2),
            accent.gamma_multiply(0.75),
        ),
        egui::StrokeKind::Inside,
    );

    let s = rect.width() / 32.0;
    let cx = rect.center().x;
    let cy = rect.center().y;

    // Outer floating Blaze rods (shorter, fiery deep orange).
    for dir in [-1.0_f32, 1.0_f32] {
        let rod = egui::Rect::from_center_size(
            egui::pos2(cx + dir * 10.6 * s, cy + 2.2 * s),
            egui::vec2(2.6 * s, 9.6 * s),
        );
        painter.rect_filled(
            rod,
            egui::CornerRadius::same((1.2 * s).max(1.0) as u8),
            deep_orange,
        );
    }

    // Inner floating Blaze rods (taller, blazing gold-orange).
    for dir in [-1.0_f32, 1.0_f32] {
        let rod = egui::Rect::from_center_size(
            egui::pos2(cx + dir * 7.2 * s, cy - 0.8 * s),
            egui::vec2(2.6 * s, 13.0 * s),
        );
        painter.rect_filled(
            rod,
            egui::CornerRadius::same((1.2 * s).max(1.0) as u8),
            gold,
        );
    }

    // Minimalist Minecraft Blaze (Ifrit) head core.
    let head =
        egui::Rect::from_center_size(egui::pos2(cx, cy - 0.2 * s), egui::vec2(10.6 * s, 10.6 * s));
    painter.rect_filled(
        head,
        egui::CornerRadius::same((2.0 * s).max(1.0) as u8),
        accent,
    );

    // Top golden highlight band on the Blaze head.
    let crown = egui::Rect::from_min_size(head.min, egui::vec2(head.width(), 3.2 * s));
    painter.rect_filled(
        crown,
        egui::CornerRadius::same((1.6 * s).max(1.0) as u8),
        gold,
    );

    // Subtle dark brow + glowing yellow Blaze eyes.
    let brow = egui::Rect::from_center_size(
        egui::pos2(cx, cy + 0.6 * s),
        egui::vec2(head.width() - 1.4 * s, 2.8 * s),
    );
    painter.rect_filled(
        brow,
        egui::CornerRadius::ZERO,
        egui::Color32::from_rgb(48, 22, 8),
    );
    for dir in [-1.0_f32, 1.0_f32] {
        let eye = egui::Rect::from_center_size(
            egui::pos2(cx + dir * 2.5 * s, cy + 0.6 * s),
            egui::vec2(2.7 * s, 2.0 * s),
        );
        painter.rect_filled(eye, egui::CornerRadius::same(1), eye_glow);
    }

    // Bottom ember chevron (subtle nod to "Blazing Fast").
    let ember = vec![
        egui::pos2(cx - 2.2 * s, head.bottom() + 2.0 * s),
        egui::pos2(cx + 2.2 * s, head.bottom() + 2.0 * s),
        egui::pos2(cx, head.bottom() + 5.2 * s),
    ];
    painter.add(egui::Shape::convex_polygon(ember, gold, egui::Stroke::NONE));
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Some(event) = self.core.try_event() {
            match &event {
                stl_core::Event::GameStarted { instance } => {
                    self.record_playtime(true);
                    self.active_playtime = Some(ActivePlaytime {
                        instance: instance.clone(),
                        last_saved: Instant::now(),
                    });
                }
                stl_core::Event::GameExited(_) => {
                    self.record_playtime(true);
                    self.active_playtime = None;
                }
                _ => {}
            }

            // Open the Microsoft verification page once for every fresh code.
            let verification_url = match &event {
                stl_core::Event::SignInCode { url, .. } => Some(url.clone()),
                _ => None,
            };
            let saved_instance = match &event {
                stl_core::Event::InstanceSaved(id) => Some(id.clone()),
                _ => None,
            };
            self.state.apply(event);
            theme::set_accent_rgb(self.state.settings.accent_color);
            theme::set_animations_enabled(self.state.settings.animations_enabled);
            if let Some(instance_id) = saved_instance
                && let Some(request) = self.state.catalog_pending_install.take()
            {
                self.state.catalog_next_install_request_id = self
                    .state
                    .catalog_next_install_request_id
                    .wrapping_add(1)
                    .max(1);
                self.core.send(Command::InstallCatalogAuto {
                    request_id: self.state.catalog_next_install_request_id,
                    instance: instance_id,
                    request,
                });
            }
            if let Some(url) = verification_url {
                ctx.open_url(egui::OpenUrl::new_tab(url));
            }
        }
        self.record_playtime(false);
        self.sync_skin(ctx);
        self.sync_background(ctx);
        self.sync_catalog_search(ctx);
        self.catalog_images.sync(ctx, &self.state);
        self.catalog_images.advance_animations(ctx, &self.state);
        if self.state.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.active_playtime.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        handle_window_resize(ui);

        // Rebuild the dark theme style only when the accent color changes.
        let current_accent = theme::accent_rgb();
        if self.applied_accent != Some(current_accent) {
            let mut style = self.base_style.clone();
            theme::configure(&mut style);
            ctx.set_style_of(egui::Theme::Dark, style);
            self.applied_accent = Some(current_accent);
        }

        let has_custom_bg = self.bg_texture.is_some();
        if let Some(bg_tex) = &self.bg_texture {
            let full_rect = ui.max_rect();
            let tex_size = bg_tex.resolution_vec2();
            if tex_size.x > 0.0
                && tex_size.y > 0.0
                && full_rect.width() > 0.0
                && full_rect.height() > 0.0
            {
                let target_aspect = full_rect.width() / full_rect.height();
                let img_aspect = tex_size.x / tex_size.y;
                let uv = if img_aspect > target_aspect {
                    let keep = (target_aspect / img_aspect).clamp(0.0, 1.0);
                    let pad = (1.0 - keep) * 0.5;
                    egui::Rect::from_min_max(egui::pos2(pad, 0.0), egui::pos2(1.0 - pad, 1.0))
                } else {
                    let keep = (img_aspect / target_aspect).clamp(0.0, 1.0);
                    let pad = (1.0 - keep) * 0.5;
                    egui::Rect::from_min_max(egui::pos2(0.0, pad), egui::pos2(1.0, 1.0 - pad))
                };
                ui.painter()
                    .image(bg_tex.id(), full_rect, uv, egui::Color32::WHITE);
                let dim = self.state.settings.background_dim.clamp(0.0, 0.90);
                if dim > 0.005 {
                    ui.painter().rect_filled(
                        full_rect,
                        egui::CornerRadius::ZERO,
                        egui::Color32::from_black_alpha((dim * 255.0).round() as u8),
                    );
                }
            }
        }
        let chrome_fill = if has_custom_bg {
            theme::SIDEBAR.gamma_multiply(0.82)
        } else {
            theme::SIDEBAR
        };

        let available_width = ui.available_width();
        let available_height = ui.available_height();
        if self.state.settings.ui_style == "prism" {
            self.prism_shell(ui, chrome_fill, available_width, available_height);
        } else {
            let topbar_height = 60.0;
            let body_height = (available_height - topbar_height).max(0.0);
            // Remove vertical gap so the left sidebar sits flush against the top bar.
            ui.spacing_mut().item_spacing.y = 0.0;

            // The brand is a window header, not part of the navigation sidebar.
            ui.allocate_ui_with_layout(
                egui::vec2(available_width, topbar_height),
                egui::Layout::top_down_justified(egui::Align::Min),
                |topbar| {
                    topbar.spacing_mut().item_spacing = egui::Vec2::ZERO;
                    let drag_rect = topbar.max_rect().shrink2(egui::vec2(12.0, 12.0));
                    let drag_id = topbar.scope_id().with("blaze-window-titlebar");
                    let drag_response =
                        topbar.interact(drag_rect, drag_id, egui::Sense::click_and_drag());
                    if drag_response.drag_started_by(egui::PointerButton::Primary) {
                        topbar
                            .ctx()
                            .send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    if drag_response.double_clicked() {
                        let maximized =
                            topbar.input(|input| input.viewport().maximized.unwrap_or(false));
                        topbar
                            .ctx()
                            .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                    }

                    egui::Frame::new()
                        .fill(chrome_fill)
                        .inner_margin(egui::Margin::symmetric(14, 10))
                        .show(topbar, |topbar| {
                            topbar.set_min_size(egui::vec2(
                                (available_width - 28.0).max(0.0),
                                (topbar_height - 20.0).max(0.0),
                            ));
                            topbar.horizontal_centered(|header| {
                                header.spacing_mut().item_spacing.x = 11.0;
                                let (logo_rect, _) = header.allocate_exact_size(
                                    egui::vec2(34.0, 34.0),
                                    egui::Sense::hover(),
                                );
                                paint_blaze_mark(header.painter(), logo_rect, theme::accent());
                                header.horizontal(|wordmark| {
                                    wordmark.spacing_mut().item_spacing.x = 6.0;
                                    wordmark.label(
                                        egui::RichText::new("BLAZE")
                                            .strong()
                                            .size(21.0)
                                            .color(egui::Color32::from_rgb(255, 246, 232)),
                                    );
                                    wordmark.label(
                                        egui::RichText::new("LAUNCHER")
                                            .strong()
                                            .size(10.0)
                                            .color(theme::accent()),
                                    );
                                    egui::Frame::new()
                                        .fill(theme::SURFACE_HI.gamma_multiply(0.7))
                                        .corner_radius(egui::CornerRadius::same(6))
                                        .inner_margin(egui::Margin::symmetric(6, 2))
                                        .show(wordmark, |badge| {
                                            badge.label(
                                                egui::RichText::new(format!(
                                                    "v{}",
                                                    env!("CARGO_PKG_VERSION")
                                                ))
                                                .size(10.0)
                                                .color(theme::TEXT_MUTED),
                                            );
                                        });
                                });

                                header.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |header| {
                                        window_controls(header);
                                        header.add_space(10.0);
                                        self.show_downloads_button(header);
                                        header.add_space(10.0);

                                        if let Some(running) = &self.state.running {
                                            let text = crate::i18n::tr("app.status_running")
                                                .replace(
                                                    "{name}",
                                                    self.state.instance_name(running),
                                                );
                                            egui::Frame::new()
                                                .fill(theme::accent().gamma_multiply(0.14))
                                                .stroke(egui::Stroke::new(
                                                    1.0,
                                                    theme::accent().gamma_multiply(0.35),
                                                ))
                                                .corner_radius(egui::CornerRadius::same(12))
                                                .inner_margin(egui::Margin::symmetric(10, 4))
                                                .show(header, |pill| {
                                                    ui::wrap_elided_label(
                                                        pill,
                                                        &text,
                                                        12.0,
                                                        true,
                                                        Some(theme::accent()),
                                                        250.0,
                                                        1,
                                                    );
                                                });
                                        } else if self.state.busy() {
                                            egui::Frame::new()
                                                .fill(theme::WARNING.gamma_multiply(0.14))
                                                .stroke(egui::Stroke::new(
                                                    1.0,
                                                    theme::WARNING.gamma_multiply(0.35),
                                                ))
                                                .corner_radius(egui::CornerRadius::same(12))
                                                .inner_margin(egui::Margin::symmetric(10, 4))
                                                .show(header, |pill| {
                                                    pill.label(
                                                        egui::RichText::new(format!(
                                                            "● {}",
                                                            crate::i18n::tr("status.installing")
                                                        ))
                                                        .size(12.0)
                                                        .strong()
                                                        .color(theme::WARNING),
                                                    );
                                                });
                                        }
                                    },
                                );
                            });
                        });
                },
            );

            // The narrow icon rail starts below the brand header.
            ui.allocate_ui_with_layout(
                egui::vec2(available_width, body_height),
                egui::Layout::left_to_right(egui::Align::Min),
                |root| {
                    root.spacing_mut().item_spacing.x = 0.0;

                    // `sidebar_width` is the complete visible rail width, including
                    // its 12 px inner margins. The workspace begins immediately after
                    // the resize grip, so no hidden width compensation is needed.
                    let max_sidebar_width = (available_width - 420.0).clamp(64.0, 320.0);
                    self.sidebar_width = self.sidebar_width.clamp(64.0, max_sidebar_width);
                    let sidebar_inner_width = (self.sidebar_width - 24.0).max(40.0);
                    let sidebar_response = root.allocate_ui_with_layout(
                        egui::vec2(self.sidebar_width, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |sidebar_ui| {
                            sidebar_ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                            egui::Frame::new()
                                .fill(chrome_fill)
                                .inner_margin(egui::Margin::symmetric(12, 8))
                                .show(sidebar_ui, |sidebar_content| {
                                    sidebar_content.set_min_height((body_height - 16.0).max(0.0));
                                    sidebar(sidebar_content, &self.state, sidebar_inner_width)
                                })
                                .inner
                        },
                    );

                    // A wide, stable drag target with a thin visual separator. The
                    // initial pointer position is captured once, avoiding jumps while
                    // the handle itself moves as the rail grows or shrinks.
                    let (resize_rect, resize_response) = root.allocate_exact_size(
                        egui::vec2(10.0, body_height),
                        egui::Sense::click_and_drag(),
                    );
                    if resize_response.drag_started() {
                        if let Some(pointer) = resize_response.interact_pointer_pos() {
                            self.sidebar_drag_start = Some((self.sidebar_width, pointer.x));
                        }
                    }
                    if resize_response.dragged() {
                        if let (Some((start_width, start_x)), Some(pointer)) = (
                            self.sidebar_drag_start,
                            resize_response.interact_pointer_pos(),
                        ) {
                            self.sidebar_width =
                                (start_width + pointer.x - start_x).clamp(64.0, max_sidebar_width);
                            root.ctx().request_repaint();
                        }
                    }
                    if resize_response.drag_stopped() {
                        self.sidebar_drag_start = None;
                    }
                    root.painter().rect_filled(
                        egui::Rect::from_center_size(
                            resize_rect.center(),
                            egui::vec2(1.5, (body_height - 16.0).max(0.0)),
                        ),
                        egui::CornerRadius::same(1),
                        if resize_response.hovered() || resize_response.dragged() {
                            theme::accent()
                        } else {
                            egui::Color32::from_rgb(43, 76, 59)
                        },
                    );
                    resize_response
                        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
                        .on_hover_text(crate::i18n::tr("app.tooltip_drag_sidebar"));

                    if let Some(action) = sidebar_response.inner {
                        match action {
                            SidebarAction::Screen(screen) => {
                                if self.state.catalog_return_screen.is_some() {
                                    self.state.catalog_return_screen = None;
                                    self.state.catalog_local_icon_path = None;
                                    self.state.catalog_selected_project = None;
                                }
                                self.state.screen = screen;
                            }
                            SidebarAction::Settings => {
                                if !self.state.settings_open {
                                    self.state.settings_snapshot =
                                        Some(self.state.settings.clone());
                                }
                                self.state.settings_open = true;
                            }
                            SidebarAction::SelectInstance(id) => {
                                self.state.catalog_return_screen = None;
                                self.state.catalog_local_icon_path = None;
                                if self.state.catalog_selected_project.is_some() {
                                    self.state.catalog_selected_project = None;
                                }
                                self.state.selected_instance = Some(id.clone());
                                self.state.selected_content_files.clear();
                                self.state.content_tab = "mods".into();
                                self.state.content_search.clear();
                                self.state.screen = Screen::InstanceDetails;
                                self.state.files_loading = true;
                                self.core.send(stl_core::Command::RefreshInstanceFiles(id));
                            }
                            SidebarAction::NewInstance => {
                                screens::editor::open_chooser(&mut self.state, &self.core);
                            }
                        }
                    }

                    let content_width = root.available_width();
                    root.allocate_ui_with_layout(
                        egui::vec2(content_width, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |content| {
                            content.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                            let prev_screen_id = egui::Id::unique("blaze-last-screen");
                            let switch_time_id = egui::Id::unique("blaze-screen-switch-time");
                            let screen_idx = match self.state.screen {
                                Screen::Instances => 0_u8,
                                Screen::InstanceDetails => 1,
                                Screen::Content => 2,
                                Screen::SignIn => 3,
                                Screen::Editor => 4,
                                Screen::Log => 5,
                            };
                            let now = content.ctx().input(|i| i.time);
                            let (last_idx, start) = content.ctx().data(|d| {
                                (
                                    d.get_temp::<u8>(prev_screen_id),
                                    d.get_temp::<f64>(switch_time_id).unwrap_or(now),
                                )
                            });
                            let start = if last_idx != Some(screen_idx) {
                                content.ctx().data_mut(|d| {
                                    d.insert_temp(prev_screen_id, screen_idx);
                                    d.insert_temp(switch_time_id, now);
                                });
                                now
                            } else {
                                start
                            };
                            let top_pad = if theme::animations_enabled() {
                                let elapsed = (now - start) as f32;
                                let t = (elapsed / 0.16).clamp(0.0, 1.0);
                                if t < 1.0 {
                                    content.ctx().request_repaint();
                                }
                                let ease_out = 1.0 - (1.0 - t).powi(3);
                                (1.0 - ease_out) * 8.0
                            } else {
                                0.0
                            };

                            egui::Frame::new()
                                .fill(egui::Color32::TRANSPARENT)
                                .inner_margin(egui::Margin {
                                    left: 22,
                                    right: 22,
                                    top: (18.0 + top_pad).round() as i8,
                                    bottom: 18,
                                })
                                .show(content, |content| {
                                    let screen_has_own_header = matches!(
                                        self.state.screen,
                                        Screen::InstanceDetails | Screen::Content | Screen::Log
                                    );
                                    if !screen_has_own_header {
                                        content.heading(self.title());
                                        content.separator();
                                    }

                                    let (state, core, catalog_icons, description_blocks) = (
                                        &mut self.state,
                                        &self.core,
                                        &self.catalog_images.textures,
                                        &self.catalog_images.description_blocks,
                                    );
                                    match state.screen {
                                        Screen::SignIn => {
                                            screens::sign_in::show(content, state, core)
                                        }
                                        Screen::Instances => {
                                            screens::instances::show(content, state, core)
                                        }
                                        Screen::Content => screens::content::show(
                                            content,
                                            state,
                                            core,
                                            catalog_icons,
                                            description_blocks,
                                        ),
                                        Screen::InstanceDetails => {
                                            screens::instances::show_selected(content, state, core)
                                        }
                                        Screen::Editor => {
                                            screens::editor::show(content, state, core)
                                        }
                                        Screen::Log => screens::log::show(content, state, core),
                                    }
                                });
                        },
                    );
                },
            );
        }

        screens::editor::show_create_modal(
            &ctx,
            &mut self.state,
            &self.core,
            &self.catalog_images.textures,
        );
        screens::instances::show_share_modal(&ctx, &mut self.state, &self.core);
        screens::content::show_delete_modal(&ctx, &mut self.state, &self.core);
        screens::content::show_update_pack_modal(&ctx, &mut self.state, &self.core);
        screens::content::show_delete_instance_modal(&ctx, &mut self.state, &self.core);
        screens::settings::show_modal(
            &ctx,
            &mut self.state,
            &self.core,
            self.skin_texture.as_ref().map(|(_, texture)| texture),
        );
        self.show_update_modal(&ctx);

        self.show_toast_notice(&ctx);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Keep the undecorated window opaque on Wayland when focus changes.
        theme::BG.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.record_playtime(true);
        self.core.send(Command::CancelJob);
    }
}

/// Fast O(W*H) 3-pass separable box blur approximating a smooth Gaussian blur
/// for real-time 60 FPS wallpaper previews.
fn fast_box_blur_rgba(src: &image::RgbaImage, radius: usize) -> image::RgbaImage {
    let w = src.width() as usize;
    let h = src.height() as usize;
    if w == 0 || h == 0 || radius == 0 {
        return src.clone();
    }
    let mut cur = src.as_raw().clone();
    let mut tmp = vec![0u8; cur.len()];
    let denom = (radius * 2 + 1) as u32;

    for _ in 0..3 {
        // Horizontal pass
        for y in 0..h {
            let row_off = y * w * 4;
            let mut sum = [0u32; 4];
            for k in 0..=radius {
                let x = k.min(w - 1);
                let idx = row_off + x * 4;
                for c in 0..4 {
                    sum[c] += cur[idx + c] as u32;
                }
            }
            // Add left-clamped side
            let first = row_off;
            for _ in 0..radius {
                for c in 0..4 {
                    sum[c] += cur[first + c] as u32;
                }
            }
            for x in 0..w {
                let out_idx = row_off + x * 4;
                for c in 0..4 {
                    tmp[out_idx + c] = (sum[c] / denom) as u8;
                }
                let rem_x = x.saturating_sub(radius);
                let add_x = (x + radius + 1).min(w - 1);
                let rem_idx = row_off + rem_x * 4;
                let add_idx = row_off + add_x * 4;
                for c in 0..4 {
                    sum[c] = sum[c] + cur[add_idx + c] as u32 - cur[rem_idx + c] as u32;
                }
            }
        }
        // Vertical pass
        for x in 0..w {
            let col_off = x * 4;
            let mut sum = [0u32; 4];
            for k in 0..=radius {
                let y = k.min(h - 1);
                let idx = y * w * 4 + col_off;
                for c in 0..4 {
                    sum[c] += tmp[idx + c] as u32;
                }
            }
            let first = col_off;
            for _ in 0..radius {
                for c in 0..4 {
                    sum[c] += tmp[first + c] as u32;
                }
            }
            for y in 0..h {
                let out_idx = y * w * 4 + col_off;
                for c in 0..4 {
                    cur[out_idx + c] = (sum[c] / denom) as u8;
                }
                let rem_y = y.saturating_sub(radius);
                let add_y = (y + radius + 1).min(h - 1);
                let rem_idx = rem_y * w * 4 + col_off;
                let add_idx = add_y * w * 4 + col_off;
                for c in 0..4 {
                    sum[c] = sum[c] + tmp[add_idx + c] as u32 - tmp[rem_idx + c] as u32;
                }
            }
        }
    }

    image::RgbaImage::from_raw(src.width(), src.height(), cur).unwrap_or_else(|| src.clone())
}

fn prism_nav_button(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let color = if active {
        theme::accent()
    } else {
        egui::Color32::from_rgb(220, 223, 230)
    };
    ui.add(
        theme::soft(egui::RichText::new(label).strong().size(13.5).color(color))
            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
            .min_size(egui::vec2(0.0, 32.0)),
    )
}

impl App {
    fn prism_shell(
        &mut self,
        ui: &mut egui::Ui,
        chrome_fill: egui::Color32,
        available_width: f32,
        available_height: f32,
    ) {
        const TOPBAR_HEIGHT: f32 = 56.0;
        let body_height = (available_height - TOPBAR_HEIGHT).max(0.0);
        ui.spacing_mut().item_spacing.y = 0.0;

        ui.allocate_ui_with_layout(
            egui::vec2(available_width, TOPBAR_HEIGHT),
            egui::Layout::top_down_justified(egui::Align::Min),
            |topbar| {
                topbar.spacing_mut().item_spacing = egui::Vec2::ZERO;
                let drag_rect = topbar.max_rect().shrink2(egui::vec2(12.0, 12.0));
                let drag_id = topbar.scope_id().with("prism-window-titlebar");
                let drag_response =
                    topbar.interact(drag_rect, drag_id, egui::Sense::click_and_drag());
                if drag_response.drag_started_by(egui::PointerButton::Primary) {
                    topbar
                        .ctx()
                        .send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag_response.double_clicked() {
                    let maximized =
                        topbar.input(|input| input.viewport().maximized.unwrap_or(false));
                    topbar
                        .ctx()
                        .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                }

                egui::Frame::new()
                    .fill(chrome_fill)
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(topbar, |topbar| {
                        topbar.set_min_size(egui::vec2(
                            (available_width - 28.0).max(0.0),
                            (TOPBAR_HEIGHT - 20.0).max(0.0),
                        ));
                        topbar.horizontal_centered(|header| {
                            header.spacing_mut().item_spacing.x = 10.0;
                            let (logo_rect, _) = header
                                .allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
                            paint_blaze_mark(header.painter(), logo_rect, theme::accent());
                            header.horizontal(|wordmark| {
                                wordmark.spacing_mut().item_spacing.x = 6.0;
                                wordmark.label(
                                    egui::RichText::new("BLAZE")
                                        .strong()
                                        .size(21.0)
                                        .color(egui::Color32::from_rgb(255, 246, 232)),
                                );
                                wordmark.label(
                                    egui::RichText::new("LAUNCHER")
                                        .strong()
                                        .size(10.0)
                                        .color(theme::accent()),
                                );
                                egui::Frame::new()
                                    .fill(theme::SURFACE_HI.gamma_multiply(0.7))
                                    .corner_radius(egui::CornerRadius::same(6))
                                    .inner_margin(egui::Margin::symmetric(6, 2))
                                    .show(wordmark, |badge| {
                                        badge.label(
                                            egui::RichText::new(format!(
                                                "v{}",
                                                env!("CARGO_PKG_VERSION")
                                            ))
                                            .size(10.0)
                                            .color(theme::TEXT_MUTED),
                                        );
                                    });
                            });
                            header.add_space(16.0);

                            if prism_nav_button(
                                header,
                                &crate::i18n::tr("nav.home"),
                                matches!(
                                    self.state.screen,
                                    Screen::Instances | Screen::InstanceDetails
                                ),
                            )
                            .clicked()
                            {
                                self.state.screen = Screen::Instances;
                            }

                            if prism_nav_button(
                                header,
                                &crate::i18n::tr("nav.content"),
                                self.state.screen == Screen::Content,
                            )
                            .clicked()
                            {
                                if self.state.catalog_return_screen.is_some() {
                                    self.state.catalog_return_screen = None;
                                    self.state.catalog_local_icon_path = None;
                                    self.state.catalog_selected_project = None;
                                }
                                self.state.screen = Screen::Content;
                            }

                            if prism_nav_button(
                                header,
                                &crate::i18n::tr("nav.settings"),
                                self.state.settings_open,
                            )
                            .clicked()
                            {
                                if !self.state.settings_open {
                                    self.state.settings_snapshot =
                                        Some(self.state.settings.clone());
                                }
                                self.state.settings_open = true;
                            }

                            header.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |header| {
                                    window_controls(header);
                                    header.add_space(10.0);
                                    self.show_downloads_button(header);
                                    header.add_space(10.0);
                                    if let Some(running) = &self.state.running {
                                        let text = crate::i18n::tr("app.status_running")
                                            .replace("{name}", self.state.instance_name(running));
                                        egui::Frame::new()
                                            .fill(theme::accent().gamma_multiply(0.14))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                theme::accent().gamma_multiply(0.35),
                                            ))
                                            .corner_radius(egui::CornerRadius::same(12))
                                            .inner_margin(egui::Margin::symmetric(10, 4))
                                            .show(header, |pill| {
                                                ui::wrap_elided_label(
                                                    pill,
                                                    &text,
                                                    12.0,
                                                    true,
                                                    Some(theme::accent()),
                                                    250.0,
                                                    1,
                                                );
                                            });
                                    } else if self.state.busy() {
                                        egui::Frame::new()
                                            .fill(theme::WARNING.gamma_multiply(0.14))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                theme::WARNING.gamma_multiply(0.35),
                                            ))
                                            .corner_radius(egui::CornerRadius::same(12))
                                            .inner_margin(egui::Margin::symmetric(10, 4))
                                            .show(header, |pill| {
                                                pill.label(
                                                    egui::RichText::new(format!(
                                                        "● {}",
                                                        crate::i18n::tr("status.installing")
                                                    ))
                                                    .size(12.0)
                                                    .strong()
                                                    .color(theme::WARNING),
                                                );
                                            });
                                    }
                                },
                            );
                        });
                    });
            },
        );

        ui.allocate_ui_with_layout(
            egui::vec2(available_width, body_height),
            egui::Layout::left_to_right(egui::Align::Min),
            |root| {
                root.spacing_mut().item_spacing.x = 0.0;
                root.allocate_ui_with_layout(
                    egui::vec2(available_width, body_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |content| {
                        content.spacing_mut().item_spacing = egui::vec2(12.0, 12.0);
                        egui::Frame::new()
                            .fill(egui::Color32::TRANSPARENT)
                            .inner_margin(egui::Margin {
                                left: 18,
                                right: 18,
                                top: 16,
                                bottom: 16,
                            })
                            .show(content, |content| {
                                let (state, core, catalog_icons, description_blocks) = (
                                    &mut self.state,
                                    &self.core,
                                    &self.catalog_images.textures,
                                    &self.catalog_images.description_blocks,
                                );
                                match state.screen {
                                    Screen::Instances | Screen::InstanceDetails => {
                                        screens::instances::show_prism(content, state, core)
                                    }
                                    Screen::Content => screens::content::show_prism(
                                        content,
                                        state,
                                        core,
                                        catalog_icons,
                                        description_blocks,
                                    ),
                                    Screen::SignIn => screens::sign_in::show(content, state, core),
                                    Screen::Editor => screens::editor::show(content, state, core),
                                    Screen::Log => screens::log::show(content, state, core),
                                }
                            });
                    },
                );
            },
        );
    }

    fn show_update_modal(&mut self, ctx: &egui::Context) {
        if self.state.update_should_exit {
            self.state.update_should_exit = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if !self.state.update_modal_open {
            return;
        }
        let Some(info) = self.state.update_available.clone() else {
            self.state.update_modal_open = false;
            return;
        };

        let installing = self.state.update_installing;
        let error_text = self.state.update_error.clone();
        let can_install = info.download_url.is_some();

        let mut close_modal = false;
        let mut start_install = false;
        let mut open_release_page = false;

        let progress = self.core.update_progress();
        let bytes_done = progress.bytes_done.load(Ordering::Relaxed);
        let bytes_total = progress.bytes_total.load(Ordering::Relaxed);
        if installing {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        let modal = egui::Modal::new(egui::Id::unique("blaze-update-modal"))
            .backdrop_color(egui::Color32::from_black_alpha(190))
            .frame(
                egui::Frame::new()
                    .fill(theme::BG)
                    .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(460.0);
                ui.set_max_width(540.0);

                ui.horizontal(|ui| {
                    ui.vertical(|title| {
                        title.spacing_mut().item_spacing.y = 3.0;
                        title.label(
                            egui::RichText::new(crate::i18n::tr("app.update_available_title"))
                                .strong()
                                .size(19.0),
                        );
                        title.label(
                            egui::RichText::new(format!(
                                "v{}  →  v{}",
                                info.current_version, info.latest_version
                            ))
                            .strong()
                            .color(theme::accent())
                            .size(13.5),
                        );
                    });
                    if !installing {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if theme::modal_close_button(ui, &crate::i18n::tr("common.close")) {
                                close_modal = true;
                            }
                        });
                    }
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(10.0);

                if let Some(asset_name) = info.asset_name.as_deref() {
                    let size_suffix = info
                        .asset_size
                        .map(|s| format!("  ·  {:.1} MB", s as f64 / (1024.0 * 1024.0)))
                        .unwrap_or_default();
                    ui.label(
                        egui::RichText::new(format!("{asset_name}{size_suffix}"))
                            .monospace()
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(8.0);
                } else {
                    ui.label(
                        egui::RichText::new(crate::i18n::tr("app.update_no_package"))
                            .size(12.5)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.add_space(8.0);
                }

                if !info.release_notes.trim().is_empty() {
                    egui::Frame::new()
                        .fill(theme::SURFACE)
                        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
                        .corner_radius(egui::CornerRadius::same(10))
                        .inner_margin(egui::Margin::same(12))
                        .show(ui, |box_ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("blaze-update-notes")
                                .max_height(210.0)
                                .auto_shrink([false, true])
                                .show(box_ui, |notes_ui| {
                                    notes_ui.label(
                                        egui::RichText::new(info.release_notes.trim()).size(12.5),
                                    );
                                });
                        });
                    ui.add_space(10.0);
                }

                if installing {
                    let ratio = if bytes_total > 0 {
                        (bytes_done as f32 / bytes_total as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let text = if bytes_total > 0 {
                        format!(
                            "{} {:.1} / {:.1} MB ({:.0}%)",
                            crate::i18n::tr("app.update_downloading"),
                            bytes_done as f64 / (1024.0 * 1024.0),
                            bytes_total as f64 / (1024.0 * 1024.0),
                            ratio * 100.0
                        )
                    } else {
                        crate::i18n::tr("app.update_preparing")
                    };
                    ui.add(
                        egui::ProgressBar::new(ratio)
                            .fill(theme::accent())
                            .text(text)
                            .desired_height(20.0),
                    );
                    ui.add_space(8.0);
                }

                if let Some(err) = error_text.as_deref() {
                    ui.label(
                        egui::RichText::new(
                            crate::i18n::tr("app.update_error").replace("{error}", err),
                        )
                        .size(12.0)
                        .color(theme::ERROR),
                    );
                    ui.add_space(8.0);
                }

                ui.horizontal(|ui| {
                    if !installing && ui.button(crate::i18n::tr("app.update_later")).clicked() {
                        close_modal = true;
                    }
                    if ui
                        .button(crate::i18n::tr("app.update_open_github"))
                        .clicked()
                    {
                        open_release_page = true;
                    }
                    if can_install {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = if installing {
                                crate::i18n::tr("app.updating")
                            } else {
                                crate::i18n::tr("app.update_now")
                            };
                            if ui
                                .add_enabled(!installing, theme::primary(&label))
                                .clicked()
                            {
                                start_install = true;
                            }
                        });
                    }
                });
            });

        if modal.should_close() && !installing {
            close_modal = true;
        }
        if open_release_page {
            ctx.open_url(egui::OpenUrl::new_tab(&info.html_url));
        }
        if start_install {
            self.core.send(Command::InstallUpdate(info));
        } else if close_modal {
            self.state.update_modal_open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cancel_x_for_title(title: &str) -> f32 {
        let ctx = egui::Context::default();
        ctx.all_styles_mut(theme::configure);
        let cancel_rect = std::sync::Arc::new(std::sync::Mutex::new(None));
        let slot = cancel_rect.clone();
        let title = title.to_owned();
        let mut output = ctx.run_ui(egui::RawInput::default(), move |ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(360.0, 120.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.horizontal(|row| {
                        row.spacing_mut().item_spacing.x = 8.0;
                        let cancel_width = 86.0;
                        let title_width = (row.available_width() - cancel_width - 8.0).max(120.0);
                        row.allocate_ui_with_layout(
                            egui::vec2(title_width, 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |title_ui| {
                                title_ui.set_min_width(title_width);
                                ui::wrap_elided_label(
                                    title_ui,
                                    &title,
                                    13.5,
                                    true,
                                    Some(theme::accent()),
                                    title_width,
                                    3,
                                );
                            },
                        );
                        let response = row
                            .add(theme::neutral("Cancel").min_size(egui::vec2(cancel_width, 34.0)));
                        *slot.lock().unwrap() = Some(response.rect);
                    });
                },
            );
        });
        output.textures_delta.clear();
        cancel_rect.lock().unwrap().expect("cancel rect").min.x
    }

    #[test]
    fn downloads_cancel_button_aligns_for_any_title_length() {
        let short = cancel_x_for_title("Modpack");
        let long = cancel_x_for_title(
            "A very long modpack title that wraps across multiple lines in the downloads popup",
        );
        assert!((short - long).abs() < 0.5);
    }
}
