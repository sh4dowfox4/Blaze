# Blaze

**A blazing-fast, cross-platform Minecraft launcher written in Rust.**

![Rust](https://img.shields.io/badge/Rust-1.89%2B-orange?logo=rust)
![License](https://img.shields.io/badge/license-MIT-blue)
![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%20%7C%20macOS-lightgrey)

Blaze is a lightweight desktop launcher for Minecraft built with `eframe`/`egui` (OpenGL) and an async Rust backend powered by `tokio`, `reqwest` (`rustls`), and bundled `SQLite`. It manages isolated instances, modpacks, Java runtimes, Microsoft authentication, and server seasons in a single self-contained binary with no OpenSSL or SQLite runtime dependencies.

---

## Features

- **Multi-instance management** — Create and manage isolated instances for **Vanilla**, **Fabric**, **Forge**, and **NeoForge** with automatic LaunchPlan caching, playtime tracking, quick switching between **List** and **Tiles** views, and instant search.
- **Integrated Modrinth & CurseForge catalog** — Browse mods, resource packs, shaders, datapacks, and modpacks with provider, Minecraft version, loader, and environment filters. Project pages render formatted descriptions, screenshots, and compatible version lists with one-click install.
- **Custom Modpacks sharing** — Export any non-Horizon instance to a standard `.mrpack` from the Share dialog (per-file/folder selection, automatic Modrinth link resolution, avatar included), download it locally, or publish it to the **Custom Modpacks** tab on the right side of Content. Each pack has a **Version** field (default `1.0.0`) and a **Release / Alpha / Beta** channel; updates suggest the next version or auto-bump it while still allowing a custom label. The Versions tab lists every published version as `<Pack name> v<version>` with its channel icon, and custom packs have a heart/like button with a live counter. The adjacent **My Custom Modpacks** tab lists packs uploaded from this launcher and lets you rebuild/update or delete them. Most installed catalog modpacks (Modrinth, CurseForge and Custom Modpacks) show **Update** and **Delete** instead of **Install modpack**; updates are applied in place to the existing instance. Shared packs are stored by the launcher API and install in one click.
- **Horizon mod registry** — Browse reviewed Horizon content and WebAssembly mods from `horizon-rust/horizon-mods` in a dedicated **Horizon** section and install them into Horizon instances with SHA-256 verification (`horizon-mods/*.hmod` + `horizon-mods.txt` with `mod.<id>:true`). Blaze supports both the current rolling **Nightly** (Minecraft 26.4.1) and the matching stable Horizon release for **26.3**, stored in separate build folders, so selecting 26.3 actually launches a 26.3 build instead of silently switching the instance to 26.4.1. Installed `.hmod` files (including disabled ones) show their manifest names, authors, versions and embedded icons, with registry icons as fallback, and Content's instance filter uses real instance avatars. Native-source mods require Horizon's own native build pipeline and are not offered in Blaze.
- **Drag & drop content import** — Drop `.jar`, `.zip`, `.hmod`, `.hshader` files or folders directly onto the instance screen; files are validated per active tab (mods/shaders/resource packs/texture packs), folders are zipped automatically, and Horizon `.hmod` packages are enabled on import. On Linux the launcher uses X11/XWayland when available because winit's Wayland backend does not deliver file drops.
- **Modpack & launcher import** — Import Modrinth `.mrpack` archives (with hash verification, symlink rejection, path-traversal checks, and bounded decompression) or migrate existing instances from **Prism Launcher** and **Modrinth App** (read-only `app.db` inspection).
- **Automatic Java / JRE management** — Discovers installed system JDKs across Linux, Windows, and macOS (including Apple Silicon / Rosetta fallback) and can download Mojang-managed runtimes (including a configurable default Java 21 runtime) on demand.
- **Server seasons & Quick Play** — Pin a server-season instance driven by a public HTTPS JSON manifest with automatic updates, SHA-256 verification, managed file tracking, and `--quickPlayMultiplayer` auto-connect.
- **Modern Blaze UI** — Custom frameless title bar with window controls, Blaze amber-orange default theme, customizable accent presets, optional smooth animations toggle for low-end devices, auto-dismissing notifications, and **English / Russian** localization.
- **Secure Microsoft authentication** — Stores tokens in the OS keyring (`secret-service` on Linux, Windows Credential Manager on Windows, Keychain on macOS).
- **Game content management** — Search, filter, bulk enable/disable, or remove installed mods, resource packs, and shaders per instance.

> Set `BLAZE_DATA` to override the default application data directory.

---

## Architecture

The workspace is organized into 6 crates:

| Crate | Path | Responsibility |
| --- | --- | --- |
| `blaze` | `crates/app` | Desktop GUI (`eframe`/`egui`), theme, screens, catalog viewer, image loader, window icon |
| `stl-core` | `crates/core` | Core service loop, instances, `LaunchPlan` planner, background jobs, `.mrpack`/launcher importer, season manifests |
| `stl-meta` | `crates/meta` | Mojang, Fabric, Forge, and NeoForge version metadata & OS/architecture rule evaluation |
| `stl-fetch` | `crates/fetch` | Concurrent atomic downloader, SHA-1/SHA-256 verification, persistent `FileIndex` |
| `stl-auth` | `crates/auth` | Microsoft OAuth device-code flow, Xbox/Minecraft token exchange, OS keyring storage |
| `stl-java` | `crates/java` | Cross-platform JDK/JRE discovery and Mojang Java runtime installation |

---

## Building from Source

### Requirements

- **Rust 1.89+** (`edition = 2024`)
- **Linux build dependencies** (for Wayland/X11, OpenGL, and native GTK file dialogs via `rfd`):
  - Debian / Ubuntu:
    ```bash
    sudo apt install build-essential pkg-config libwayland-dev libxkbcommon-dev libx11-dev libgl1-mesa-dev libgtk-3-dev libdbus-1-dev
    ```
  - Fedora:
    ```bash
    sudo dnf install gcc pkg-config wayland-devel libxkbcommon-devel libX11-devel mesa-libGL-devel gtk3-devel dbus-devel
    ```
  - Arch Linux:
    ```bash
    sudo pacman -S base-devel pkgconf wayland libxkbcommon libx11 mesa gtk3 dbus
    ```

### Build & Run

```bash
cargo build --release -p blaze
cargo run --release -p blaze
```

The release binary uses `lto = "thin"`, `codegen-units = 1`, and `strip = true`, and is written to `target/release/blaze` (or `blaze.exe` on Windows).

### Checks & Tests

```bash
cargo fmt --all
cargo check --workspace --all-targets
cargo test --workspace
```

See [`CONTRIBUTING.md`](CONTRIBUTING.md) and `rustfmt.toml` for workspace code-style rules.

---

## Packaging

Because `reqwest` uses `rustls` and `rusqlite` bundles SQLite, release binaries do **not** require external OpenSSL or SQLite DLLs/shared libraries. Release builds on Windows also enable `#![windows_subsystem = "windows"]` so no console window appears.

### Windows (`.exe`)

**Option A — Native build on Windows (recommended):**

```powershell
# With Rust + MSVC Build Tools installed
cargo build --release -p blaze
# Output: target\release\blaze.exe
```

**Option B — Cross-compile from Linux with `cargo-xwin`:**

```bash
rustup target add x86_64-pc-windows-msvc
cargo install --locked cargo-xwin
cargo xwin build --release -p blaze --target x86_64-pc-windows-msvc
# Output: target/x86_64-pc-windows-msvc/release/blaze.exe
```

**Option C — Cross-compile from Linux with MinGW (`x86_64-pc-windows-gnu`):**

```bash
sudo apt install mingw-w64
rustup target add x86_64-pc-windows-gnu
cargo build --release -p blaze --target x86_64-pc-windows-gnu
# Output: target/x86_64-pc-windows-gnu/release/blaze.exe
```

### Linux (`.AppImage`)

1. Build the release binary:
   ```bash
   cargo build --release -p blaze
   ```

2. Prepare the `AppDir` structure:
   ```bash
   mkdir -p AppDir/usr/bin AppDir/usr/share/applications AppDir/usr/share/icons/hicolor/256x256/apps
   cp target/release/blaze AppDir/usr/bin/blaze
   chmod +x AppDir/usr/bin/blaze
   # Place a 256x256 PNG icon at:
   # AppDir/usr/share/icons/hicolor/256x256/apps/blaze.png
   cp assets/blaze.png AppDir/blaze.png
   cp assets/blaze.png AppDir/usr/share/icons/hicolor/256x256/apps/blaze.png
   ```

3. Create `AppDir/blaze.desktop` and `AppDir/AppRun`:
   ```ini
   [Desktop Entry]
   Type=Application
   Name=Blaze
   Comment=Blazing-fast Minecraft launcher written in Rust
   Exec=blaze
   Icon=blaze
   Categories=Game;
   Terminal=false
   ```

   ```bash
   cat <<'EOF' > AppDir/AppRun
   #!/bin/sh
   HERE="$(dirname "$(readlink -f "$0")")"
   exec "$HERE/usr/bin/blaze" "$@"
   EOF
   chmod +x AppDir/AppRun
   cp AppDir/blaze.desktop AppDir/usr/share/applications/blaze.desktop
   ```

4. Package with [`appimagetool`](https://github.com/AppImage/appimagetool):
   ```bash
   ARCH=x86_64 appimagetool AppDir Blaze-0.1.0-x86_64.AppImage
   ```

---

## Server Seasons & Catalog API

### Server Season Manifest

The Home screen can display a pinned server-season instance loaded from a public HTTPS JSON manifest. Configure the manifest URL in `crates/app/src/season_config.rs`:

```rust
pub const SEASON_MANIFEST_URL: &str = "https://your-cloud.example/season.json";
```

Leave the constant empty to disable the pinned season card. The last valid manifest is cached under `meta/season-manifest.json` for offline startup.

Key manifest fields:
- `season.id` / `season.revision` — Keep `id` stable and increment `revision` to trigger updates for existing players.
- `season.content[]` — Direct-download HTTPS ZIP archives (`url`, `destination`, optional `strip_prefix`, optional `sha256`). Archives are bounded to 2 GiB compressed / 8 GiB expanded and validated against path traversal and symlinks.
- `season.server_address` — Optional `host:port` passed via `--quickPlayMultiplayer` when launching the season instance.
- `java.major` — Checked against Minecraft's declared Java requirement.

### Content Catalog Gateway

Modrinth is queried directly. CurseForge requests are routed through `https://api.stserver.ru/v1` so no API key is bundled in the launcher binary. See [`docs/CATALOG_API.md`](docs/CATALOG_API.md) for the gateway contract, routes, and proxy requirements.

---

## License

Licensed under the [MIT License](https://opensource.org/licenses/MIT).
