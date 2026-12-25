/*
use std::sync::atomic::Ordering;

use eframe::egui;
use stl_core::{Command, Core, JobKind};

use crate::state::State;
use crate::theme;

const MB: f64 = 1024.0 * 1024.0;

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    ui.heading("Downloads");
    let Some(job) = &state.job else {
        ui.label("Nothing is downloading.");
        return;
    };
    let verb = match job.kind {
        JobKind::Play => "Preparing",
        #[cfg(feature = "test-launch")]
        JobKind::PlayDemo => "Preparing the demo of",
        JobKind::Repair => "Repairing",
    };
    ui.label(format!("{verb} {}", state.instance_name(&job.instance)));

    let progress = core.progress();
    let load = |v: &std::sync::atomic::AtomicU64| v.load(Ordering::Relaxed);
    let (done, total) = (load(&progress.files_done), load(&progress.files_total));
    let (bytes, size) = (load(&progress.bytes_done), load(&progress.bytes_total));

    match &job.result {
        None => {
            ui.label(format!("{}...", job.stage));
            if total > 0 {
                let fraction = if size > 0 {
                    bytes as f32 / size as f32
                } else {
                    done as f32 / total as f32
                };
                ui.add(egui::ProgressBar::new(fraction.min(1.0)).show_percentage());
                ui.label(format!(
                    "{done} of {total} files | {:.1} of {:.1} MB",
                    bytes as f64 / MB,
                    size as f64 / MB
                ));
            } else {
                ui.spinner();
            }
            if ui.button("Cancel").clicked() {
                core.send(Command::CancelJob);
            }
        }
        Some(Ok(count)) => {
            ui.label(match count {
                0 => "Done. All files were already in order.".to_owned(),
                n => format!("Done. Downloaded {n} files."),
            });
        }
        Some(Err(error)) => {
            ui.colored_label(theme::ERROR, error);
            if ui
                .add(theme::primary_with_opacity(
                    "Retry",
                    state.settings.button_opacity,
                ))
                .clicked()
            {
                core.send(match job.kind {
                    JobKind::Play => Command::Play(job.instance.clone()),
                    #[cfg(feature = "test-launch")]
                    JobKind::PlayDemo => Command::PlayDemo {
                        instance: job.instance.clone(),
                        nickname: state.nickname.clone(),
                    },
                    JobKind::Repair => Command::Repair(job.instance.clone()),
                });
            }
        }
    }
}
*/ // dead code