use eframe::egui::{self, RichText};
use stl_core::{Command, Core};

use crate::state::{Account, State};
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.2).min(100.0));
        ui.heading("stlauncher");
        match &state.account {
            Account::Checking => {
                ui.spinner();
                ui.label("Checking your account...");
            }
            Account::SignedOut => {
                ui.label("Sign in with the Microsoft account that owns Minecraft: Java Edition.");
                if let Some(error) = &state.sign_in_error {
                    ui.colored_label(theme::ERROR, error);
                }
                let label = if state.sign_in_error.is_some() {
                    "Try again"
                } else {
                    "Sign in with Microsoft"
                };
                if ui
                    .add(theme::primary_with_opacity(
                        label,
                        state.settings.button_opacity,
                    ))
                    .clicked()
                {
                    state.sign_in_error = None;
                    state.account = Account::Requesting;
                    core.send(Command::SignIn);
                }
            }
            Account::Requesting => {
                ui.spinner();
                if ui.button("Cancel").clicked() {
                    core.send(Command::CancelSignIn);
                    state.account = Account::SignedOut;
                }
            }
            Account::Waiting { code, url } => {
                ui.label("Enter this code on the Microsoft sign-in page:");
                ui.horizontal(|ui| {
                    ui.label(RichText::new(code).monospace().size(32.0).strong());
                    if ui.button("Copy Code").clicked() {
                        ui.ctx().copy_text(code.clone());
                    }
                });
                ui.hyperlink_to("Open Microsoft sign-in page", url);
                if ui.button("Copy link").clicked() {
                    ui.ctx().copy_text(url.clone());
                }
                ui.spinner();
                if ui.button("Cancel").clicked() {
                    core.send(Command::CancelSignIn);
                    state.account = Account::SignedOut;
                }
            }
            Account::SignedIn { name, .. } => {
                ui.label(format!("Signed in as {name}."));
                if ui.button("Sign out").clicked() {
                    core.send(Command::SignOut);
                }
            }
        }
    });
}
