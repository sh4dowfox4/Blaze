# Build fixes

## `JobKind::ModpackInstall` exhaustiveness

`JobKind::ModpackInstall` is emitted by the dedicated `install_mrpack` job pipeline.
It is intentionally rejected by the normal `run` pipeline, which handles launch,
repair, and season jobs. This keeps modpack installation from accidentally
falling through into ordinary Minecraft planning/launch behavior while making
the `match JobKind` exhaustive.

## egui 0.38 deprecations and image response ownership

- Use `egui::Id::unique(...)` when constructing the create-instance and settings
  modals instead of the deprecated `Id::new(...)` constructor.
- Use `Ui::scope_id()` when deriving stable child interaction IDs instead of the
  deprecated `Ui::id()` accessor.
- Remove unused UI locals (`title` and a cloned `ctx`) from the create/render path.
- Read `Response::clicked()` before calling `Response::on_hover_text()`, because
  `on_hover_text` consumes the response in egui 0.38.
