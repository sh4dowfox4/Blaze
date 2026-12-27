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
    catalog_images: CatalogImageCache,
    applied_accent: Option<[u8; 3]>,
    base_style: egui::Style,
    startup_started_at: Instant,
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
        let mut state = State::default();
        state.startup_stage = "local_data".into();
        state.versions_loading = true;
        core.send(Command::LoadVersions);
        if !SEASON_MANIFEST_URL.trim().is_empty() {
            state.season_loading = true;
            core.send(Command::LoadSeasonManifest(
                SEASON_MANIFEST_URL.to_owned(),
            ));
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
            catalog_images: CatalogImageCache::new(),
            applied_accent: None,
            base_style,
            startup_started_at: Instant::now(),
            active_playtime: None,
            sidebar_width: 64.0,
            sidebar_drag_start: None,
        })
    }

    fn startup_screen_visible(&self) -> bool {
        let initial_data_ready = self.state.startup_ready
            && self.state.instances_loaded
            && !self.state.versions_loading
            && !self.state.season_loading;
        !initial_data_ready || self.startup_started_at.elapsed() < Duration::from_millis(900)
    }

    fn startup_stage_label(&self) -> &'static str {
        let russian = self.state.settings.language == "ru";
        match self.state.startup_stage.as_str() {
            "account" => {
                if russian { "Проверка аккаунта Microsoft" } else { "Checking Microsoft account" }
            }
            "local_data" => {
                if russian { "Подготовка файлов и инстанций" } else { "Preparing files and instances" }
            }
            _ if self.state.season_loading => {
                if russian { "Загрузка данных сервера" } else { "Loading server data" }
            }
            _ if self.state.versions_loading => {
                if russian { "Загрузка версий Minecraft" } else { "Loading Minecraft versions" }
            }
            _ => {
                if russian { "Завершение запуска" } else { "Finishing startup" }
            }
        }
    }

    fn draw_startup_screen(&self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let painter = ui.painter();
        painter.rect_filled(rect, egui::CornerRadius::ZERO, theme::BG);

        let center = rect.center();
        let logo_size = 82.0;
        let logo_rect = egui::Rect::from_center_size(
            center + egui::vec2(0.0, -92.0),
            egui::vec2(logo_size, logo_size),
        );
        paint_blaze_mark(painter, logo_rect, theme::accent());

        painter.text(
            center + egui::vec2(0.0, -18.0),
            egui::Align2::CENTER_CENTER,
            "Blaze",
            egui::FontId::proportional(31.0),
            egui::Color32::WHITE,
        );
        painter.text(
            center + egui::vec2(0.0, 18.0),
            egui::Align2::CENTER_CENTER,
            if self.state.settings.language == "ru" {
                "Лаунчер Minecraft"
            } else {
                "Minecraft launcher"
            },
            egui::FontId::proportional(14.0),
            theme::TEXT_MUTED,
        );

        let status_y = center.y + 75.0;
        painter.text(
            egui::pos2(center.x, status_y),
            egui::Align2::CENTER_CENTER,
            self.startup_stage_label(),
            egui::FontId::proportional(13.5),
            theme::TEXT_MUTED,
        );

        let bar_width = 260.0_f32.min((rect.width() - 48.0).max(120.0));
        let bar_rect = egui::Rect::from_center_size(
            egui::pos2(center.x, status_y + 28.0),
            egui::vec2(bar_width, 5.0),
        );
        painter.rect_filled(bar_rect, egui::CornerRadius::same(3), theme::SURFACE_HI);
        let travel = bar_rect.width() + 68.0;
        let phase = (ui.ctx().input(|input| input.time) as f32 * 0.72) % 1.0;
        let segment_left = bar_rect.left() - 68.0 + travel * phase;
        let segment = egui::Rect::from_min_size(
            egui::pos2(segment_left, bar_rect.top()),
            egui::vec2(68.0, bar_rect.height()),
        ).intersect(bar_rect);
        painter.rect_filled(segment, egui::CornerRadius::same(3), theme::accent());

        painter.text(
            egui::pos2(center.x, status_y + 57.0),
            egui::Align2::CENTER_CENTER,
            if self.state.settings.language == "ru" { "Пожалуйста, подожди" } else { "Please wait" },
            egui::FontId::proportional(11.5),
            theme::TEXT_MUTED.gamma_multiply(0.72),
        );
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

    fn title(&self) -> &'static str {
        match self.state.screen {
            Screen::Instances => {
                if self.state.settings.language == "ru" {
                    "Главная"
                } else {
                    "Home"
                }
            }
            Screen::Content => {
                if self.state.settings.language == "ru" {
                    "Контент"
                } else {
                    "Content"
                }
            }
            Screen::InstanceDetails => {
                if self.state.settings.language == "ru" {
                    "Инстанс"
                } else {
                    "Instance"
                }
            }
            Screen::SignIn => "Microsoft account",
            Screen::Editor => {
                if self.state.settings.language == "ru" {
                    "Создание инстанса"
                } else {
                    "Create instance"
                }
            }
            Screen::Log => {
                if self.state.settings.language == "ru" {
                    "Лог игры"
                } else {
                    "Game log"
                }
            }
        }
    }

    fn show_toast_notice(&mut self, ctx: &egui::Context) {
        let Some((text, is_error, elapsed)) = self
            .state
            .notice
            .as_ref()
            .map(|n| (n.text.clone(), n.error, n.created_at.elapsed().as_secs_f32()))
        else {
            return;
        };

        let lifetime = if is_error { 9.0_f32 } else { 5.0_f32 };
        if elapsed >= lifetime {
            self.state.notice = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(40));

        let remaining_ratio = (1.0 - elapsed / lifetime).clamp(0.0, 1.0);
        let slide_in = if theme::animations_enabled() {
            let t = (elapsed / 0.20).clamp(0.0, 1.0);
            1.0 - (1.0 - t).powi(3)
        } else {
            1.0
        };
        let fade_out = if theme::animations_enabled() && elapsed > lifetime - 0.35 {
            ((lifetime - elapsed) / 0.35).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let alpha = slide_in * fade_out;

        let season_visible = self
            .state
            .job
            .as_ref()
            .is_some_and(|job| job.kind == stl_core::JobKind::SeasonInstall);
        let downloads_visible = !self.core.download_tasks().is_empty();
        let mut offset_y = -18.0_f32;
        if season_visible {
            offset_y -= 372.0;
        }
        if downloads_visible {
            offset_y -= 132.0;
        }
        let offset_x = -18.0 + (1.0 - slide_in) * 24.0;
        let accent_color = if is_error { theme::ERROR } else { theme::accent() };
        let mut dismiss = false;

        egui::Area::new(egui::Id::unique("global-toast-notice"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(offset_x, offset_y))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                let frame_resp = egui::Frame::new()
                    .fill(theme::SURFACE.gamma_multiply(alpha.clamp(0.1, 1.0)))
                    .stroke(egui::Stroke::new(
                        1.0,
                        accent_color.gamma_multiply(0.55 * alpha),
                    ))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(14, 11))
                    .show(ui, |ui| {
                        ui.set_width(332.0);
                        ui.horizontal(|row| {
                            row.spacing_mut().item_spacing.x = 10.0;
                            let dot_color = accent_color.gamma_multiply(alpha);
                            let (dot_rect, _) = row.allocate_exact_size(
                                egui::vec2(10.0, 10.0),
                                egui::Sense::hover(),
                            );
                            row.painter().circle_filled(dot_rect.center(), 4.5, dot_color);
                            row.add(
                                egui::Label::new(
                                    egui::RichText::new(&text)
                                        .size(13.0)
                                        .color(egui::Color32::from_rgb(240, 243, 248).gamma_multiply(alpha)),
                                )
                                .wrap(),
                            );
                            row.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |right| {
                                    if right
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("×")
                                                    .size(15.0)
                                                    .color(theme::TEXT_MUTED.gamma_multiply(alpha)),
                                            )
                                            .fill(egui::Color32::TRANSPARENT)
                                            .min_size(egui::vec2(22.0, 22.0)),
                                        )
                                        .clicked()
                                    {
                                        dismiss = true;
                                    }
                                },
                            );
                        });
                    });
                // Subtle remaining-time progress line at the bottom of the toast.
                let r = frame_resp.response.rect;
                let bar_h = 2.5;
                let bar_rect = egui::Rect::from_min_max(
                    egui::pos2(r.left() + 8.0, r.bottom() - bar_h - 1.0),
                    egui::pos2(
                        r.left() + 8.0 + (r.width() - 16.0) * remaining_ratio,
                        r.bottom() - 1.0,
                    ),
                );
                ui.painter().rect_filled(
                    bar_rect,
                    egui::CornerRadius::same(2),
                    accent_color.gamma_multiply(0.85 * alpha),
                );
            });

        if dismiss {
            self.state.notice = None;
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
                        let result = crate::catalog_images::shared_blocking_client()
                            .and_then(|client| {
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

        let provider = if self.state.catalog_provider == "curseforge" {
            CatalogProvider::CurseForge
        } else {
            CatalogProvider::Modrinth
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
                limit: self.state.catalog_page_size.clamp(5, 100),
                offset: self.state.catalog_page.saturating_mul(self.state.catalog_page_size.clamp(5, 100)),
                sort: self.state.catalog_sort.clone(),
            },
        });
    }

    fn show_download_progress(&self, ctx: &egui::Context) {
        let tasks = self.core.download_tasks();
        if tasks.is_empty() {
            return;
        }
        // Counters are atomics updated by downloader worker tasks, so keep the
        // floating panel refreshed while any transfer is in flight.
        ctx.request_repaint_after(Duration::from_millis(120));
        let is_russian = self.state.settings.language == "ru";
        let season_panel_visible = self
            .state
            .job
            .as_ref()
            .is_some_and(|job| job.kind == stl_core::JobKind::SeasonInstall);
        // The dedicated season install panel is also anchored at bottom-right.
        // Keep ordinary download tasks visible above it when both are present.
        let panel_offset_y = if season_panel_visible { -390.0 } else { -18.0 };

        egui::Area::new(egui::Id::unique("global-download-progress"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-18.0, panel_offset_y))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::same(13))
                    .show(ui, |ui| {
                        ui.set_width(350.0);
                        ui.horizontal(|ui| {
                            ui.heading(if is_russian { "Загрузки" } else { "Downloads" });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(egui::RichText::new(tasks.len().to_string()).weak());
                            });
                        });
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .max_height(280.0)
                            .show(ui, |ui| {
                                for task in &tasks {
                                    let is_import = task.title.starts_with("Importing ");
                                    ui.label(egui::RichText::new(&task.title).strong());
                                    draw_progress_row(
                                        ui,
                                        match (is_russian, is_import) {
                                            (true, true) => "Копирование инстанций",
                                            (true, false) => "Загрузка файлов",
                                            (false, true) => "Copying instances",
                                            (false, false) => "Downloading files",
                                        },
                                        &task.progress,
                                        !is_import,
                                        false,
                                        if is_import {
                                            if is_russian { "инстанций" } else { "instances" }
                                        } else if is_russian {
                                            "файлов"
                                        } else {
                                            "files"
                                        },
                                        false,
                                        is_russian,
                                    );
                                    ui.add_space(8.0);
                                }
                            });
                    });
            });
    }

    fn show_season_progress(&mut self, ctx: &egui::Context) {
        let Some(job) = self
            .state
            .job
            .as_ref()
            .filter(|job| job.kind == stl_core::JobKind::SeasonInstall)
        else {
            return;
        };

        let stage = job.stage.to_owned();
        let fallback_name = self.state.instance_name(&job.instance);
        let instance_name = self
            .state
            .season_manifest
            .as_ref()
            .map(|manifest| manifest.season.name.as_str())
            .unwrap_or(fallback_name)
            .to_owned();
        let result = job.result.as_ref().map(|result| match result {
            Ok(_) => Ok(()),
            Err(error) => Err(error.clone()),
        });
        let job_finished = result.is_some();
        let job_succeeded = matches!(&result, Some(Ok(())));
        let logs: Vec<String> = self.state.job_logs.iter().rev().take(8).cloned().collect();
        let game_progress = self.core.progress();
        let content_progress = self.core.season_content_progress();
        let is_russian = self.state.settings.language == "ru";
        let game_label = self
            .state
            .season_manifest
            .as_ref()
            .map(|manifest| match manifest.season.loader.kind {
                stl_core::SeasonLoaderKind::Vanilla => "Vanilla",
                stl_core::SeasonLoaderKind::Fabric => "Fabric",
                stl_core::SeasonLoaderKind::Forge => "Forge",
                stl_core::SeasonLoaderKind::NeoForge => "NeoForge",
            })
            .unwrap_or("mod loader");
        let game_label = format!("Minecraft + {game_label}");
        let stage_label = if is_russian {
            match stage.as_str() {
                "Starting" => "Подготовка установки".to_owned(),
                "Installing Minecraft and mod loader" => {
                    "Загрузка Minecraft и загрузчика".to_owned()
                }
                "Downloading season mods and configuration" => {
                    "Загрузка модов и конфигурации".to_owned()
                }
                "Downloading season icon" => {
                    "Загрузка иконки сезона".to_owned()
                },
                "Finishing season setup" => "Завершение установки".to_owned(),
                other => other.to_owned(),
            }
        } else {
            stage.clone()
        };
        let game_complete = job_succeeded
            || matches!(
                stage.as_str(),
                "Downloading season mods and configuration"
                    | "Downloading season icon"
                    | "Finishing season setup"
            );
        let content_complete = job_succeeded
            || matches!(
                stage.as_str(),
                "Downloading season icon" | "Finishing season setup"
            );
        let game_active = !job_finished && stage == "Installing Minecraft and mod loader";
        let content_active =
            !job_finished && stage == "Downloading season mods and configuration";
        let finalization_active = !job_finished
            && matches!(
                stage.as_str(),
                "Downloading season icon" | "Finishing season setup"
            );
        let finalization_complete = job_succeeded;
        let mut cancel_clicked = false;
        let mut close_clicked = false;

        egui::Area::new(egui::Id::unique("season-install-progress"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-18.0, -18.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(350.0);
                        ui.horizontal(|ui| {
                            ui.heading(if is_russian {
                                "Установка сезона"
                            } else {
                                "Installing server season"
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(egui::RichText::new(&instance_name).weak());
                                },
                            );
                        });
                        ui.label(egui::RichText::new(&stage_label).color(theme::WARNING));
                        ui.add_space(8.0);

                        draw_progress_row(
                            ui,
                            &game_label,
                            &game_progress,
                            game_active,
                            game_complete,
                            if is_russian { "файлов" } else { "files" },
                            false,
                            is_russian,
                        );
                        ui.add_space(8.0);
                        draw_progress_row(
                            ui,
                            if is_russian {
                                "Моды и конфигурация"
                            } else {
                                "Mods and configuration"
                            },
                            &content_progress,
                            content_active,
                            content_complete,
                            if is_russian { "архивов" } else { "archives" },
                            true,
                            is_russian,
                        );
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(if is_russian {
                                "Иконка и завершение"
                            } else {
                                "Icon and final setup"
                            })
                            .strong(),
                        );
                        let final_fraction = if finalization_complete { 1.0 } else { 0.0 };
                        ui.add(
                            egui::ProgressBar::new(final_fraction)
                                .animate(finalization_active && !finalization_complete)
                                .show_percentage(),
                        );

                        if !logs.is_empty() {
                            ui.add_space(10.0);
                            ui.separator();
                            ui.label(
                                egui::RichText::new(if is_russian {
                                    "Журнал установки"
                                } else {
                                    "Installation log"
                                })
                                .strong(),
                            );
                            egui::ScrollArea::vertical()
                                .max_height(105.0)
                                .stick_to_bottom(true)
                                .show(ui, |ui| {
                                    for line in logs.iter().rev() {
                                        ui.label(egui::RichText::new(line).small().weak());
                                    }
                                });
                        }

                        if let Some(result) = result {
                            ui.add_space(10.0);
                            match result {
                                Ok(()) => {
                                    ui.colored_label(theme::accent(), if is_russian {
                                        "Сезон установлен"
                                    } else {
                                        "Season installed successfully"
                                    });
                                }
                                Err(error) => {
                                    ui.colored_label(theme::ERROR, error);
                                }
                            }
                            if ui
                                .button(if is_russian { "Закрыть" } else { "Close" })
                                .clicked()
                            {
                                close_clicked = true;
                            }
                        } else {
                            ui.add_space(10.0);
                            if ui
                                .button(if is_russian {
                                    "Отменить установку"
                                } else {
                                    "Cancel installation"
                                })
                                .clicked()
                            {
                                cancel_clicked = true;
                            }
                        }
                    });
            });

        if cancel_clicked {
            self.core.send(stl_core::Command::CancelJob);
        }
        if close_clicked {
            self.state.job = None;
            self.state.job_logs.clear();
        }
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
    is_russian: bool,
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
            egui::RichText::new(if is_russian { "Готово" } else { "Complete" })
                .small()
                .weak(),
        );
    } else if active {
        ui.label(
            egui::RichText::new(if is_russian {
                "Подготовка..."
            } else {
                "Preparing..."
            })
            .small()
            .weak(),
        );
    } else {
        ui.label(
            egui::RichText::new(if is_russian { "Ожидание" } else { "Waiting" })
                .small()
                .weak(),
        );
    }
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
    let hover_t = theme::anim_bool(ui.ctx(), response.id.with("hover"), response.hovered(), 0.14);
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
    ui.painter().rect_filled(row_rect, egui::CornerRadius::same(9), fill);
    if sel_t > 0.02 {
        let bar_h = 20.0 * sel_t;
        let bar = egui::Rect::from_center_size(
            egui::pos2(row_rect.left() + 1.5, row_rect.center().y),
            egui::vec2(3.0, bar_h),
        );
        ui.painter().rect_filled(bar, egui::CornerRadius::same(2), theme::accent());
    }
    ui.painter().circle_filled(icon_rect.center(), SIDEBAR_ICON_SIZE * 0.46, fill);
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
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::click());
    let rounding = egui::CornerRadius::same(10);
    let hovered = response.hovered();
    let background = if selected {
        theme::accent().gamma_multiply(0.18)
    } else if hovered {
        theme::SURFACE_HI.gamma_multiply(1.06)
    } else {
        theme::SURFACE_HI
    };

    ui.painter().rect_filled(rect, rounding, background);

    if let Some(path) = instance.icon_path.as_ref() {
        let texture_id = ui
            .scope_id()
            .with(("sidebar-instance-icon", path.display().to_string(), size as u32));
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
                        let square = image::imageops::crop_imm(
                            &decoded,
                            left,
                            top,
                            side,
                            side,
                        )
                        .to_image();
                        let mut square = image::imageops::resize(
                            &square,
                            128,
                            128,
                            image::imageops::FilterType::Lanczos3,
                        );
                        round_icon_corners(&mut square);

                        let image_size = [128, 128];
                        let color = egui::ColorImage::from_rgba_unmultiplied(
                            image_size,
                            square.as_raw(),
                        );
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
            draw_sidebar_instance_placeholder(ui, rect);
        }
    } else {
        draw_sidebar_instance_placeholder(ui, rect);
    }

    if hovered && !selected {
        ui.painter().rect_filled(
            rect,
            rounding,
            egui::Color32::from_white_alpha(9),
        );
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

    response.on_hover_text(&instance.name)
}

fn draw_sidebar_instance_placeholder(ui: &egui::Ui, rect: egui::Rect) {
    let center = rect.center();
    let stroke = egui::Stroke::new(2.0, UI_MUTED);
    let top = egui::pos2(center.x, rect.top() + 8.0);
    let left = egui::pos2(rect.left() + 9.0, center.y - 2.0);
    let right = egui::pos2(rect.right() - 9.0, center.y - 2.0);
    let bottom = egui::pos2(center.x, rect.bottom() - 8.0);
    ui.painter().line_segment([top, left], stroke);
    ui.painter().line_segment([top, right], stroke);
    ui.painter().line_segment([left, bottom], stroke);
    ui.painter().line_segment([right, bottom], stroke);
    ui.painter().line_segment([left, center], stroke);
    ui.painter().line_segment([right, center], stroke);
    ui.painter().line_segment([center, bottom], stroke);
}

pub(crate) fn profile_avatar(
    ui: &mut egui::Ui,
    skin: Option<&egui::TextureHandle>,
    size: f32,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let rounding = egui::CornerRadius::same(9);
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

fn window_control_button(
    ui: &mut egui::Ui,
    control: WindowControl,
    maximized: bool,
) {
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
        .rect_filled(rect.shrink(2.0), egui::CornerRadius::same(7), fill);

    let center = rect.center();
    let stroke = egui::Stroke::new(1.6, ui.visuals().text_color());

    match control {
        WindowControl::Minimize => {
            ui.painter().line_segment(
                [center + egui::vec2(-5.0, 4.0), center + egui::vec2(5.0, 4.0)],
                stroke,
            );
        }
        WindowControl::Maximize if maximized => {
            let back = egui::Rect::from_center_size(
                center + egui::vec2(-1.5, 1.5),
                egui::vec2(10.0, 9.0),
            );
            let front = egui::Rect::from_center_size(
                center + egui::vec2(2.0, -2.0),
                egui::vec2(10.0, 9.0),
            );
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
                [center + egui::vec2(-4.5, -4.5), center + egui::vec2(4.5, 4.5)],
                stroke,
            );
            ui.painter().line_segment(
                [center + egui::vec2(4.5, -4.5), center + egui::vec2(-4.5, 4.5)],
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

            let home_label = if state.settings.language == "ru" {
                "Главная"
            } else {
                "Home"
            };

            if sidebar_icon_button(
                rail,
                home_label,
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
                "Content",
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
            let footer_height = SIDEBAR_ICON_SIZE
                + SIDEBAR_ITEM_GAP
                + SIDEBAR_BOTTOM_INSET;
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

                                    let mut clicked = false;
                                    list_ui.horizontal(|item_row| {
                                        item_row.spacing_mut().item_spacing.x = 10.0;
                                        clicked = sidebar_instance_icon(
                                            item_row,
                                            instance,
                                            SIDEBAR_ICON_SIZE,
                                            selected,
                                        ).clicked();
                                        if expanded {
                                            let name = item_row.add_sized(
                                                [ (sidebar_width - SIDEBAR_ICON_SIZE - 10.0).max(40.0), SIDEBAR_ICON_SIZE ],
                                                egui::Label::new(
                                                    if selected {
                                                        egui::RichText::new(&instance.name).color(theme::accent()).strong()
                                                    } else {
                                                        egui::RichText::new(&instance.name).color(UI_MUTED)
                                                    }
                                                ).truncate().sense(egui::Sense::click()),
                                            );
                                            clicked |= name.clicked();
                                            name.on_hover_text(&instance.name);
                                        }
                                    });
                                    if clicked {
                                        action = Some(SidebarAction::SelectInstance(instance.id.clone()));
                                    }
                                    list_ui.add_space(SIDEBAR_ITEM_GAP + 3.0);
                                }

                                let add_label = if state.settings.language == "ru" {
                                    "Создать инстанс"
                                } else {
                                    "Create instance"
                                };

                                if sidebar_icon_button(
                                    list_ui,
                                    add_label,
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

            let settings_label = if state.settings.language == "ru" {
                "Настройки"
            } else {
                "Settings"
            };

            if sidebar_icon_button(
                rail,
                settings_label,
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
        egui::Stroke::new((rect.width() * 0.045).clamp(1.0, 2.2), accent.gamma_multiply(0.75)),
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
        painter.rect_filled(rod, egui::CornerRadius::same((1.2 * s).max(1.0) as u8), deep_orange);
    }

    // Inner floating Blaze rods (taller, blazing gold-orange).
    for dir in [-1.0_f32, 1.0_f32] {
        let rod = egui::Rect::from_center_size(
            egui::pos2(cx + dir * 7.2 * s, cy - 0.8 * s),
            egui::vec2(2.6 * s, 13.0 * s),
        );
        painter.rect_filled(rod, egui::CornerRadius::same((1.2 * s).max(1.0) as u8), gold);
    }

    // Minimalist Minecraft Blaze (Ifrit) head core.
    let head = egui::Rect::from_center_size(
        egui::pos2(cx, cy - 0.2 * s),
        egui::vec2(10.6 * s, 10.6 * s),
    );
    painter.rect_filled(head, egui::CornerRadius::same((2.0 * s).max(1.0) as u8), accent);

    // Top golden highlight band on the Blaze head.
    let crown = egui::Rect::from_min_size(head.min, egui::vec2(head.width(), 3.2 * s));
    painter.rect_filled(crown, egui::CornerRadius::same((1.6 * s).max(1.0) as u8), gold);

    // Subtle dark brow + glowing yellow Blaze eyes.
    let brow = egui::Rect::from_center_size(
        egui::pos2(cx, cy + 0.6 * s),
        egui::vec2(head.width() - 1.4 * s, 2.8 * s),
    );
    painter.rect_filled(brow, egui::CornerRadius::ZERO, egui::Color32::from_rgb(48, 22, 8));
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
        self.sync_catalog_search(ctx);
        self.catalog_images.sync(ctx, &self.state);
        self.catalog_images.advance_animations(ctx, &self.state);
        if self.startup_screen_visible() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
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
            style.spacing.item_spacing = egui::vec2(12.0, 12.0);
            style.spacing.button_padding = egui::vec2(15.0, 9.0);
            style.spacing.interact_size.y = 36.0;
            style.visuals.selection.bg_fill = theme::accent().gamma_multiply(0.50);
            style.visuals.selection.stroke = egui::Stroke::new(1.0, theme::accent());
            style.visuals.widgets.active.bg_fill = theme::accent().gamma_multiply(0.28);
            ctx.set_style_of(egui::Theme::Dark, style);
            self.applied_accent = Some(current_accent);
        }

        if self.startup_screen_visible() {
            self.draw_startup_screen(ui);
            ctx.request_repaint_after(Duration::from_millis(80));
            return;
        }

        let available_width = ui.available_width();
        let available_height = ui.available_height();
        let topbar_height = 60.0;
        let body_height = (available_height - topbar_height - 1.0).max(0.0);

        // The brand is a window header, not part of the navigation sidebar.
        ui.allocate_ui_with_layout(
            egui::vec2(available_width, topbar_height),
            egui::Layout::left_to_right(egui::Align::Center),
            |topbar| {
                let drag_rect = topbar.max_rect().shrink2(egui::vec2(12.0, 12.0));
                let drag_id = topbar.scope_id().with("blaze-window-titlebar");
                let drag_response = topbar.interact(
                    drag_rect,
                    drag_id,
                    egui::Sense::click_and_drag(),
                );
                if drag_response.drag_started_by(egui::PointerButton::Primary) {
                    topbar.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if drag_response.double_clicked() {
                    let maximized = topbar.input(|input| {
                        input.viewport().maximized.unwrap_or(false)
                    });
                    topbar.ctx().send_viewport_cmd(
                        egui::ViewportCommand::Maximized(!maximized),
                    );
                }

                egui::Frame::new()
                    .fill(theme::SIDEBAR)
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(topbar, |topbar| {
                        topbar.horizontal(|header| {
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
                                            egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                                .size(10.0)
                                                .color(theme::TEXT_MUTED),
                                        );
                                    });
                            });

                            header.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |header| {
                                    window_controls(header);
                                    header.add_space(12.0);

                                    if let Some(running) = &self.state.running {
                                        egui::Frame::new()
                                            .fill(theme::accent().gamma_multiply(0.14))
                                            .stroke(egui::Stroke::new(
                                                1.0,
                                                theme::accent().gamma_multiply(0.35),
                                            ))
                                            .corner_radius(egui::CornerRadius::same(12))
                                            .inner_margin(egui::Margin::symmetric(10, 4))
                                            .show(header, |pill| {
                                                pill.label(
                                                    egui::RichText::new(format!(
                                                        "● Running · {}",
                                                        self.state.instance_name(running)
                                                    ))
                                                    .size(12.0)
                                                    .strong()
                                                    .color(theme::accent()),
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
                                                    egui::RichText::new(
                                                        if self.state.settings.language == "ru" {
                                                            "● Установка…"
                                                        } else {
                                                            "● Installing…"
                                                        },
                                                    )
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
                    egui::Layout::top_down(egui::Align::Center),
                    |sidebar_ui| {
                        egui::Frame::new()
                            .fill(theme::SIDEBAR)
                            .inner_margin(egui::Margin::symmetric(12, 8))
                            .show(sidebar_ui, |sidebar_content| {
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
                    .on_hover_text("Drag to resize sidebar");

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
                                self.state.settings_snapshot = Some(self.state.settings.clone());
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
                                    Screen::InstanceDetails | Screen::Content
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
                                    Screen::SignIn => screens::sign_in::show(content, state, core),
                                    Screen::Instances => {
                                        screens::instances::show(content, state, core)
                                    }
                                    Screen::Content => {
                                        screens::content::show(
                                            content,
                                            state,
                                            core,
                                            catalog_icons,
                                            description_blocks,
                                        )
                                    }
                                    Screen::InstanceDetails => {
                                        screens::instances::show_selected(content, state, core)
                                    }
                                    Screen::Editor => screens::editor::show(content, state, core),
                                    Screen::Log => screens::log::show(content, state, core),
                                }
                            });
                    },
                );
            },
        );

        screens::editor::show_create_modal(
            &ctx,
            &mut self.state,
            &self.core,
            &self.catalog_images.textures,
        );
        screens::settings::show_modal(
            &ctx,
            &mut self.state,
            &self.core,
            self.skin_texture.as_ref().map(|(_, texture)| texture),
        );
        self.show_update_modal(&ctx);

        self.show_season_progress(&ctx);
        self.show_download_progress(&ctx);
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

impl App {
    fn show_update_modal(&mut self, ctx: &egui::Context) {
        if self.state.update_should_exit {
            self.state.update_should_exit = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if !self.state.update_modal_open || self.startup_screen_visible() {
            return;
        }
        let Some(info) = self.state.update_available.clone() else {
            self.state.update_modal_open = false;
            return;
        };

        let russian = self.state.settings.language == "ru";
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
                    .corner_radius(egui::CornerRadius::same(16))
                    .inner_margin(egui::Margin::same(20)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(460.0);
                ui.set_max_width(540.0);

                ui.horizontal(|ui| {
                    ui.vertical(|title| {
                        title.spacing_mut().item_spacing.y = 3.0;
                        title.label(
                            egui::RichText::new(if russian {
                                "Доступно обновление Blaze"
                            } else {
                                "Blaze update available"
                            })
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
                            if theme::modal_close_button(
                                ui,
                                if russian { "Закрыть" } else { "Close" },
                            ) {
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
                        egui::RichText::new(if russian {
                            "Для этой платформы не найден автоматический пакет. Откройте страницу релиза на GitHub."
                        } else {
                            "No automatic package was found for this platform. Open the release page on GitHub."
                        })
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
                                        egui::RichText::new(info.release_notes.trim())
                                            .size(12.5),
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
                            if russian { "Загрузка…" } else { "Downloading…" },
                            bytes_done as f64 / (1024.0 * 1024.0),
                            bytes_total as f64 / (1024.0 * 1024.0),
                            ratio * 100.0
                        )
                    } else if russian {
                        "Подготовка загрузки…".to_owned()
                    } else {
                        "Preparing download…".to_owned()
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
                        egui::RichText::new(if russian {
                            format!("Ошибка обновления: {err}")
                        } else {
                            format!("Update error: {err}")
                        })
                        .size(12.0)
                        .color(theme::ERROR),
                    );
                    ui.add_space(8.0);
                }

                ui.horizontal(|ui| {
                    if !installing
                        && ui
                            .button(if russian { "Позже" } else { "Later" })
                            .clicked()
                    {
                        close_modal = true;
                    }
                    if ui
                        .button(if russian {
                            "Открыть на GitHub"
                        } else {
                            "Open on GitHub"
                        })
                        .clicked()
                    {
                        open_release_page = true;
                    }
                    if can_install {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label = if installing {
                                if russian { "Обновление…" } else { "Updating…" }
                            } else if russian {
                                "Обновить сейчас"
                            } else {
                                "Update now"
                            };
                            if ui
                                .add_enabled(!installing, theme::primary(label))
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

