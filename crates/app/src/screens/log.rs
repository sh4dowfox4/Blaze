use eframe::egui;
use stl_core::{Command, Core};

use crate::state::State;
use crate::theme;

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let buffer = state
        .log_instance_id
        .as_deref()
        .map(|id| core.log_for(id))
        .unwrap_or_else(|| core.log());
    ui.horizontal_wrapped(|ui| {
        let title = state
            .log_instance_id
            .as_ref()
            .map(|id| format!("{} - Logs", state.instance_name(id)))
            .unwrap_or_else(|| "Game log".into());
        ui.heading(title);
        match (&state.running, state.exit_code) {
            (Some(id), _) => {
                ui.label(format!("{} is running", state.instance_name(id)));
                if ui.button("Stop game").clicked() {
                    core.send(Command::StopGame);
                }
            }
            (None, Some(Some(0))) => {
                ui.label("Game closed (exit code 0)");
            }
            (None, Some(Some(code))) => {
                ui.colored_label(theme::ERROR, format!("Game exited with code {code}"));
            }
            (None, Some(None)) => {
                ui.colored_label(theme::WARNING, "Game was stopped");
            }
            (None, None) => {}
        }
        if ui.button("Copy all").clicked() {
            let lines = &buffer.lock().unwrap().lines;
            ui.ctx()
                .copy_text(lines.iter().cloned().collect::<Vec<_>>().join("\n"));
        }
    });

    let buffer = buffer.lock().unwrap();
    if buffer.lines.is_empty() {
        ui.label("Game output appears here.");
    }
    let height = ui.text_style_height(&egui::TextStyle::Monospace);
    // Only the visible rows are laid out.
    egui::ScrollArea::both()
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show_rows(ui, height, buffer.lines.len(), |ui, range| {
            for line in buffer.lines.range(range) {
                ui.add(egui::Label::new(egui::RichText::new(line).monospace()).extend());
            }
        });
}
