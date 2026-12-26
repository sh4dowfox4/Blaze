# Settings modal and import improvements

- Settings now open as an `egui::Modal` over the current screen instead of navigating to a full-page settings screen.
- Settings expose only default instance RAM, UI language, accent color, detected system Java paths, and the instances directory selector.
- Selecting a new instances directory copies existing instance folders into it before switching the active `Layout` path. The former directory is retained as a backup. Existing instance folders already present at the destination are kept and are not overwritten.
- The configured absolute instances directory is stored in `settings.json` and restored at startup.
- Imported Prism/Modrinth profiles may contribute a local icon image. The icon is copied into the new STLauncher instance folder and stored in `instance.json`; remote URLs are ignored.
- The three create-method cards register their click interaction after their child labels, making the entire card rectangle clickable, including its text and icon.

The egui modal uses the same darkened backdrop treatment as the create-instance modal. The standard egui modal API does not provide a built-in Gaussian blur filter for previously rendered application content.
