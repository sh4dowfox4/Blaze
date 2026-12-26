# Instance popup and import UI fixes

- Replaced the separate game-version button and search panel with one editable combo field. The selected version stays visible in the field, the arrow opens the list directly beneath it, and typing filters the same list in place. The field and list share the compact width, and outside clicks dismiss the list before the modal.
- Added a shared circular close control and applied it to the create-instance and settings modals.
- Increased imported-instance row height and allowed long source paths to wrap within the selected row highlight.
- Applied rounded-square alpha clipping to imported instance icons, rather than drawing only a rounded border around a square image.
- Kept the game-version selector compact instead of stretching it across the modal, and guarded the modal close handling while its inline search list is open.
- Expanded the Custom Setup RAM slider to the full content width, with the manual MB input placed on a separate right-aligned row.
- Moved the Custom Setup Name field directly below the Upload icon button in the same column.
