use eframe::egui::{self, RichText};
use stl_core::{Command, Core};

use crate::state::{Account, State};
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let russian = state.settings.language == "ru";
    let top_space = ((ui.available_height() - 360.0) * 0.32).max(24.0);
    ui.add_space(top_space);

    let card_width = 440.0_f32.min((ui.available_width() - 32.0).max(280.0));
    ui.horizontal(|outer| {
        let side = ((outer.available_width() - card_width) * 0.5).max(0.0);
        outer.add_space(side);
        egui::Frame::new()
            .fill(theme::SURFACE)
            .stroke(egui::Stroke::new(1.0, theme::SURFACE_HI))
            .corner_radius(egui::CornerRadius::same(12))
            .inner_margin(egui::Margin::same(26))
            .show(outer, |card| {
                card.set_width(card_width - 52.0);
                card.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    ui.label(
                        RichText::new("Blaze")
                            .strong()
                            .size(26.0)
                            .color(egui::Color32::WHITE),
                    );
                    ui.label(
                        RichText::new(if russian {
                            "Вход в аккаунт Minecraft"
                        } else {
                            "Sign in to Minecraft"
                        })
                        .weak()
                        .size(13.0),
                    );

                    if matches!(state.account, Account::SignedOut) {
                        ui.add_space(4.0);
                        ui.horizontal(|tabs| {
                            let pill_w = ((tabs.available_width() - 8.0) * 0.5).max(110.0);
                            let msa_active = !state.sign_in_mode_offline;
                            if mode_pill(
                                tabs,
                                if russian {
                                    "Лицензия (Microsoft)"
                                } else {
                                    "Microsoft Account"
                                },
                                msa_active,
                                pill_w,
                            )
                            .clicked()
                            {
                                state.sign_in_mode_offline = false;
                                state.sign_in_error = None;
                            }
                            if mode_pill(
                                tabs,
                                if russian {
                                    "По нику (Оффлайн)"
                                } else {
                                    "Offline Nickname"
                                },
                                !msa_active,
                                pill_w,
                            )
                            .clicked()
                            {
                                state.sign_in_mode_offline = true;
                                state.sign_in_error = None;
                            }
                        });
                        ui.add_space(4.0);
                    }

                    match &state.account {
                        Account::Checking => {
                            ui.add_space(8.0);
                            ui.spinner();
                            ui.label(if russian {
                                "Проверка аккаунта…"
                            } else {
                                "Checking your account…"
                            });
                        }
                        Account::SignedOut => {
                            if state.sign_in_mode_offline {
                                ui.label(
                                    RichText::new(if russian {
                                        "Введите ник (3–16 латинских букв, цифр или «_»):"
                                    } else {
                                        "Enter a nickname (3–16 letters, digits or '_'):"
                                    })
                                    .size(12.5)
                                    .color(theme::TEXT_MUTED),
                                );
                                ui.add_sized(
                                    [ui.available_width().min(280.0), 36.0],
                                    egui::TextEdit::singleline(&mut state.offline_nick_input).align(egui::Align2::LEFT_CENTER)
                                        .hint_text("Steve")
                                        .align(egui::Align2::CENTER_CENTER),
                                );
                                if let Some(error) = &state.sign_in_error {
                                    ui.colored_label(theme::ERROR, error);
                                }
                                let nick = state.offline_nick_input.trim().to_owned();
                                if ui
                                    .add_enabled(
                                        !nick.is_empty(),
                                        theme::primary(if russian {
                                            "Войти по нику"
                                        } else {
                                            "Continue offline"
                                        }),
                                    )
                                    .clicked()
                                {
                                    state.sign_in_error = None;
                                    core.send(Command::SignInOffline(nick));
                                }
                            } else {
                                ui.label(
                                    RichText::new(if russian {
                                        "Войдите с аккаунтом Microsoft, на котором куплен Minecraft: Java Edition."
                                    } else {
                                        "Sign in with the Microsoft account that owns Minecraft: Java Edition."
                                    })
                                    .size(12.5)
                                    .color(theme::TEXT_MUTED),
                                );
                                if let Some(error) = &state.sign_in_error {
                                    ui.colored_label(theme::ERROR, error);
                                }
                                let label = if state.sign_in_error.is_some() {
                                    if russian { "Попробовать снова" } else { "Try again" }
                                } else if russian {
                                    "Войти через Microsoft"
                                } else {
                                    "Sign in with Microsoft"
                                };
                                if ui.add(theme::primary(label)).clicked() {
                                    state.sign_in_error = None;
                                    state.account = Account::Requesting;
                                    core.send(Command::SignIn);
                                }
                            }
                        }
                        Account::Requesting => {
                            ui.add_space(6.0);
                            ui.spinner();
                            ui.label(
                                RichText::new(if russian {
                                    "Запрос кода авторизации…"
                                } else {
                                    "Requesting sign-in code…"
                                })
                                .size(12.5)
                                .color(theme::TEXT_MUTED),
                            );
                            if ui
                                .add(theme::neutral(if russian { "Отмена" } else { "Cancel" }))
                                .clicked()
                            {
                                core.send(Command::CancelSignIn);
                                state.account = Account::SignedOut;
                            }
                        }
                        Account::Waiting { code, url } => {
                            ui.label(
                                RichText::new(if russian {
                                    "Введите этот код на странице Microsoft:"
                                } else {
                                    "Enter this code on the Microsoft sign-in page:"
                                })
                                .size(12.5)
                                .color(theme::TEXT_MUTED),
                            );
                            egui::Frame::new()
                                .fill(theme::BG)
                                .stroke(egui::Stroke::new(
                                    1.0,
                                    theme::accent().gamma_multiply(0.55),
                                ))
                                .corner_radius(egui::CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(18, 12))
                                .show(ui, |code_box| {
                                    code_box.label(
                                        RichText::new(code)
                                            .monospace()
                                            .size(28.0)
                                            .strong()
                                            .color(egui::Color32::WHITE),
                                    );
                                });
                            ui.horizontal(|btns| {
                                let w = 228.0_f32.min(btns.available_width());
                                btns.add_space(((btns.available_width() - w) * 0.5).max(0.0));
                                if btns
                                    .add(
                                        theme::neutral(if russian {
                                            "Копировать код"
                                        } else {
                                            "Copy Code"
                                        })
                                        .corner_radius(egui::CornerRadius::same(8))
                                        .min_size(egui::vec2(150.0, 32.0)),
                                    )
                                    .clicked()
                                {
                                    btns.ctx().copy_text(code.clone());
                                }
                                if btns
                                    .add(
                                        theme::neutral(if russian {
                                            "Копировать URL"
                                        } else {
                                            "Copy Link"
                                        })
                                        .corner_radius(egui::CornerRadius::same(8))
                                        .min_size(egui::vec2(150.0, 32.0)),
                                    )
                                    .clicked()
                                {
                                    btns.ctx().copy_text(url.clone());
                                }
                            });
                            ui.hyperlink_to(
                                if russian {
                                    "Открыть страницу входа Microsoft"
                                } else {
                                    "Open Microsoft sign-in page"
                                },
                                url,
                            );
                            ui.spinner();
                            if ui
                                .add(theme::neutral(if russian { "Отмена" } else { "Cancel" }))
                                .clicked()
                            {
                                core.send(Command::CancelSignIn);
                                state.account = Account::SignedOut;
                            }
                        }
                        Account::SignedIn { name, .. } => {
                            ui.label(if russian {
                                format!("Вход выполнен (Microsoft): {name}")
                            } else {
                                format!("Signed in as {name} (Microsoft).")
                            });
                            if ui
                                .add(theme::danger_soft(
                                    RichText::new(if russian { "Выйти" } else { "Sign out" })
                                        .color(theme::ERROR),
                                ))
                                .clicked()
                            {
                                core.send(Command::SignOut);
                            }
                        }
                        Account::Offline { name, .. } => {
                            ui.label(if russian {
                                format!("Оффлайн-аккаунт: {name}")
                            } else {
                                format!("Offline account: {name}")
                            });
                            if ui
                                .add(theme::danger_soft(
                                    RichText::new(if russian { "Выйти" } else { "Sign out" })
                                        .color(theme::ERROR),
                                ))
                                .clicked()
                            {
                                core.send(Command::SignOut);
                            }
                        }
                    }
                });
            });
    });
}

fn mode_pill(ui: &mut egui::Ui, label: &str, active: bool, width: f32) -> egui::Response {
    let text_color = if active {
        theme::accent()
    } else {
        theme::TEXT_MUTED
    };
    ui.add(
        theme::tonal(
            RichText::new(label).color(text_color).strong().size(12.0),
            active,
            theme::BG,
            theme::accent(),
        )
        .corner_radius(egui::CornerRadius::same(8))
        .min_size(egui::vec2(width, 32.0)),
    )
}
