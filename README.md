# STLauncher UI card layout fix

Changes:
- Rebuilt the instance cards with a fixed icon column, bounded title/metadata column, and separated action row.
- Removed the cramped inline `SELECTED` label; selected instances use an accent-colored card border instead.
- Added visible `Play`, `Edit`, `Repair files`, `Delete`, and `Logs` actions with consistent heights and spacing.
- Selected instance rows and the launcher logo now use the configured accent color instead of a fixed green tint.

Build from the workspace root:

```bash
cargo check --workspace
cargo run --release -p stlauncher
```
