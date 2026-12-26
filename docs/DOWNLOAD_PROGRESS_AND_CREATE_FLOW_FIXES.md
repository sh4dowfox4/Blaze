# Download progress and instance creation UI fixes

This update contains the following changes:

- The Custom Setup RAM slider no longer renders its own numeric value. The single editable MB field next to the slider remains the source for manual entry.
- The Minecraft version search field is rendered only inside the version selector popup. Typing filters the version entries shown below that field; choosing an entry sets the draft version and clears the query.
- Import candidates render their discovered icon in the picker. The entire candidate row is a click target; the checkmark at the left is only a selection indicator. Rescan has a fixed 78x32 hit area.
- A shared background-task registry exposes download/copy tasks to the UI. Catalog mod installs, Minecraft prepare/repair jobs, Modrinth `.mrpack` installs, and external instance imports register a task and remove it when complete.
- Each registered task writes start/end messages to the core log. The bottom-right Downloads panel polls atomic counters and shows byte progress when sizes are known, or file/instance counts when they are not.
- The global downloads panel moves above the dedicated season-progress panel when both are visible.

The progress panel tracks managed transfers through `stl_fetch::Progress`; metadata-only requests (searches and version-list lookups) are intentionally not represented as file downloads.
