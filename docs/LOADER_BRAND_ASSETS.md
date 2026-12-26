# Mod-loader brand assets

STLauncher displays the following unmodified project artwork beside loader names.
The images are fetched lazily at runtime from the exact HTTPS URLs allowlisted in
`crates/app/src/app.rs`; the launcher does not accept arbitrary GitHub URLs for this path.

| Loader | Exact asset URL | Source / provenance |
|---|---|---|
| Fabric | `https://raw.githubusercontent.com/FabricMC/fabric-loader/master/src/main/resources/assets/fabricloader/icon.png` | The icon path is declared by Fabric Loader in its official `fabric.mod.json`. |
| Forge | `https://files.minecraftforge.net/static/images/apple-touch-icon.png` | Official Forge downloads site asset. |
| NeoForge | `https://raw.githubusercontent.com/neoforged/.github/main/art/neoforged_icon_16x16.png` | Official NeoForged branding artwork; source repository identifies the fox mark as the official icon. |
| Quilt | `https://raw.githubusercontent.com/QuiltMC/art/main/brand/128png/quilt_mini_icon_transparent.png` | Quilt Project artwork repository; the mini icon is published under CC0 1.0. |

These marks identify which mod loader a project/version targets. Their display does not
imply endorsement or affiliation. The marks remain the property of their respective projects.
