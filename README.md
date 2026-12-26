# STLauncher — compact instances UI

Recent interface and instance-management changes:

- Home uses compact, two-column instance cards with only `Play` and a vertical
  three-dot menu. Clicking an instance icon or its information area opens details.
- Instance icons are center-cropped to a square, cached by display size, and drawn
  with rounded corners.
- The detail header shows the icon, name, Minecraft/loader version, accumulated
  playtime, `Play`, and a vertical three-dot menu.
- Instance actions (`Open Folder`, `Edit`, `Repair`, `Logs`, and `Delete`) are
  grouped in the overflow menu instead of occupying the page header.
- Game content can be searched and filtered by category. Individual files use
  an enable/disable switch and a separate delete button.
- Multiple files can be selected and enabled, disabled, or deleted together.
- Playtime is saved to `instance.json` and remains compatible with existing
  instances because the new metadata field has a Serde default.
- Server-season installation, progress reporting, and season Quick Play remain
  integrated with the regular instance workflow.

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

## Content browser

The Content screen searches the live Modrinth and CurseForge catalogs. It
supports provider/type selection, Minecraft version and loader filters, and
project cards with artwork, author, description, and download counts. Opening a
project displays a dedicated detail page with the official provider page, full
description, screenshot gallery, and a separate versions tab. Users can choose
a specific release or ask STLauncher to select the newest release compatible
with an instance's Minecraft version and mod loader.

Search, detail, version, and image requests run outside the UI frame. Results
from older searches are ignored, loading and retry states are shown, and
installed JARs use the shared atomic downloader with SHA-1/size verification
when the provider supplies those values. Resource packs, data packs, and shaders
can be browsed; installation from the catalog is currently limited to mods.

CurseForge requests are routed through `https://api.stserver.ru/v1`. The
launcher contains no CurseForge API key. The gateway must expose the routes
listed in [`docs/CATALOG_API.md`](docs/CATALOG_API.md), including full project
descriptions and the streaming file-download proxy.

## UI update: custom title bar and catalog alignment

The native window decorations are disabled in favor of an egui title bar with
minimize, maximize/restore, and close controls. The title bar supports dragging
and double-click maximize/restore; thin edge and corner handles preserve window
resizing. The account control stays immediately to the left of the window
controls.

Content catalogue cards now reserve a fixed right-hand action column so the
Install menu stays aligned to the right edge. Instance overflow menus have a
wider 48x40 click target while keeping their three-dot artwork centered.

## Instance creation and import

The instance creator opens as a modal with three workflows:

- **Custom Setup** configures the Minecraft version, supported loader, Java executable,
  JVM arguments, memory allocation, and game-window settings. The memory maximum is
  calculated from physical RAM with 2 GiB reserved for the operating system; the
  memory field also accepts a manually entered value.
- **Upload a modpack** imports a Modrinth `.mrpack` archive, verifies its manifest and
  downloaded file hashes, and applies client overrides.
- **Import instance** scans the common Prism Launcher and Modrinth App locations.
  Modrinth App's `app.db` is opened read-only. The importer copies game content and
  selected settings, not another launcher's binaries or metadata.

Quilt instances and Quilt-based `.mrpack` packs are currently not importable because
Quilt is not yet part of the core `Loader` model. The Quilt option is displayed as
unavailable rather than silently importing it as Vanilla.

The Modrinth App database reader uses `rusqlite` with the bundled SQLite library.
Use Rust 1.89 or newer. If the workspace lockfile predates this dependency, run
`cargo check --workspace` without `--locked` once so Cargo can update `Cargo.lock`.

The create dialog uses a translucent, input-blocking backdrop. A true Gaussian blur
behind the dialog is not available through the current egui rendering path.
