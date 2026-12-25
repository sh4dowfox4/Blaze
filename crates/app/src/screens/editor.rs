use std::path::PathBuf;

use eframe::egui;
use stl_core::{Command, Core, Instance, Loader, LoaderKind, VersionKind};

use crate::state::{Editor, Screen, State};
use crate::theme;

pub fn open(state: &mut State, core: &Core, mut draft: Instance) {
    if draft.version.is_empty() {
        draft.version = state.latest_release().unwrap_or("").into();
    }
    if draft.id.is_empty() {
        draft.memory_mb = state.settings.default_memory_mb;
    }
    let snapshots = state
        .versions
        .iter()
        .any(|v| v.id == draft.version && v.kind == VersionKind::Snapshot);
    if state.versions.is_empty() && !state.versions_loading {
        load_versions(state, core);
    }
    // A failed loader list is retried the next time the editor opens.
    state.loaders.retain(|_, l| l.is_ok());
    state.editor = Editor {
        draft,
        snapshots,
        filter: String::new(),
    };
    state.screen = Screen::Editor;
}

fn load_versions(state: &mut State, core: &Core) {
    state.versions_loading = true;
    state.versions_error = None;
    core.send(Command::LoadVersions);
}

fn versions(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    if state.versions_loading {
        ui.spinner();
    }
    if let Some(error) = state.versions_error.clone() {
        ui.colored_label(theme::ERROR, error);
        if ui.button("Retry").clicked() {
            load_versions(state, core);
        }
    }
    if state.versions_offline {
        ui.colored_label(theme::WARNING, "Offline: showing the saved version list.");
    }
    let editor = &mut state.editor;
    ui.horizontal_wrapped(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut editor.filter)
                .hint_text("Search")
                .desired_width(150.0),
        );
        ui.checkbox(&mut editor.snapshots, "Snapshots");
    });
    let shown: Vec<&str> = state
        .versions
        .iter()
        .filter(|v| v.kind == VersionKind::Release || editor.snapshots)
        .filter(|v| v.id.contains(editor.filter.trim()))
        .map(|v| v.id.as_str())
        .collect();
    let height = ui.text_style_height(&egui::TextStyle::Button) + 8.0;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("versions")
            .max_height(150.0)
            .auto_shrink(false)
            .show_rows(ui, height, shown.len(), |ui, range| {
                for &id in &shown[range] {
                    if ui
                        .selectable_label(editor.draft.version == id, id)
                        .clicked()
                    {
                        editor.draft.version = id.to_owned();
                    }
                }
            });
    });
}

fn loader(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    let current_kind = state.editor.draft.loader.kind();
    ui.label("Mod loader");
    ui.horizontal_wrapped(|ui| {
        for (kind, label) in [
            (LoaderKind::Vanilla, "Vanilla"),
            (LoaderKind::Fabric, "Fabric"),
            (LoaderKind::Forge, "Forge"),
            (LoaderKind::NeoForge, "NeoForge"),
        ] {
            if ui.selectable_label(current_kind == kind, label).clicked() && current_kind != kind {
                state.editor.draft.loader = match kind {
                    LoaderKind::Vanilla => Loader::Vanilla,
                    LoaderKind::Fabric => Loader::Fabric { version: String::new() },
                    LoaderKind::Forge => Loader::Forge { version: String::new() },
                    LoaderKind::NeoForge => Loader::NeoForge { version: String::new() },
                };
            }
        }
    });

    let kind = state.editor.draft.loader.kind();
    if kind == LoaderKind::Vanilla || state.editor.draft.version.is_empty() {
        return;
    }
    let game_version = state.editor.draft.version.clone();
    let loader_version = match &mut state.editor.draft.loader {
        Loader::Fabric { version }
        | Loader::Forge { version }
        | Loader::NeoForge { version } => version,
        Loader::Vanilla => return,
    };
    let key = (kind, game_version.clone());
    match state.loaders.get(&key) {
        None => {
            state.loaders.insert(key, Err(String::new()));
            core.send(Command::LoadLoaders { game_version, loader: kind });
        }
        Some(Err(e)) if e.is_empty() => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(format!("Loading {kind:?} versions..."));
            });
        }
        Some(Err(e)) => {
            ui.colored_label(theme::ERROR, e);
            if ui.button("Retry").clicked() {
                state.loaders.remove(&key);
            }
        }
        Some(Ok(list)) if list.is_empty() => {
            ui.label(format!("{kind:?} does not support this Minecraft version."));
        }
        Some(Ok(list)) => {
            if !list.iter().any(|v| v.version == *loader_version) {
                let best = list.iter().find(|v| v.recommended).unwrap_or(&list[0]);
                *loader_version = best.version.clone();
            }
            let selected = list.iter().find(|v| v.version == *loader_version)
                .map(|version| {
                    if version.recommended {
                        format!("{} - recommended", version.version)
                    } else {
                        version.version.clone()
                    }
                })
                .unwrap_or_else(|| loader_version.clone());
            egui::ComboBox::from_label(format!("{kind:?} version"))
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for item in list {
                        let label = if item.recommended {
                            format!("{} - recommended", item.version)
                        } else if let Some(channel) = &item.channel {
                            format!("{} - {channel}", item.version)
                        } else {
                            item.version.clone()
                        };
                        ui.selectable_value(loader_version, item.version.clone(), label);
                    }
                });
        }
    }
}


fn detected_java() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(if cfg!(windows) { "java.exe" } else { "java" });
            if candidate.is_file() && !paths.contains(&candidate) {
                paths.push(candidate);
            }
        }
    }
    #[cfg(target_os = "linux")]
    if let Ok(entries) = std::fs::read_dir("/usr/lib/jvm") {
        for entry in entries.flatten() {
            let candidate = entry.path().join("bin/java");
            if candidate.is_file() && !paths.contains(&candidate) {
                paths.push(candidate);
            }
        }
    }
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        let java_executable = if cfg!(windows) { "java.exe" } else { "java" };
        let candidate = PathBuf::from(home).join("bin").join(java_executable);
        if candidate.is_file() && !paths.contains(&candidate) {
            paths.push(candidate);
        }
    }
    paths
}

fn runtime(ui: &mut egui::Ui, draft: &mut Instance) {
    ui.add(
        egui::Slider::new(&mut draft.memory_mb, 1024..=16384)
            .step_by(512.0)
            .suffix(" MB")
            .text("Memory"),
    );
    ui.label("Java runtime (automatic uses launcher detection)");
    let candidates = detected_java();
    egui::ComboBox::from_label("Detected Java installations")
        .selected_text(
            draft
                .java_path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "Automatic".into()),
        )
        .show_ui(ui, |ui| {
            if ui.selectable_label(draft.java_path.is_none(), "Automatic").clicked() {
                draft.java_path = None;
            }
            for candidate in &candidates {
                let selected = draft.java_path.as_ref() == Some(candidate);
                if ui
                    .selectable_label(selected, candidate.display().to_string())
                    .clicked()
                {
                    draft.java_path = Some(candidate.clone());
                }
            }
        });
    ui.label("Or enter a Java executable path manually");
    let mut path = draft
        .java_path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    if ui
        .add(egui::TextEdit::singleline(&mut path).desired_width(f32::INFINITY))
        .changed()
    {
        draft.java_path = (!path.trim().is_empty()).then(|| PathBuf::from(path));
    }
    ui.label("JVM arguments");
    ui.add(egui::TextEdit::singleline(&mut draft.jvm_args).desired_width(f32::INFINITY));
}

pub fn show(ui: &mut egui::Ui, state: &mut State, core: &Core) {
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            let editor_width = ui.available_width().min(520.0);
            ui.set_max_width(editor_width);
            ui.heading(if state.editor.draft.id.is_empty() {
                "New instance"
            } else {
                "Edit instance"
            });
            ui.label("Name");
            ui.add(
                egui::TextEdit::singleline(&mut state.editor.draft.name)
                    .desired_width(f32::INFINITY),
            );
            ui.label(format!("Version: {}", state.editor.draft.version));
            ui.label("Instance icon");
            let mut icon_path = state
                .editor
                .draft
                .icon_path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut icon_path)
                        .desired_width(ui.available_width() - 100.0)
                        .hint_text("Optional image file"),
                );
                if ui.button("Browse…").clicked() {
                    if let Some(file) = rfd::FileDialog::new()
                        .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
                        .pick_file()
                    {
                        icon_path = file.display().to_string();
                    }
                }
            });
            state.editor.draft.icon_path = (!icon_path.trim().is_empty())
                .then(|| PathBuf::from(icon_path));
            versions(ui, state, core);
            loader(ui, state, core);
            runtime(ui, &mut state.editor.draft);
            ui.horizontal(|ui| {
                if ui
                    .add(theme::primary_with_opacity(
                        "Save",
                        state.settings.button_opacity,
                    ))
                    .clicked()
                {
                    core.send(Command::SaveInstance(state.editor.draft.clone()));
                }
                if ui.button("Cancel").clicked() {
                    state.screen = Screen::Instances;
                }
            });
        });
}
