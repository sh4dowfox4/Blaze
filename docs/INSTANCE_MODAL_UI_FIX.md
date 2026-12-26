# Instance creation modal UI fix

- Replaced the manually stacked backdrop `Area` and tooltip `Window` with `egui::Modal` from egui 0.38. The old foreground backdrop overlapped popup layers, preventing ComboBox menus from being clicked.
- The native modal handles focus/backdrop interaction and does not treat Escape as a close request while a popup is open.
- Method picker cards now use one measured width and one fixed height, with a full-width click target and a fixed arrow gutter. Text length no longer controls card width.
- The RAM slider has explicit high-contrast rail and thumb strokes and a reserved width next to the manual MB input.
- The custom setup version and Java ComboBoxes are inside the native modal popup layer and remain interactive.
