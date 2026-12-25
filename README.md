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

## Code style

Workspace formatting is configured in `rustfmt.toml`. Use four spaces for indentation and
keep Rust lines within 100 columns where practical. See `CONTRIBUTING.md` for the project
code-style guidelines.

Before submitting changes, run:

```bash
cargo fmt --all
cargo check --workspace
cargo test --workspace
```

## Server season manifest

The Home screen can show one pinned server-season instance. The season is loaded
from a public HTTPS JSON manifest and installed through the same Minecraft and
NeoForge/Fabric/Forge planning pipeline as a regular instance.

### Configure the manifest URL

Set the public, direct HTTPS URL of your `season.json` in
`crates/app/src/season_config.rs`:

```rust
pub const SEASON_MANIFEST_URL: &str = "https://your-cloud.example/season.json";
```

This is the URL of the JSON manifest, **not** the mods ZIP. Put archive URLs
inside `season.content[].url` in the JSON. Leave the constant empty to disable
the server-season card. The launcher fetches
the manifest on startup and keeps the last valid copy under `meta/season-manifest.json`
for offline startup.

An example for Minecraft 1.21.1 and NeoForge 21.1.268 is included as
`season-neoforge-1.21.1.json`. It is prefilled with the mods archive URL
provided for the server:

```text
https://drive.stserver.ru/d/0714df74041d46f892faa3d24efa7a6aacc87b37095341cc8c78b2d6582515f5
```

The launcher needs this URL to return the ZIP file itself (or redirect to it),
not an HTML share page. Verify it from a client machine with `curl -fL` and
`unzip -t` before publishing the manifest.

### Content archives

Each entry in `season.content` is a ZIP archive. Its files are extracted below
the instance directory at `destination`. For example, the mods archive should
normally contain JAR files at its root:

```text
mods.zip
├── example-mod-a.jar
└── example-mod-b.jar
```

If the archive has a top-level `mods/` folder, set `strip_prefix` to `mods`.
Use a separate content entry for `config`, `defaultconfigs`, `kubejs`,
`resourcepacks`, `shaderpacks`, or other required directories.

`sha256` is optional in the schema (the example uses `null` until the archive
has been downloaded and hashed), but recommended for every archive. Generate
the value for the exact downloaded file with:

```bash
curl -fL "https://drive.stserver.ru/d/0714df74041d46f892faa3d24efa7a6aacc87b37095341cc8c78b2d6582515f5" -o mods.zip
file mods.zip
unzip -t mods.zip
sha256sum mods.zip
```

If `file` reports HTML or `unzip -t` fails, replace the `url` in the JSON with
the direct-download URL from your cloud service. Paste the resulting 64-digit
SHA-256 value into `season.content[0].sha256`.

Paste the 64-character hash into the JSON. A `null` value skips checksum
verification. Content archives are limited to 2 GB each and 8 GB expanded per
archive. ZIP paths are checked before extraction; path traversal and symbolic
links are rejected.

### Updating a season

Keep `season.id` stable for the same season and increase `season.revision` when
changing its files or game setup. The launcher then offers an update. Use a new
`season.id` for a new season; the previous season remains an ordinary instance.

The launcher tracks files installed by previous season revisions. On update it
replaces those managed files and removes managed files that are no longer in the
manifest, while leaving unrelated files such as `saves/` untouched. Files from
server-managed archives are authoritative: local edits to those same managed
files will be overwritten by an update.

The manifest and every content URL must be publicly downloadable over HTTPS,
without a login page or browser-only cookies. The `java.major` field is checked
against the Java major version declared by Minecraft's version metadata; the
launcher continues to select and install the runtime through its existing
runtime manager.

## Server seasons

The optional season manifest may define `season.server_address`, for example:

```json
"server_address": "play.example.com:25565"
```

When a season instance is launched, STLauncher passes Minecraft's
`--quickPlayMultiplayer` argument so the client attempts to join that server
immediately. Ordinary instances do not receive this argument. Replace the
example address with your server IP or hostname and port; do not include
`https://` or a Minecraft server-list URL.

During season installation, the launcher shows separate progress for the
Minecraft/loader files, season content archives, and final setup. The panel
also shows a short installation log and provides a cancel action.
