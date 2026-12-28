use eframe::egui::{self, RichText};
use stl_core::{Command, Core};

use crate::state::{Screen, State};
use crate::theme;
use crate::ui;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LogLevel {
    Error,
    Warn,
    Debug,
    Info,
}

fn classify_line(line: &str) -> LogLevel {
    let upper = line.to_ascii_uppercase();
    if upper.contains("/ERROR")
        || upper.contains("/FATAL")
        || upper.contains("[ERROR]")
        || upper.contains("[FATAL]")
        || upper.contains("EXCEPTION")
        || upper.contains("CRASH")
    {
        LogLevel::Error
    } else if upper.contains("/WARN") || upper.contains("[WARN]") {
        LogLevel::Warn
    } else if upper.contains("/DEBUG") || upper.contains("/TRACE") || upper.contains("[DEBUG]") {
        LogLevel::Debug
    } else {
        LogLevel::Info
    }
}

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let ru = state.settings.language == "ru";
    let instance_id = state.log_instance_id.clone();
    let buffer = instance_id
        .as_deref()
        .map(|id| core.log_for(id))
        .unwrap_or_else(|| core.log());

    // Header card
    egui::Frame::group(ui.style())
        .inner_margin(egui::Margin::symmetric(16, 12))
        .corner_radius(egui::CornerRadius::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let row_width = ui.available_width();
            let title_width = (row_width - 82.0 - 104.0 - 12.0 * 3.0).max(140.0);
            ui.horizontal(|row| {
                row.spacing_mut().item_spacing.x = 12.0;

                if row
                    .add(
                        theme::outline(RichText::new(if ru { "← Назад" } else { "← Back" }).size(13.0))
                            .corner_radius(egui::CornerRadius::same(8))
                            .min_size(egui::vec2(82.0, 34.0)),
                    )
                    .clicked()
                {
                    if let Some(id) = instance_id.clone() {
                        state.selected_instance = Some(id);
                        state.screen = Screen::InstanceDetails;
                    } else {
                        state.screen = Screen::Instances;
                    }
                }

                row.allocate_ui_with_layout(
                    egui::vec2(title_width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |title_col| {
                        title_col.spacing_mut().item_spacing.y = 2.0;
                        let title = instance_id
                            .as_deref()
                            .map(|id| {
                                if ru {
                                    format!("{} — Логи", state.instance_name(id))
                                } else {
                                    format!("{} — Logs", state.instance_name(id))
                                }
                            })
                            .unwrap_or_else(|| {
                                if ru {
                                    "Логи игры".into()
                                } else {
                                    "Game logs".into()
                                }
                            });
                        ui::truncated_label(
                            title_col,
                            &title,
                            18.0,
                            true,
                            Some(egui::Color32::WHITE),
                            title_width,
                        );
                        let (badge_text, badge_color) = match (&state.running, state.exit_code) {
                            (Some(id), _) => (
                                if ru {
                                    format!("● Запущена · {}", state.instance_name(id))
                                } else {
                                    format!("● Running · {}", state.instance_name(id))
                                },
                                theme::accent(),
                            ),
                            (None, Some(Some(0))) => (
                                if ru {
                                    "✓ Завершена (код 0)".to_owned()
                                } else {
                                    "✓ Exited cleanly (code 0)".to_owned()
                                },
                                egui::Color32::from_rgb(74, 222, 128),
                            ),
                            (None, Some(Some(code))) => (
                                if ru {
                                    format!("✕ Завершена с ошибкой (код {code})")
                                } else {
                                    format!("✕ Exited with code {code}")
                                },
                                theme::ERROR,
                            ),
                            (None, Some(None)) => (
                                if ru {
                                    "■ Остановлена пользователем".to_owned()
                                } else {
                                    "■ Stopped by user".to_owned()
                                },
                                theme::WARNING,
                            ),
                            (None, None) => (
                                if ru {
                                    "Ожидание запуска".to_owned()
                                } else {
                                    "Idle".to_owned()
                                },
                                theme::TEXT_MUTED,
                            ),
                        };
                        ui::truncated_label(
                            title_col,
                            &badge_text,
                            12.0,
                            false,
                            Some(badge_color),
                            title_width,
                        );
                    },
                );

                row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |right| {
                    if state.running.is_some() {
                        if right
                            .add(
                                theme::danger(
                                    RichText::new(if ru { "■ Стоп" } else { "■ Stop" })
                                        .strong()
                                        .size(13.5)
                                        .color(egui::Color32::WHITE),
                                )
                                .corner_radius(egui::CornerRadius::same(8))
                                .min_size(egui::vec2(104.0, 36.0)),
                            )
                            .clicked()
                        {
                            core.send(Command::StopGame);
                        }
                    } else if let Some(id) = instance_id.clone() {
                        let idle = !state.busy();
                        if right
                            .add_enabled(
                                idle,
                                theme::primary(if ru { "Запустить" } else { "Play" })
                                    .min_size(egui::vec2(104.0, 36.0)),
                            )
                            .clicked()
                        {
                            if !state.account.is_signed_in() {
                                let msg = if ru {
                                    "Для запуска игры войдите в аккаунт (Microsoft или по нику) в Настройках → Основные."
                                } else {
                                    "Sign in (Microsoft or offline nickname) in Settings → General to launch the game."
                                };
                                state.push_notice(crate::state::Notice::error(msg.to_owned()));
                                if !state.settings_open {
                                    state.settings_snapshot = Some(state.settings.clone());
                                }
                                state.settings_tab = crate::state::SettingsTab::General;
                                state.settings_open = true;
                            } else {
                                core.send(Command::Play(id));
                            }
                        }
                    }
                });
            });
        });

    ui.add_space(10.0);

    // Collect filtered lines & counts
    let (total_count, warn_count, err_count, filtered) = {
        let guard = buffer.lock().unwrap();
        let needle = state.log_search.trim().to_ascii_lowercase();
        let mut warns = 0usize;
        let mut errs = 0usize;
        let mut out = Vec::with_capacity(guard.lines.len().min(512));
        for (idx, line) in guard.lines.iter().enumerate() {
            let level = classify_line(line);
            match level {
                LogLevel::Warn => warns += 1,
                LogLevel::Error => errs += 1,
                _ => {}
            }
            let level_ok = match state.log_level_filter {
                1 => matches!(level, LogLevel::Warn | LogLevel::Error),
                2 => level == LogLevel::Error,
                _ => true,
            };
            if !level_ok {
                continue;
            }
            if !needle.is_empty() && !line.to_ascii_lowercase().contains(&needle) {
                continue;
            }
            out.push((idx + 1, level, line.clone()));
        }
        (guard.lines.len(), warns, errs, out)
    };

    // Single-row toolbar: search, filters and actions stay on one level.
    // The row scrolls horizontally if the window is too narrow instead of
    // wrapping buttons onto another line or overlapping them.
    let search_width = (ui.available_width() - 590.0).clamp(150.0, 220.0);
    egui::ScrollArea::horizontal()
        .id_salt("blaze-log-toolbar")
        .auto_shrink([false, true])
        .show(ui, |bar| {
            bar.spacing_mut().interact_size.y = 32.0;
            bar.horizontal(|row| {
                row.spacing_mut().item_spacing.x = 6.0;

                let search = row.add_sized(
                    [search_width, 32.0],
                    egui::TextEdit::singleline(&mut state.log_search)
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text(if ru {
                            "Поиск по логам…"
                        } else {
                            "Search logs…"
                        }),
                );
                if search.changed() {
                    state.log_copied = false;
                }

                if level_pill(
                    row,
                    &format!("{} ({total_count})", if ru { "Все" } else { "All" }),
                    state.log_level_filter == 0,
                    theme::accent(),
                )
                .clicked()
                {
                    state.log_level_filter = 0;
                }
                if level_pill(
                    row,
                    &format!("WARN ({warn_count})"),
                    state.log_level_filter == 1,
                    theme::WARNING,
                )
                .clicked()
                {
                    state.log_level_filter = 1;
                }
                if level_pill(
                    row,
                    &format!("ERROR ({err_count})"),
                    state.log_level_filter == 2,
                    theme::ERROR,
                )
                .clicked()
                {
                    state.log_level_filter = 2;
                }

                let auto_scroll = !state.log_auto_scroll_disabled;
                if level_pill(
                    row,
                    if ru {
                        "Автопрокрутка"
                    } else {
                        "Auto-scroll"
                    },
                    auto_scroll,
                    theme::accent(),
                )
                .clicked()
                {
                    state.log_auto_scroll_disabled = auto_scroll;
                }

                let copy_text = if state.log_copied {
                    if ru { "Скопировано" } else { "Copied" }
                } else if ru {
                    "Копировать"
                } else {
                    "Copy"
                };
                if row
                    .add(
                        theme::neutral(copy_text)
                            .min_size(egui::vec2(110.0, 32.0))
                            .corner_radius(egui::CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    let content = filtered
                        .iter()
                        .map(|(_, _, line)| line.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    row.ctx().copy_text(content);
                    state.log_copied = true;
                }

                if row
                    .add(
                        theme::neutral(if ru { "Очистить" } else { "Clear" })
                            .min_size(egui::vec2(84.0, 32.0))
                            .corner_radius(egui::CornerRadius::same(8)),
                    )
                    .clicked()
                {
                    buffer.lock().unwrap().lines.clear();
                    state.log_copied = false;
                }
            });
        });

    ui.add_space(10.0);

    // Terminal output area
    let available = ui.available_size();
    egui::Frame::new()
        .fill(theme::BG)
        .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |term| {
            term.set_min_size(egui::vec2(
                (available.x - 24.0).max(120.0),
                (available.y - 24.0).max(160.0),
            ));

            if filtered.is_empty() {
                term.centered_and_justified(|empty| {
                    empty.label(
                        RichText::new(if total_count == 0 {
                            if ru {
                                "Вывод игры появится здесь после запуска."
                            } else {
                                "Game output will appear here once launched."
                            }
                        } else if ru {
                            "Нет строк, подходящих под текущий фильтр."
                        } else {
                            "No log lines match the current filter."
                        })
                        .color(theme::TEXT_MUTED)
                        .size(13.0),
                    );
                });
                return;
            }

            let row_height = term.text_style_height(&egui::TextStyle::Monospace).max(16.0);
            egui::ScrollArea::both()
                .id_salt("blaze-instance-logs-scroll")
                .auto_shrink([false, false])
                .stick_to_bottom(!state.log_auto_scroll_disabled)
                .show_rows(term, row_height, filtered.len(), |scroll, range| {
                    for (line_no, level, text) in &filtered[range] {
                        let color = match level {
                            LogLevel::Error => theme::ERROR,
                            LogLevel::Warn => theme::WARNING,
                            LogLevel::Debug => theme::TEXT_MUTED,
                            LogLevel::Info => egui::Color32::from_rgb(220, 224, 232),
                        };
                        scroll.horizontal(|row| {
                            row.spacing_mut().item_spacing.x = 10.0;
                            row.label(
                                RichText::new(format!("{line_no:>5}"))
                                    .monospace()
                                    .size(11.5)
                                    .color(theme::TEXT_MUTED.gamma_multiply(0.55)),
                            );
                            row.add(
                                egui::Label::new(
                                    RichText::new(text).monospace().size(12.0).color(color),
                                )
                                .extend()
                                .selectable(true),
                            );
                        });
                    }
                });
        });
}

fn level_pill(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    accent: egui::Color32,
) -> egui::Response {
    let text_color = if active { accent } else { theme::TEXT_MUTED };
    ui.add(
        theme::tonal(
            RichText::new(label).size(12.0).strong().color(text_color),
            active,
            theme::SURFACE,
            accent,
        )
        .corner_radius(egui::CornerRadius::same(8))
        .min_size(egui::vec2(0.0, 32.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}
