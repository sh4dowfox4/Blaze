use eframe::egui::{self, RichText};
use stl_core::{Command, Core};

use crate::state::{Account, State};
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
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
                        RichText::new(crate::i18n::tr("signin.subtitle"))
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
                                &crate::i18n::tr("signin.microsoft_account"),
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
                                &crate::i18n::tr("signin.offline_nickname"),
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
                            ui.label(crate::i18n::tr("signin.checking"));
                        }
                        Account::SignedOut => {
                            if state.sign_in_mode_offline {
                                ui.label(
                                    RichText::new(crate::i18n::tr("signin.offline_nick_label"))
                                        .size(12.5)
                                        .color(theme::TEXT_MUTED),
                                );
                                ui.add_sized(
                                    [ui.available_width().min(280.0), 36.0],
                                    egui::TextEdit::singleline(&mut state.offline_nick_input)
                                        .align(egui::Align2::LEFT_CENTER)
                                        .hint_text(crate::i18n::tr("signin.nick_hint"))
                                        .align(egui::Align2::CENTER_CENTER),
                                );
                                if let Some(error) = &state.sign_in_error {
                                    ui.colored_label(theme::ERROR, error);
                                }
                                let nick = state.offline_nick_input.trim().to_owned();
                                if ui
                                    .add_enabled(
                                        !nick.is_empty(),
                                        theme::primary(&crate::i18n::tr("signin.continue_offline")),
                                    )
                                    .clicked()
                                {
                                    state.sign_in_error = None;
                                    core.send(Command::SignInOffline(nick));
                                }
                            } else {
                                ui.label(
                                    RichText::new(crate::i18n::tr("signin.microsoft_desc"))
                                        .size(12.5)
                                        .color(theme::TEXT_MUTED),
                                );
                                if let Some(error) = &state.sign_in_error {
                                    ui.colored_label(theme::ERROR, error);
                                }
                                let label = if state.sign_in_error.is_some() {
                                    crate::i18n::tr("common.retry")
                                } else {
                                    crate::i18n::tr("signin.sign_in_with_microsoft")
                                };
                                if ui.add(theme::primary(&label)).clicked() {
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
                                RichText::new(crate::i18n::tr("signin.requesting"))
                                    .size(12.5)
                                    .color(theme::TEXT_MUTED),
                            );
                            if ui
                                .add(theme::neutral(crate::i18n::tr("common.cancel")))
                                .clicked()
                            {
                                core.send(Command::CancelSignIn);
                                state.account = Account::SignedOut;
                            }
                        }
                        Account::Waiting { code, url } => {
                            ui.label(
                                RichText::new(crate::i18n::tr("signin.waiting_code"))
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
                                        theme::neutral(crate::i18n::tr("signin.copy_code"))
                                            .corner_radius(egui::CornerRadius::same(8))
                                            .min_size(egui::vec2(150.0, 32.0)),
                                    )
                                    .clicked()
                                {
                                    btns.ctx().copy_text(code.clone());
                                }
                                if btns
                                    .add(
                                        theme::neutral(crate::i18n::tr("signin.copy_link"))
                                            .corner_radius(egui::CornerRadius::same(8))
                                            .min_size(egui::vec2(150.0, 32.0)),
                                    )
                                    .clicked()
                                {
                                    btns.ctx().copy_text(url.clone());
                                }
                            });
                            ui.hyperlink_to(crate::i18n::tr("signin.open_microsoft_page"), url);
                            ui.spinner();
                            if ui
                                .add(theme::neutral(crate::i18n::tr("common.cancel")))
                                .clicked()
                            {
                                core.send(Command::CancelSignIn);
                                state.account = Account::SignedOut;
                            }
                        }
                        Account::SignedIn { name, .. } => {
                            ui.label(
                                crate::i18n::tr("signin.signed_in_ms").replace("{name}", name),
                            );
                            if ui
                                .add(theme::danger_soft(
                                    RichText::new(crate::i18n::tr("signin.sign_out"))
                                        .color(theme::ERROR),
                                ))
                                .clicked()
                            {
                                core.send(Command::SignOut);
                            }
                        }
                        Account::Offline { name, .. } => {
                            ui.label(
                                crate::i18n::tr("signin.offline_account").replace("{name}", name),
                            );
                            if ui
                                .add(theme::danger_soft(
                                    RichText::new(crate::i18n::tr("signin.sign_out"))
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
