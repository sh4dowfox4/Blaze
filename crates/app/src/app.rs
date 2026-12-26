use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use image::{AnimationDecoder, ImageDecoder};

use anyhow::Result;
use eframe::egui;
use stl_core::{CatalogProvider, CatalogSearchRequest, Command, Config, Core};

use crate::screens;
use crate::season_config::SEASON_MANIFEST_URL;
use crate::state::{Account, Screen, State};
use crate::theme;

const SIDEBAR_WIDTH: f32 = 64.0;
const SIDEBAR_ICON_SIZE: f32 = 40.0;
const SIDEBAR_ITEM_GAP: f32 = 10.0;
const SIDEBAR_BOTTOM_INSET: f32 = 20.0;
const UI_MUTED: egui::Color32 = egui::Color32::from_rgb(145, 145, 145);

// Official, unmodified loader artwork. These are fetched lazily while the
// Content screen is open so the catalog UI uses the projects' own marks.
const LOADER_BRAND_ASSETS: [(&str, &str); 4] = [
    ("loader:fabric", "https://raw.githubusercontent.com/FabricMC/fabric-loader/master/src/main/resources/assets/fabricloader/icon.png"),
    ("loader:forge", "https://files.minecraftforge.net/static/images/apple-touch-icon.png"),
    ("loader:neoforge", "https://raw.githubusercontent.com/neoforged/.github/main/art/neoforged_icon_16x16.png"),
    ("loader:quilt", "https://raw.githubusercontent.com/QuiltMC/art/main/brand/128png/quilt_mini_icon_transparent.png"),
];

pub struct App {
    core: Core,
    state: State,
    skin_request: Option<String>,
    skin_tx: Sender<(String, std::result::Result<Vec<u8>, String>)>,
    skin_rx: Receiver<(String, std::result::Result<Vec<u8>, String>)>,
    skin_texture: Option<(String, egui::TextureHandle)>,
    catalog_icon_tx: Sender<(String, String, std::result::Result<Vec<u8>, String>)>,
    catalog_icon_rx: Receiver<(String, String, std::result::Result<Vec<u8>, String>)>,
    catalog_icon_textures: HashMap<String, egui::TextureHandle>,
    catalog_animated_images: HashMap<String, AnimatedCatalogImage>,
    catalog_icon_requested: HashSet<String>,
    catalog_icon_inflight: HashSet<String>,
    catalog_icon_retry_after: HashMap<String, Instant>,
    base_style: egui::Style,
    active_playtime: Option<ActivePlaytime>,
}

struct ActivePlaytime {
    instance: String,
    last_saved: Instant,
}

struct AnimatedCatalogImage {
    frames: Vec<(egui::ColorImage, Duration)>,
    frame_index: usize,
    next_frame_at: Instant,
}

const MAX_ANIMATED_CATALOG_IMAGES: usize = 20;
const MAX_GIF_FRAMES: usize = 10;
const MAX_GIF_PIXELS: u64 = 8_000_000;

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
        let (catalog_icon_tx, catalog_icon_rx) = mpsc::channel();
        #[allow(unused_mut)]
        let mut state = State::default();
        if !SEASON_MANIFEST_URL.trim().is_empty() {
            state.season_loading = true;
            core.send(Command::LoadSeasonManifest(
                SEASON_MANIFEST_URL.to_owned(),
            ));
        }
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
            catalog_icon_tx,
            catalog_icon_rx,
            catalog_icon_textures: HashMap::new(),
            catalog_animated_images: HashMap::new(),
            catalog_icon_requested: HashSet::new(),
            catalog_icon_inflight: HashSet::new(),
            catalog_icon_retry_after: HashMap::new(),
            base_style,
            active_playtime: None,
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
            Screen::Settings => {
                if self.state.settings.language == "ru" {
                    "Настройки"
                } else {
                    "Settings"
                }
            }
        }
    }

    fn notice(&mut self, ui: &mut egui::Ui) {
        let Some(notice) = &self.state.notice else {
            return;
        };
        let color = if notice.error { theme::ERROR } else { theme::WARNING };
        let mut dismiss = false;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(color, &notice.text);
                dismiss = ui.small_button("Dismiss").clicked();
            });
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
                        let result = reqwest::blocking::Client::builder()
                            .timeout(Duration::from_secs(12))
                            .user_agent("stlauncher/0.1.0")
                            .build()
                            .and_then(|client| {
                                client
                                    .get(format!("https://mc-heads.net/avatar/{id}/64"))
                                    .send()?
                                    .error_for_status()?
                                    .bytes()
                            })
                            .map(|bytes| bytes.to_vec())
                            .map_err(|error| error.to_string());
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

    fn sync_catalog_icons(&mut self, ctx: &egui::Context) {
        let mut assets: Vec<(String, String)> = Vec::new();

        // Keep official loader artwork at the front of the queue: these four
        // small brand assets are needed by filters and every version row.
        if self.state.screen == Screen::Content || self.state.create_flow.is_some() {
            assets.extend(LOADER_BRAND_ASSETS.iter().map(|(key, url)| ((*key).to_owned(), (*url).to_owned())));
        }

        // Prioritize the currently opened project's screenshots and images
        // embedded in its description. URL-based texture keys let description
        // images render inline even when the provider omits them from `gallery`.
        if let (Some(project), Some(details)) = (
            self.state.catalog_selected_project.as_ref(),
            self.state.catalog_detail.as_ref(),
        ) {
            if details.provider == project.provider && details.project_id == project.project_id {
                let body = if details.body.trim().is_empty() {
                    project.description.as_str()
                } else {
                    details.body.as_str()
                };
                for url in screens::content::description_image_urls(body, project.provider) {
                    assets.push((
                        screens::content::description_image_texture_key(project, &url),
                        url,
                    ));
                }
                for image in &details.gallery {
                    let url = screens::content::normalize_description_image_url(&image.url, project.provider)
                        .unwrap_or_else(|| image.url.clone());
                    let key = screens::content::description_image_texture_key(project, &url);
                    assets.push((key, url));
                }
            }
        }

        for project in &self.state.catalog_results {
            if let Some(url) = project.icon_url.as_ref() {
                assets.push((
                    format!("{}:{}", project.provider.as_str(), project.project_id),
                    url.clone(),
                ));
            }
        }

        for (icon_key, url) in assets {
            if self.catalog_icon_inflight.len() >= 6 {
                break;
            }
            let retry_blocked = self.catalog_icon_retry_after
                .get(&icon_key)
                .is_some_and(|retry_at| *retry_at > Instant::now());
            if !(catalog_image_url_allowed(&url) || is_official_loader_asset(&icon_key, &url))
                || retry_blocked
                || self.catalog_icon_textures.contains_key(&icon_key)
                || !self.catalog_icon_requested.insert(icon_key.clone())
            {
                continue;
            }
            self.catalog_icon_inflight.insert(icon_key.clone());

            let (id, url, sender, repaint) = (
                icon_key,
                url,
                self.catalog_icon_tx.clone(),
                ctx.clone(),
            );
            std::thread::spawn(move || {
                let result = (|| -> std::result::Result<Vec<u8>, String> {
                    let client = reqwest::blocking::Client::builder()
                        .timeout(Duration::from_secs(15))
                        .user_agent("stlauncher/0.1.0")
                        .build()
                        .map_err(|error| error.to_string())?;
                    let response = client
                        .get(&url)
                        .send()
                        .map_err(|error| error.to_string())?
                        .error_for_status()
                        .map_err(|error| error.to_string())?;
                    const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
                    if response.content_length().is_some_and(|length| length > MAX_IMAGE_BYTES) {
                        return Err("image is too large".into());
                    }
                    let mut limited = response.take(MAX_IMAGE_BYTES + 1);
                    let mut bytes = Vec::new();
                    limited.read_to_end(&mut bytes).map_err(|error| error.to_string())?;
                    if bytes.len() as u64 > MAX_IMAGE_BYTES {
                        return Err("image is too large".into());
                    }
                    Ok(bytes)
                })();
                let _ = sender.send((id, url, result));
                repaint.request_repaint();
            });
        }

        while let Ok((id, _url, result)) = self.catalog_icon_rx.try_recv() {
            self.catalog_icon_inflight.remove(&id);
            let bytes = match result {
                Ok(bytes) => bytes,
                Err(_) => {
                    self.catalog_icon_requested.remove(&id);
                    self.catalog_icon_retry_after.insert(id, Instant::now() + Duration::from_secs(30));
                    continue;
                }
            };
            let allow_animation = self.catalog_animated_images.len() < MAX_ANIMATED_CATALOG_IMAGES;
            let (color, animation) = match decode_catalog_image(&bytes, &id, allow_animation) {
                Ok(decoded) => decoded,
                Err(_) => {
                    self.catalog_icon_requested.remove(&id);
                    self.catalog_icon_retry_after.insert(id, Instant::now() + Duration::from_secs(60));
                    continue;
                }
            };
            self.catalog_icon_retry_after.remove(&id);
            if let Some(animation) = animation {
                self.catalog_animated_images.insert(id.clone(), animation);
            } else {
                self.catalog_animated_images.remove(&id);
            }
            self.catalog_icon_textures.insert(
                id.clone(),
                ctx.load_texture(
                    format!("catalog-image-{id}"),
                    color,
                    egui::TextureOptions::LINEAR,
                ),
            );
        }
    }

    fn advance_catalog_animations(&mut self, ctx: &egui::Context) {
        // Do not spend CPU/GPU time advancing animated catalog images while the
        // user is on unrelated screens. The current frame remains cached.
        if self.state.screen != Screen::Content {
            return;
        }

        let now = Instant::now();
        let mut next_repaint: Option<Duration> = None;
        for (key, animation) in &mut self.catalog_animated_images {
            if now >= animation.next_frame_at {
                let mut advances = 0;
                while now >= animation.next_frame_at && advances < MAX_GIF_FRAMES {
                    animation.frame_index = (animation.frame_index + 1) % animation.frames.len();
                    animation.next_frame_at += animation.frames[animation.frame_index].1;
                    advances += 1;
                }
                if let (Some(texture), Some((frame, _))) = (
                    self.catalog_icon_textures.get_mut(key),
                    animation.frames.get(animation.frame_index),
                ) {
                    texture.set(frame.clone(), egui::TextureOptions::LINEAR);
                }
            }
            let remaining = animation.next_frame_at.saturating_duration_since(now);
            next_repaint = Some(next_repaint.map_or(remaining, |current| current.min(remaining)));
        }
        if let Some(delay) = next_repaint {
            ctx.request_repaint_after(delay.max(Duration::from_millis(16)));
        }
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
    } else if !per_item_bytes && bytes_total > 0 {
        Some((bytes_done as f32 / bytes_total as f32).clamp(0.0, 1.0))
    } else if active {
        None
    } else if files_total > 0 {
        Some((files_done as f32 / files_total as f32).clamp(0.0, 1.0))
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
enum ProfileAction {
    SignIn,
    SignOut,
}

#[derive(Clone, Copy)]
enum WindowControl {
    Minimize,
    Maximize,
    Close,
}

fn decode_catalog_image(
    bytes: &[u8],
    key: &str,
    allow_animation: bool,
) -> std::result::Result<(egui::ColorImage, Option<AnimatedCatalogImage>), String> {
    if image::guess_format(bytes).ok() == Some(image::ImageFormat::Gif) {
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
            .map_err(|error| error.to_string())?;
        let (width, height) = decoder.dimensions();
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_GIF_PIXELS {
            return Err("GIF dimensions are too large".into());
        }

        let frame_limit = if allow_animation { MAX_GIF_FRAMES } else { 1 };
        let mut frames = Vec::with_capacity(frame_limit);
        for decoded in decoder.into_frames().take(frame_limit) {
            let frame = match decoded {
                Ok(frame) => frame,
                // If a later animation frame is malformed, keep the good
                // frames already decoded instead of leaving the project icon blank.
                Err(_) if !frames.is_empty() => break,
                Err(error) => return Err(error.to_string()),
            };
            let (numerator, denominator) = frame.delay().numer_denom_ms();
            let delay_ms = (numerator as u64 / denominator.max(1) as u64).clamp(60, 1000);
            let rgba = prepare_catalog_rgba(
                image::DynamicImage::ImageRgba8(frame.into_buffer()),
                key,
                true,
            );
            frames.push((rgba_to_color_image(rgba), Duration::from_millis(delay_ms)));
        }
        if frames.len() > 1 {
            let initial = frames[0].0.clone();
            let next_frame_at = Instant::now() + frames[0].1;
            return Ok((
                initial,
                Some(AnimatedCatalogImage {
                    frames,
                    frame_index: 0,
                    next_frame_at,
                }),
            ));
        }
        if let Some((image, _)) = frames.into_iter().next() {
            return Ok((image, None));
        }
        return Err("GIF contains no frames".into());
    }

    let decoded = image::load_from_memory(bytes).map_err(|error| error.to_string())?;
    if decoded.width() == 0
        || decoded.height() == 0
        || u64::from(decoded.width()) * u64::from(decoded.height()) > MAX_GIF_PIXELS
    {
        return Err("image dimensions are too large".into());
    }
    let rgba = prepare_catalog_rgba(decoded, key, false);
    Ok((rgba_to_color_image(rgba), None))
}

fn prepare_catalog_rgba(
    image: image::DynamicImage,
    key: &str,
    animation_frame: bool,
) -> image::RgbaImage {
    let mut rgba = if key.starts_with("loader:") {
        image.to_rgba8()
    } else if key.starts_with("gallery:") && animation_frame {
        // Keep animated screenshots light enough to update smoothly every frame.
        image
            .resize(480, 320, image::imageops::FilterType::Triangle)
            .to_rgba8()
    } else if key.starts_with("gallery:") {
        image
            .resize(1280, 960, image::imageops::FilterType::Lanczos3)
            .to_rgba8()
    } else {
        image
            .resize_to_fill(128, 128, image::imageops::FilterType::Triangle)
            .to_rgba8()
    };
    if !key.starts_with("loader:") && !key.starts_with("gallery:") {
        round_icon_corners(&mut rgba);
    }
    rgba
}

fn rgba_to_color_image(rgba: image::RgbaImage) -> egui::ColorImage {
    let size = [rgba.width() as usize, rgba.height() as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
}

fn is_official_loader_asset(key: &str, url: &str) -> bool {
    LOADER_BRAND_ASSETS
        .iter()
        .any(|(known_key, known_url)| *known_key == key && *known_url == url)
}

fn catalog_image_url_allowed(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" || parsed.username() != "" || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    host == "cdn.modrinth.com"
        || host.ends_with(".modrinth.com")
        || host == "forgecdn.net"
        || host.ends_with(".forgecdn.net")
        || host == "curseforge.com"
        || host.ends_with(".curseforge.com")
}

fn round_icon_corners(image: &mut image::RgbaImage) {
    let width = image.width() as f32;
    let height = image.height() as f32;
    let radius = width.min(height) * 0.18;

    for y in 0..image.height() {
        for x in 0..image.width() {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let cx = px.clamp(radius, width - radius);
            let cy = py.clamp(radius, height - radius);
            let in_corner = (px < radius || px > width - radius)
                && (py < radius || py > height - radius);

            if in_corner {
                let distance = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
                let pixel = image.get_pixel_mut(x, y);
                pixel[3] = (pixel[3] as f32 * coverage) as u8;
            }
        }
    }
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
) -> egui::Response {
    let size = egui::vec2(SIDEBAR_ICON_SIZE, SIDEBAR_ICON_SIZE);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let fill = if selected {
        theme::accent().gamma_multiply(0.22)
    } else if response.hovered() {
        theme::SURFACE_HI
    } else {
        egui::Color32::TRANSPARENT
    };
    let color = if selected || response.hovered() {
        theme::accent()
    } else {
        UI_MUTED
    };

    ui.painter()
        .circle_filled(rect.center(), SIDEBAR_ICON_SIZE * 0.46, fill);
    paint_sidebar_glyph(ui.painter(), rect, glyph, color);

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

fn profile_avatar(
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
        let handle_id = ui.scope_id().with(("stlauncher-window-resize", index));
        let response = ui.interact(handle_rect, handle_id, egui::Sense::drag());
        if response.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
        }
    }
}

fn profile_control(
    ui: &mut egui::Ui,
    state: &State,
    skin: Option<&egui::TextureHandle>,
) -> Option<ProfileAction> {
    let mut action = None;
    let russian = state.settings.language == "ru";
    egui::Frame::new()
        .fill(theme::SURFACE)
        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
        .corner_radius(egui::CornerRadius::same(18))
        .inner_margin(egui::Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                profile_avatar(ui, skin, 34.0);

                match &state.account {
                    Account::SignedIn { name, .. } => {
                        ui.menu_button(egui::RichText::new(name).strong(), |ui| {
                            let sign_out_label = if russian { "Выйти" } else { "Sign out" };
                            if ui.button(sign_out_label).clicked() {
                                action = Some(ProfileAction::SignOut);
                                ui.close();
                            }
                        });
                    }
                    _ => {
                        let sign_in_label = if russian { "Войти" } else { "Sign in" };
                        if ui.button(egui::RichText::new(sign_in_label).strong()).clicked() {
                            action = Some(ProfileAction::SignIn);
                        }
                    }
                }
            });
        });

    action
}

fn sidebar(ui: &mut egui::Ui, state: &State) -> Option<SidebarAction> {
    let mut action = None;
    let sidebar_width = SIDEBAR_ICON_SIZE;
    let sidebar_height = ui.available_height();

    ui.set_min_width(sidebar_width);
    ui.set_max_width(sidebar_width);

    ui.allocate_ui_with_layout(
        egui::vec2(sidebar_width, sidebar_height),
        egui::Layout::top_down(egui::Align::Center),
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
                egui::Layout::top_down(egui::Align::Center),
                |list_ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("sidebar-instance-icons")
                        .max_height(instances_height)
                        .auto_shrink([false, false])
                        .show(list_ui, |list_ui| {
                            list_ui.vertical_centered(|list_ui| {
                                for instance in &state.instances {
                                    let selected = state.screen == Screen::InstanceDetails
                                        && state.selected_instance.as_deref()
                                            == Some(instance.id.as_str());

                                    if sidebar_instance_icon(
                                        list_ui,
                                        instance,
                                        SIDEBAR_ICON_SIZE,
                                        selected,
                                    )
                                    .clicked()
                                    {
                                        action = Some(SidebarAction::SelectInstance(
                                            instance.id.clone(),
                                        ));
                                    }

                                    list_ui.add_space(SIDEBAR_ITEM_GAP);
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
        self.sync_catalog_icons(ctx);
        self.advance_catalog_animations(ctx);
        if self.state.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.active_playtime.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        handle_window_resize(ui);

        // Apply the stock dark theme consistently on every frame.
        let mut style = self.base_style.clone();
        style.spacing.item_spacing = egui::vec2(12.0, 12.0);
        style.spacing.button_padding = egui::vec2(15.0, 9.0);
        style.spacing.interact_size.y = 36.0;
        style.visuals.selection.bg_fill = theme::accent().gamma_multiply(0.50);
        style.visuals.selection.stroke = egui::Stroke::new(1.0, theme::accent());
        style.visuals.widgets.active.bg_fill = theme::accent().gamma_multiply(0.28);
        ctx.set_style_of(egui::Theme::Dark, style);

        let available_width = ui.available_width();
        let available_height = ui.available_height();
        let topbar_height = 54.0;
        let body_height = (available_height - topbar_height - 1.0).max(0.0);
        let mut profile_action = None;

        // The brand is a window header, not part of the navigation sidebar.
        ui.allocate_ui_with_layout(
            egui::vec2(available_width, topbar_height),
            egui::Layout::left_to_right(egui::Align::Center),
            |topbar| {
                let drag_rect = topbar.max_rect().shrink2(egui::vec2(12.0, 12.0));
                let drag_id = topbar.scope_id().with("stlauncher-window-titlebar");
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
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .show(topbar, |topbar| {
                        topbar.horizontal(|header| {
                            let (logo_rect, _) = header.allocate_exact_size(
                                egui::vec2(25.0, 25.0),
                                egui::Sense::hover(),
                            );
                            header.painter().rect_filled(
                                logo_rect,
                                egui::CornerRadius::same(7),
                                theme::accent().gamma_multiply(0.22),
                            );

                            let stroke = egui::Stroke::new(1.8, theme::accent());
                            header.painter().line_segment(
                                [
                                    egui::pos2(logo_rect.left() + 7.0, logo_rect.top() + 7.0),
                                    egui::pos2(logo_rect.right() - 7.0, logo_rect.top() + 7.0),
                                ],
                                stroke,
                            );
                            header.painter().line_segment(
                                [
                                    egui::pos2(logo_rect.left() + 7.0, logo_rect.top() + 7.0),
                                    egui::pos2(logo_rect.left() + 7.0, logo_rect.center().y),
                                ],
                                stroke,
                            );
                            header.painter().line_segment(
                                [
                                    egui::pos2(logo_rect.left() + 7.0, logo_rect.center().y),
                                    egui::pos2(logo_rect.right() - 7.0, logo_rect.center().y),
                                ],
                                stroke,
                            );
                            header.painter().line_segment(
                                [
                                    egui::pos2(logo_rect.left() + 7.0, logo_rect.bottom() - 7.0),
                                    egui::pos2(logo_rect.right() - 7.0, logo_rect.bottom() - 7.0),
                                ],
                                stroke,
                            );
                            header.label(
                                egui::RichText::new("STLauncher")
                                    .strong()
                                    .size(16.0),
                            );

                            header.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |header| {
                                    window_controls(header);
                                    header.add_space(10.0);
                                    profile_action = profile_control(
                                        header,
                                        &self.state,
                                        self.skin_texture.as_ref().map(|(_, texture)| texture),
                                    );
                                    header.add_space(12.0);

                                    if let Some(running) = &self.state.running {
                                        header.label(
                                            egui::RichText::new(format!(
                                                "Running - {}",
                                                self.state.instance_name(running)
                                            ))
                                            .color(theme::accent()),
                                        );
                                    } else if self.state.busy() {
                                        header.label(
                                            egui::RichText::new("Installing...")
                                                .color(theme::WARNING),
                                        );
                                    }
                                },
                            );
                        });
                    });
            },
        );

        match profile_action {
            Some(ProfileAction::SignIn) => self.state.screen = Screen::SignIn,
            Some(ProfileAction::SignOut) => self.core.send(Command::SignOut),
            None => {}
        }

        // The narrow icon rail starts below the brand header.
        ui.allocate_ui_with_layout(
            egui::vec2(available_width, body_height),
            egui::Layout::left_to_right(egui::Align::Min),
            |root| {
                root.spacing_mut().item_spacing.x = 0.0;

                let sidebar_response = root.allocate_ui_with_layout(
                    egui::vec2(SIDEBAR_WIDTH, body_height),
                    egui::Layout::top_down(egui::Align::Center),
                    |sidebar_ui| {
                        egui::Frame::new()
                            .fill(theme::SIDEBAR)
                            .inner_margin(egui::Margin::symmetric(12, 8))
                            .show(sidebar_ui, |sidebar_content| {
                                sidebar(sidebar_content, &self.state)
                            })
                            .inner
                    },
                );

                if let Some(action) = sidebar_response.inner {
                    match action {
                        SidebarAction::Screen(screen) => self.state.screen = screen,
                        SidebarAction::Settings => {
                            if !self.state.settings_open {
                                self.state.settings_snapshot = Some(self.state.settings.clone());
                            }
                            self.state.settings_open = true;
                        }
                        SidebarAction::SelectInstance(id) => {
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

                // One thin divider separates the icon rail from the workspace.
                let (divider_rect, _) = root.allocate_exact_size(
                    egui::vec2(1.0, body_height),
                    egui::Sense::hover(),
                );
                root.painter().rect_filled(
                    divider_rect.shrink2(egui::vec2(0.0, 8.0)),
                    egui::CornerRadius::same(1),
                    egui::Color32::from_rgb(43, 76, 59),
                );

                let content_width = root.available_width();
                root.allocate_ui_with_layout(
                    egui::vec2(content_width, body_height),
                    egui::Layout::top_down(egui::Align::Min),
                    |content| {
                        egui::Frame::new()
                            .fill(egui::Color32::TRANSPARENT)
                            .inner_margin(egui::Margin::symmetric(22, 18))
                            .show(content, |content| {
                                let screen_has_own_header = matches!(
                                    self.state.screen,
                                    Screen::InstanceDetails | Screen::Content
                                );
                                if !screen_has_own_header {
                                    content.heading(self.title());
                                }
                                self.notice(content);
                                if !screen_has_own_header {
                                    content.separator();
                                }

                                let (state, core, catalog_icons) = (
                                    &mut self.state,
                                    &self.core,
                                    &self.catalog_icon_textures,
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
                                        )
                                    }
                                    Screen::InstanceDetails => {
                                        screens::instances::show_selected(content, state, core)
                                    }
                                    Screen::Editor => screens::editor::show(content, state, core),
                                    Screen::Log => screens::log::show(content, state, core),
                                    Screen::Settings => {}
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
            &self.catalog_icon_textures,
        );
        screens::settings::show_modal(&ctx, &mut self.state, &self.core);

        self.show_season_progress(&ctx);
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
