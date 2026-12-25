use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use anyhow::Result;
use eframe::egui;
use stl_core::{Command, Config, Core};

use crate::screens;
use crate::season_config::SEASON_MANIFEST_URL;
use crate::state::{Account, Screen, State};
use crate::theme;

const SIDEBAR_WIDTH: f32 = 244.0;

pub struct App {
    core: Core,
    state: State,
    skin_request: Option<String>,
    skin_tx: Sender<(String, std::result::Result<Vec<u8>, String>)>,
    skin_rx: Receiver<(String, std::result::Result<Vec<u8>, String>)>,
    skin_texture: Option<(String, egui::TextureHandle)>,
    base_style: egui::Style,
}

#[derive(Clone)]
enum SidebarAction {
    Screen(Screen),
    SelectInstance(String),
    NewInstance,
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
            base_style,
        })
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
                    let rgba = image.to_rgba8();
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
                "Downloading season icon" => "Загрузка иконки сезона".to_owned(),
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

fn loader_label(loader: &stl_core::Loader) -> &'static str {
    match loader {
        stl_core::Loader::Vanilla => "Vanilla",
        stl_core::Loader::Fabric { .. } => "Fabric",
        stl_core::Loader::Forge { .. } => "Forge",
        stl_core::Loader::NeoForge { .. } => "NeoForge",
    }
}

fn sidebar_instance_icon(ui: &mut egui::Ui, instance: &stl_core::Instance, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let mut texture = None;
    if let Some(path) = instance.icon_path.as_ref() {
        let id = ui.scope_id().with(("sidebar-instance-icon", path.display().to_string()));
        texture = ui.ctx().data_mut(|data| data.get_temp::<egui::TextureHandle>(id));
        if texture.is_none() {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(decoded) = image::load_from_memory(&bytes) {
                    let mut rgba = decoded.thumbnail(128, 128).to_rgba8();
                    let width = rgba.width();
                    let height = rgba.height();
                    let radius = (width.min(height) as f32 * 0.18).max(3.0);
                    for y in 0..height {
                        for x in 0..width {
                            let xf = x as f32 + 0.5;
                            let yf = y as f32 + 0.5;
                            let cx = if xf < radius {
                                radius
                            } else if xf > width as f32 - radius {
                                width as f32 - radius
                            } else {
                                xf
                            };
                            let cy = if yf < radius {
                                radius
                            } else if yf > height as f32 - radius {
                                height as f32 - radius
                            } else {
                                yf
                            };
                            let in_corner = (xf < radius || xf > width as f32 - radius)
                                && (yf < radius || yf > height as f32 - radius);
                            if in_corner {
                                let distance = ((xf - cx).powi(2) + (yf - cy).powi(2)).sqrt();
                                let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
                                let pixel = rgba.get_pixel_mut(x, y);
                                pixel[3] = (pixel[3] as f32 * coverage) as u8;
                            }
                        }
                    }
                    let size_px = [width as usize, height as usize];
                    let color = egui::ColorImage::from_rgba_unmultiplied(size_px, rgba.as_raw());
                    let loaded = ui.ctx().load_texture(
                        format!("sidebar-instance-icon:{}", path.display()),
                        color,
                        egui::TextureOptions::LINEAR,
                    );
                    ui.ctx().data_mut(|data| data.insert_temp(id, loaded.clone()));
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
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(7),
            egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.3)),
            egui::StrokeKind::Inside,
        );
    } else {
        ui.painter().rect_filled(rect, egui::CornerRadius::same(7), theme::SURFACE_HI);
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(7),
            egui::Stroke::new(1.0, theme::accent().gamma_multiply(0.4)),
            egui::StrokeKind::Inside,
        );
        let center = rect.center();
        let r = size * 0.22;
        let stroke = egui::Stroke::new(2.0, theme::accent());
        ui.painter().line_segment(
            [egui::pos2(center.x, center.y - r), egui::pos2(center.x - r, center.y)],
            stroke,
        );
        ui.painter().line_segment(
            [egui::pos2(center.x - r, center.y), egui::pos2(center.x, center.y + r)],
            stroke,
        );
        ui.painter().line_segment(
            [egui::pos2(center.x, center.y + r), egui::pos2(center.x + r, center.y)],
            stroke,
        );
        ui.painter().line_segment(
            [egui::pos2(center.x + r, center.y), egui::pos2(center.x, center.y - r)],
            stroke,
        );
    }
}

fn sidebar(
    ui: &mut egui::Ui,
    state: &State,
    skin: Option<&egui::TextureHandle>,
) -> Option<SidebarAction> {
    let mut action = None;
    let sidebar_content_width = SIDEBAR_WIDTH - 24.0;
    ui.set_min_width(sidebar_content_width);
    ui.set_max_width(sidebar_content_width);

    ui.horizontal(|ui| {
        let (logo_rect, _) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
        ui.painter().rect_filled(
            logo_rect,
            egui::CornerRadius::same(7),
            theme::accent().gamma_multiply(0.22),
        );
        // Draw a compact launcher mark with vector strokes. It does not rely
        // on any system icon font or Unicode glyph availability.
        let stroke = egui::Stroke::new(2.2, theme::accent());
        let p = logo_rect;
        ui.painter().line_segment(
            [egui::pos2(p.left() + 8.0, p.top() + 8.0), egui::pos2(p.right() - 7.0, p.top() + 8.0)],
            stroke,
        );
        ui.painter().line_segment(
            [egui::pos2(p.left() + 8.0, p.top() + 8.0), egui::pos2(p.left() + 8.0, p.center().y)],
            stroke,
        );
        ui.painter().line_segment(
            [egui::pos2(p.left() + 8.0, p.center().y), egui::pos2(p.right() - 7.0, p.center().y)],
            stroke,
        );
        ui.painter().line_segment(
            [
                egui::pos2(p.right() - 7.0, p.center().y),
                egui::pos2(p.right() - 7.0, p.bottom() - 8.0),
            ],
            stroke,
        );
        ui.painter().line_segment(
            [
                egui::pos2(p.left() + 8.0, p.bottom() - 8.0),
                egui::pos2(p.right() - 7.0, p.bottom() - 8.0),
            ],
            stroke,
        );
        ui.heading(egui::RichText::new("STLauncher").strong());
    });
    ui.add_space(10.0);

    let profile_card = egui::Frame::group(ui.style()).show(ui, |ui| {
        let card_width = ui.available_width();
        ui.set_width(card_width);
        ui.horizontal(|ui| {
            // Keep the avatar fixed-size. A Frame with only set_min_size expands
            // to the entire available width and leaves no room for the profile text.
            let avatar_size = egui::vec2(42.0, 42.0);
            let (avatar_rect, _) = ui.allocate_exact_size(avatar_size, egui::Sense::hover());
            if let Some(texture) = skin {
                ui.painter().image(
                    texture.id(),
                    avatar_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            } else {
                ui.painter().rect_filled(
                    avatar_rect,
                    egui::CornerRadius::same(8),
                    theme::SURFACE_HI,
                );
                // Pixel-art placeholder head, drawn as rectangles instead of
                // a font glyph so it renders identically on Linux and Windows.
                let x = avatar_rect.left();
                let y = avatar_rect.top();
                let px = avatar_rect.width() / 8.0;
                let block = |col: f32, row: f32, w: f32, h: f32| {
                    egui::Rect::from_min_size(
                        egui::pos2(x + col * px, y + row * px),
                        egui::vec2(w * px, h * px),
                    )
                };
                let painter = ui.painter();
                let hair = egui::Color32::from_rgb(91, 48, 38);
                let face = egui::Color32::from_rgb(202, 145, 105);
                let eye = egui::Color32::from_rgb(38, 31, 28);
                painter.rect_filled(block(1.0, 1.0, 6.0, 2.0), egui::CornerRadius::same(0), hair);
                painter.rect_filled(block(1.0, 2.0, 1.0, 4.0), egui::CornerRadius::same(0), hair);
                painter.rect_filled(block(6.0, 2.0, 1.0, 4.0), egui::CornerRadius::same(0), hair);
                painter.rect_filled(block(2.0, 3.0, 4.0, 3.0), egui::CornerRadius::same(0), face);
                painter.rect_filled(block(3.0, 4.0, 1.0, 1.0), egui::CornerRadius::same(0), eye);
                painter.rect_filled(block(5.0, 4.0, 1.0, 1.0), egui::CornerRadius::same(0), eye);
            }

            ui.add_space(8.0);
            let text_width = ui.available_width().max(1.0);
            ui.allocate_ui_with_layout(
                egui::vec2(text_width, 42.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_min_width(text_width);
                    ui.set_max_width(text_width);
                    match &state.account {
                        Account::SignedIn { name, .. } => {
                            ui.label(egui::RichText::new(name).strong());
                            ui.label(egui::RichText::new("Minecraft account").weak().small());
                        }
                        Account::Checking => {
                            ui.label(egui::RichText::new("Checking account...").strong());
                            ui.label(egui::RichText::new("Microsoft").weak().small());
                        }
                        _ => {
                            ui.label(egui::RichText::new("Not signed in").strong());
                            ui.label(egui::RichText::new("Sign in with Microsoft").weak().small());
                        }
                    }
                },
            );
        });
    });
    let response = ui.interact(
        profile_card.response.rect,
        ui.scope_id().with("profile-card"),
        egui::Sense::click(),
    );
    if response.clicked() {
        action = Some(SidebarAction::Screen(Screen::SignIn));
    }

    ui.add_space(14.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("INSTANCES").weak().small().strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("+").on_hover_text("Create instance").clicked() {
                action = Some(SidebarAction::NewInstance);
            }
        });
    });

    let list_height = (ui.available_height() - 150.0).max(90.0);
    egui::ScrollArea::vertical()
        .id_salt("sidebar-instances")
        .max_height(list_height)
        .auto_shrink(false)
        .show(ui, |ui| {
            if state.instances.is_empty() {
                ui.label(egui::RichText::new("No instances yet").weak().small());
                ui.label(egui::RichText::new("Use + to create one").weak().small());
            }
            for instance in &state.instances {
                let selected = state.selected_instance.as_deref() == Some(instance.id.as_str());
                let row_width = ui.available_width();
                let base_fill = if selected {
                    theme::accent().gamma_multiply(0.24)
                } else {
                    theme::SURFACE
                };
                let fill = base_fill;
                let row = egui::Frame::new()
                    .fill(fill)
                    .stroke(egui::Stroke::new(
                        1.0,
                        if selected {
                            theme::accent().gamma_multiply(0.45)
                        } else {
                            egui::Color32::TRANSPARENT
                        },
                    ))
                    .corner_radius(egui::CornerRadius::same(9))
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |row_ui| {
                        row_ui.set_width((row_width - 16.0).max(1.0));
                        row_ui.horizontal(|row_ui| {
                            sidebar_instance_icon(row_ui, instance, 34.0);
                            row_ui.add_space(8.0);
                            row_ui.vertical(|text_ui| {
                                text_ui.set_min_width((row_width - 76.0).max(70.0));
                                text_ui.set_max_width((row_width - 76.0).max(70.0));
                                text_ui.label(egui::RichText::new(&instance.name).strong());
                                text_ui.label(
                                    egui::RichText::new(format!(
                                        "{} | {}",
                                        instance.version,
                                        loader_label(&instance.loader)
                                    ))
                                    .weak()
                                    .size(12.5),
                                );
                            });
                        });
                    });
                let response = ui.interact(
                    row.response.rect,
                    ui.scope_id().with(("sidebar-instance-row", instance.id.clone())),
                    egui::Sense::click(),
                );
                if response.clicked() {
                    action = Some(SidebarAction::SelectInstance(instance.id.clone()));
                }
                ui.add_space(6.0);
            }
        });

    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        ui.add_space(8.0);
        let width = ui.available_width();
        let settings_label = if state.settings.language == "ru" {
            "Настройки"
        } else {
            "Settings"
        };
        if ui
            .add_sized([width, 38.0], egui::Button::new(settings_label))
            .clicked()
        {
            action = Some(SidebarAction::Screen(Screen::Settings));
        }
        ui.add_space(7.0);
        let width = ui.available_width();
        let home_label = if state.settings.language == "ru" {
            "Главная"
        } else {
            "Home"
        };
        if ui
            .add_sized([width, 38.0], egui::Button::new(home_label))
            .clicked()
        {
            action = Some(SidebarAction::Screen(Screen::Instances));
        }
    });

    action
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        while let Some(event) = self.core.try_event() {
            // Open the Microsoft verification page once for every fresh code.
            let verification_url = match &event {
                stl_core::Event::SignInCode { url, .. } => Some(url.clone()),
                _ => None,
            };
            let loaded_settings = match &event {
                stl_core::Event::Settings(settings) => Some((
                    settings.window_width,
                    settings.window_height,
                    settings.fullscreen,
                )),
                _ => None,
            };
            self.state.apply(event);
            if let Some((width, height, fullscreen)) = loaded_settings {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(fullscreen));
                if !fullscreen {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(
                        width, height,
                    )));
                }
            }
            if let Some(url) = verification_url {
                ctx.open_url(egui::OpenUrl::new_tab(url));
            }
        }
        self.sync_skin(ctx);
        if self.state.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Keep the launcher on the stock dark theme.
        let mut style = self.base_style.clone();
        style.spacing.item_spacing = egui::vec2(12.0, 12.0);
        style.spacing.button_padding = egui::vec2(15.0, 9.0);
        style.spacing.interact_size.y = 36.0;
        ctx.set_style_of(egui::Theme::Dark, style);
        let height = ui.available_height();
        ui.horizontal(|root| {
            root.spacing_mut().item_spacing.x = 0.0;
            let left = root.allocate_ui_with_layout(
                egui::vec2(SIDEBAR_WIDTH, height),
                egui::Layout::top_down(egui::Align::Min),
                |sidebar_ui| {
                    egui::Frame::new()
                        .fill(theme::SIDEBAR)
                        .inner_margin(egui::Margin::same(12))
                        .show(sidebar_ui, |sidebar_content| {
                            sidebar(
                                sidebar_content,
                                &self.state,
                                self.skin_texture.as_ref().map(|(_, texture)| texture),
                            )
                        })
                        .inner
                },
            );
            if let Some(action) = left.inner {
                match action {
                    SidebarAction::Screen(screen) => self.state.screen = screen,
                    SidebarAction::SelectInstance(id) => {
                        self.state.selected_instance = Some(id.clone());
                        self.state.screen = Screen::InstanceDetails;
                        self.state.files_loading = true;
                        self.core.send(stl_core::Command::RefreshInstanceFiles(id));
                    }
                    SidebarAction::NewInstance => {
                        screens::editor::open(
                            &mut self.state,
                            &self.core,
                            stl_core::Instance::default(),
                        )
                    }
                }
            }

            // A single restrained accent divider replaces egui's dark default
            // separator and visually joins the two panes into one surface.
            let (divider_rect, _) = root.allocate_exact_size(
                egui::vec2(2.0, height),
                egui::Sense::hover(),
            );
            root.painter().rect_filled(
                divider_rect.shrink2(egui::vec2(0.0, 8.0)),
                egui::CornerRadius::same(1),
                egui::Color32::from_rgb(43, 76, 59),
            );
            let content_width = root.available_width();
            root.allocate_ui_with_layout(
                egui::vec2(content_width, height),
                egui::Layout::top_down(egui::Align::Min),
                |content| {
                    egui::Frame::new()
                        .fill(egui::Color32::TRANSPARENT)
                        .inner_margin(egui::Margin::symmetric(22, 18))
                        .show(content, |content| {
                            content.horizontal(|header| {
                                header.heading(self.title());
                                header.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |header| {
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

                            self.notice(content);
                            content.separator();

                            let (state, core) = (&mut self.state, &self.core);
                            let ctx = content.ctx().clone();
                            match state.screen {
                                Screen::SignIn => screens::sign_in::show(content, state, core),
                                Screen::Instances => screens::instances::show(content, state, core),
                                Screen::InstanceDetails => {
                                    screens::instances::show_selected(content, state, core)
                                }
                                Screen::Editor => screens::editor::show(content, state, core),
                                Screen::Log => screens::log::show(content, state, core),
                                Screen::Settings => {
                                    screens::settings::show(content, state, core, &ctx)
                                }
                            }
                        })
                },
            );
        });

        self.show_season_progress(&ctx);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.core.send(Command::CancelJob);
    }
}
