//! Asynchronous catalog image, gallery, animated GIF, and loader-icon cache.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui;
use image::{AnimationDecoder, ImageDecoder};

use crate::screens;
use crate::state::{Screen, State};

// Curated loader artwork fetched lazily while the Content screen is open.
// Iris and Canvas use the icons published on their official Modrinth project
// pages; Vanilla uses the in-game grass-block icon. OptiFine's recognizable
// mark is hosted by a community download page because the official site does
// not expose a documented standalone PNG logo URL.
const LOADER_BRAND_ASSETS: [(&str, &str); 7] = [
    (
        "loader:fabric",
        "https://raw.githubusercontent.com/FabricMC/fabric-loader/master/src/main/resources/assets/fabricloader/icon.png",
    ),
    (
        "loader:forge",
        "https://files.minecraftforge.net/static/images/apple-touch-icon.png",
    ),
    (
        "loader:neoforge",
        "https://raw.githubusercontent.com/neoforged/.github/main/art/neoforged_icon_16x16.png",
    ),
    (
        "loader:iris",
        "https://cdn.modrinth.com/data/YL57xq9U/18d0e7f076d3d6ed5bedd472b853909aac5da202_96.webp",
    ),
    (
        "loader:canvas",
        "https://cdn.modrinth.com/data/VOYxIjFI/6b2600c2673867207b38594a8b1e88989b284792_96.webp",
    ),
    ("loader:optifine", "https://mine-go.com/optifine/icon.png"),
    (
        "loader:minecraft",
        "https://blockrender.dev/render/block/grass_block.png?size=128",
    ),
];

const MAX_ANIMATED_CATALOG_IMAGES: usize = 3;
const MAX_CATALOG_IMAGE_DOWNLOADS: usize = 4;
const MAX_CACHED_CARD_ICONS: usize = 200;
static CATALOG_IMAGE_CLIENT: OnceLock<std::result::Result<reqwest::blocking::Client, String>> =
    OnceLock::new();
// Store a substantially longer animation loop than the old 10-frame preview.
// When a GIF is longer, frames are compacted while their display durations are
// accumulated, so the complete loop time is retained instead of replaying only
// its first second.
const MAX_GIF_FRAMES: usize = 180;
const MAX_DECODED_GIF_FRAMES: usize = 2_000;
const MAX_GIF_PIXELS: u64 = 16_000_000;

struct AnimatedCatalogImage {
    frames: Vec<(egui::ColorImage, Duration)>,
    frame_index: usize,
    next_frame_at: Instant,
}

type DecodedCatalogImage = (egui::ColorImage, Option<AnimatedCatalogImage>);
type CatalogImageResult = std::result::Result<DecodedCatalogImage, String>;

pub struct CatalogImageCache {
    tx: Sender<(String, String, CatalogImageResult)>,
    rx: Receiver<(String, String, CatalogImageResult)>,
    pub textures: HashMap<String, egui::TextureHandle>,
    animated: HashMap<String, AnimatedCatalogImage>,
    description_cache_key: Option<String>,
    pub description_blocks: Vec<screens::content::DescriptionBlock>,
    description_image_urls: Vec<String>,
    requested: HashSet<String>,
    inflight: HashSet<String>,
    retry_after: HashMap<String, Instant>,
}

impl CatalogImageCache {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            textures: HashMap::new(),
            animated: HashMap::new(),
            description_cache_key: None,
            description_blocks: Vec::new(),
            description_image_urls: Vec::new(),
            requested: HashSet::new(),
            inflight: HashSet::new(),
            retry_after: HashMap::new(),
        }
    }

    pub fn clear_gallery(&mut self) {
        self.animated.clear();
        self.textures.retain(|key, _| !key.starts_with("gallery:"));
        self.requested.retain(|key| !key.starts_with("gallery:"));
        self.retry_after
            .retain(|key, _| !key.starts_with("gallery:"));
    }

    fn refresh_description_cache(&mut self, state: &State) {
        // Borrow the project instead of cloning it on every repaint.
        let Some(project) = state.catalog_selected_project.as_ref() else {
            if self.description_cache_key.take().is_some() {
                self.clear_gallery();
            }
            self.description_blocks.clear();
            self.description_image_urls.clear();
            return;
        };

        let project_cache_key = format!("{}:{}", project.provider.as_str(), project.project_id);
        let previous_project_key = self
            .description_cache_key
            .as_deref()
            .and_then(catalog_project_key_from_description_cache_key);
        if previous_project_key.as_deref() != Some(project_cache_key.as_str()) {
            self.clear_gallery();
        }

        // `project.description` is the short summary already shown in the
        // project header. Only parse the separately fetched full body here;
        // falling back to the summary duplicates it at the start of the page.
        let body = state
            .catalog_detail
            .as_ref()
            .filter(|details| {
                details.provider == project.provider && details.project_id == project.project_id
            })
            .map(|details| details.body.as_str())
            .unwrap_or_default();

        // The body is immutable for a loaded detail result. Use its stable
        // allocation identity and length instead of hashing the entire HTML
        // string on every egui repaint (large CurseForge pages can be huge).
        let cache_key = format!(
            "{}:{}:{:x}:{}",
            project.provider.as_str(),
            project.project_id,
            body.as_ptr() as usize,
            body.len(),
        );
        if self.description_cache_key.as_deref() == Some(cache_key.as_str()) {
            return;
        }

        let blocks = screens::content::parse_description_blocks(body, project.provider);
        // Borrowed keys avoid cloning every URL into the deduplication set.
        let mut seen: HashSet<&str> = HashSet::with_capacity(blocks.len());
        let mut image_urls = Vec::with_capacity(blocks.len());
        image_urls.extend(blocks.iter().filter_map(|block| match block {
            screens::content::DescriptionBlock::Image(url) if seen.insert(url.as_str()) => {
                Some(url.clone())
            }
            screens::content::DescriptionBlock::ImageLink { image_url, .. }
                if seen.insert(image_url.as_str()) =>
            {
                Some(image_url.clone())
            }
            screens::content::DescriptionBlock::BadgeImage { image_url, .. }
                if !is_svg_image_path(image_url) && seen.insert(image_url.as_str()) =>
            {
                Some(image_url.clone())
            }
            screens::content::DescriptionBlock::BadgeLink { image_url, .. }
                if !is_svg_image_path(image_url) && seen.insert(image_url.as_str()) =>
            {
                Some(image_url.clone())
            }
            _ => None,
        }));
        drop(seen);
        self.description_cache_key = Some(cache_key);
        self.description_blocks = blocks;
        self.description_image_urls = image_urls;
    }

    pub fn sync(&mut self, ctx: &egui::Context, state: &State) {
        self.refresh_description_cache(state);
        let mut assets: Vec<(String, String)> = Vec::new();

        // Keep official loader artwork at the front of the queue: these small
        // brand assets are needed by filters and every version row.
        if state.screen == Screen::Content || state.create_flow.is_some() {
            assets.extend(
                LOADER_BRAND_ASSETS
                    .iter()
                    .map(|(key, url)| ((*key).to_owned(), (*url).to_owned())),
            );
        }

        // Prioritize the currently opened project's screenshots and images
        // embedded in its description. URL-based texture keys let description
        // images render inline even when the provider omits them from `gallery`.
        if let Some(project) = state.catalog_selected_project.as_ref() {
            for url in self.description_image_urls.iter().take(64) {
                assets.push((
                    screens::content::description_image_texture_key(project, url),
                    url.clone(),
                ));
            }
            if let Some(details) = state.catalog_detail.as_ref()
                && details.provider == project.provider
                && details.project_id == project.project_id
            {
                for image in details.gallery.iter().take(24) {
                    let url = screens::content::normalize_description_image_url(
                        &image.url,
                        project.provider,
                    )
                    .unwrap_or_else(|| image.url.clone());
                    let key = screens::content::description_image_texture_key(project, &url);
                    assets.push((key, url));
                }
            }
        }

        let mut active_card_keys = HashSet::with_capacity(state.catalog_results.len());
        for project in &state.catalog_results {
            let key = format!("{}:{}", project.provider.as_str(), project.project_id);
            if let Some(url) = project.icon_url.as_ref() {
                active_card_keys.insert(key.clone());
                assets.push((key, url.clone()));
            } else {
                active_card_keys.insert(key);
            }
        }

        let mut animation_slots_reserved = self.animated.len();
        for (icon_key, url) in assets {
            if self.inflight.len() >= MAX_CATALOG_IMAGE_DOWNLOADS {
                break;
            }
            // Skip SVG badges before inserting into `inflight` or `requested`
            // so unsupported vector URLs never leak download slots.
            if is_svg_image_path(&url) {
                continue;
            }
            let retry_blocked = self
                .retry_after
                .get(&icon_key)
                .is_some_and(|retry_at| *retry_at > Instant::now());
            if !(catalog_image_url_allowed(&url) || is_known_loader_asset(&icon_key, &url))
                || retry_blocked
                || self.textures.contains_key(&icon_key)
                || !self.requested.insert(icon_key.clone())
            {
                continue;
            }
            self.inflight.insert(icon_key.clone());

            let url_lower = url.to_ascii_lowercase();
            let url_path = url_lower
                .split(|character| character == '?' || character == '#')
                .next()
                .unwrap_or(url_lower.as_str());
            let is_gallery_gif = icon_key.starts_with("gallery:") && url_path.ends_with(".gif");
            let allow_animation =
                is_gallery_gif && animation_slots_reserved < MAX_ANIMATED_CATALOG_IMAGES;
            if allow_animation {
                animation_slots_reserved += 1;
            }

            let (id, url, sender, repaint) = (icon_key, url, self.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let result = (|| -> CatalogImageResult {
                    let client = shared_blocking_client()?;
                    let response = client
                        .get(&url)
                        .send()
                        .map_err(|error| error.to_string())?
                        .error_for_status()
                        .map_err(|error| error.to_string())?;
                    let final_url = response.url().as_str();
                    if !(catalog_image_url_allowed(final_url)
                        || is_known_loader_asset(&id, final_url))
                    {
                        return Err("image redirected to an untrusted host".into());
                    }
                    const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
                    let content_length = response.content_length().unwrap_or(0);
                    if content_length > MAX_IMAGE_BYTES {
                        return Err("image is too large".into());
                    }
                    let mut limited = response.take(MAX_IMAGE_BYTES + 1);
                    let mut bytes =
                        Vec::with_capacity(content_length.min(MAX_IMAGE_BYTES) as usize);
                    limited
                        .read_to_end(&mut bytes)
                        .map_err(|error| error.to_string())?;
                    if bytes.len() as u64 > MAX_IMAGE_BYTES {
                        return Err("image is too large".into());
                    }
                    // Decode and downscale off the UI thread. Large CurseForge
                    // screenshots and multi-frame GIFs no longer stall scrolling.
                    decode_catalog_image(&bytes, &id, allow_animation)
                })();
                let _ = sender.send((id, url, result));
                repaint.request_repaint();
            });
        }

        // Uploading several large CurseForge screenshots to the GPU in one
        // frame causes visible stutter. Drain at most two completed images per
        // repaint and schedule another frame if this batch was full.
        let mut completed_this_frame = 0usize;
        for _ in 0..2 {
            let Ok((id, _url, result)) = self.rx.try_recv() else {
                break;
            };
            completed_this_frame += 1;
            self.inflight.remove(&id);
            if id.starts_with("gallery:") {
                let active_prefix = state.catalog_selected_project.as_ref().map(|project| {
                    format!(
                        "gallery:{}:{}:",
                        project.provider.as_str(),
                        project.project_id
                    )
                });
                if !active_prefix
                    .as_ref()
                    .is_some_and(|prefix| id.starts_with(prefix))
                {
                    self.requested.remove(&id);
                    continue;
                }
            }
            let (color, animation) = match result {
                Ok(decoded) => decoded,
                Err(_) => {
                    self.requested.remove(&id);
                    self.retry_after
                        .insert(id, Instant::now() + Duration::from_secs(60));
                    continue;
                }
            };
            self.retry_after.remove(&id);
            if let Some(animation) = animation {
                if self.animated.len() < MAX_ANIMATED_CATALOG_IMAGES {
                    self.animated.insert(id.clone(), animation);
                }
            } else {
                self.animated.remove(&id);
            }
            let is_card_icon = !id.starts_with("loader:") && !id.starts_with("gallery:");
            if is_card_icon {
                let card_count = self
                    .textures
                    .keys()
                    .filter(|key| !key.starts_with("loader:") && !key.starts_with("gallery:"))
                    .count();
                if card_count >= MAX_CACHED_CARD_ICONS {
                    let evicted: Vec<String> = self
                        .textures
                        .keys()
                        .filter(|key| {
                            !key.starts_with("loader:")
                                && !key.starts_with("gallery:")
                                && !active_card_keys.contains(*key)
                        })
                        .cloned()
                        .collect();
                    for key in evicted {
                        self.textures.remove(&key);
                        self.requested.remove(&key);
                    }
                }
            }
            self.textures.insert(
                id.clone(),
                ctx.load_texture(
                    format!("catalog-image-{id}"),
                    color,
                    egui::TextureOptions::LINEAR,
                ),
            );
        }
        if completed_this_frame == 2 {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    pub fn advance_animations(&mut self, ctx: &egui::Context, state: &State) {
        // Do not spend CPU/GPU time advancing animated catalog images while the
        // user is on unrelated screens. The current frame remains cached.
        if state.screen != Screen::Content || state.catalog_selected_project.is_none() {
            return;
        }

        let now = Instant::now();
        let mut next_repaint: Option<Duration> = None;
        for (key, animation) in &mut self.animated {
            if now >= animation.next_frame_at {
                let mut advances = 0;
                while now >= animation.next_frame_at && advances < MAX_GIF_FRAMES {
                    animation.frame_index = (animation.frame_index + 1) % animation.frames.len();
                    animation.next_frame_at += animation.frames[animation.frame_index].1;
                    advances += 1;
                }
                if let (Some(texture), Some((frame, _))) = (
                    self.textures.get_mut(key),
                    animation.frames.get(animation.frame_index),
                ) {
                    texture.set(frame.clone(), egui::TextureOptions::LINEAR);
                }
            }
            let remaining = animation.next_frame_at.saturating_duration_since(now);
            next_repaint = Some(next_repaint.map_or(remaining, |current| current.min(remaining)));
        }
        if let Some(delay) = next_repaint {
            ctx.request_repaint_after(delay.max(Duration::from_millis(16)));
        }
    }
}

pub(crate) fn shared_blocking_client() -> std::result::Result<reqwest::blocking::Client, String> {
    CATALOG_IMAGE_CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(15))
                .user_agent(concat!("blaze/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|error| error.to_string())
        })
        .clone()
}

fn is_svg_image_path(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let path = lower
        .split(|character| character == '?' || character == '#')
        .next()
        .unwrap_or(lower.as_str());
    path.ends_with(".svg") || path.ends_with(".svgz")
}

fn decode_catalog_image(
    bytes: &[u8],
    key: &str,
    allow_animation: bool,
) -> std::result::Result<(egui::ColorImage, Option<AnimatedCatalogImage>), String> {
    if image::guess_format(bytes).ok() == Some(image::ImageFormat::Gif) {
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
            .map_err(|error| error.to_string())?;
        let (width, height) = decoder.dimensions();
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_GIF_PIXELS {
            return Err("GIF dimensions are too large".into());
        }

        let mut frames: Vec<(egui::ColorImage, Duration)> =
            Vec::with_capacity(if allow_animation { MAX_GIF_FRAMES } else { 1 });
        let mut decoded_frame_count = 0usize;
        for decoded in decoder.into_frames() {
            if decoded_frame_count >= MAX_DECODED_GIF_FRAMES {
                break;
            }
            if !allow_animation && decoded_frame_count >= 1 {
                break;
            }
            decoded_frame_count += 1;

            let frame = match decoded {
                Ok(frame) => frame,
                // If a later animation frame is malformed, keep the good
                // frames already decoded instead of leaving the project icon blank.
                Err(_) if !frames.is_empty() => break,
                Err(error) => return Err(error.to_string()),
            };
            let (numerator, denominator) = frame.delay().numer_denom_ms();
            let raw_delay_ms = (numerator as f64 / denominator.max(1) as f64).round() as u64;
            // GIF delays are expressed in centiseconds by most encoders. Keep
            // the source timing, with a small floor to avoid a busy repaint loop.
            let delay = Duration::from_millis(raw_delay_ms.clamp(20, 10_000));
            let rgba = prepare_catalog_rgba(
                image::DynamicImage::ImageRgba8(frame.into_buffer()),
                key,
                true,
            );
            let color_image = rgba_to_color_image(rgba);

            if allow_animation {
                if frames.len() >= MAX_GIF_FRAMES {
                    // Compact adjacent frames and add their durations together.
                    // This keeps the entire GIF timeline in the loop while
                    // bounding texture memory for unusually long animations.
                    let mut compacted = Vec::with_capacity((frames.len() + 1) / 2);
                    let mut iter = frames.into_iter();
                    while let Some((image, duration)) = iter.next() {
                        let combined_duration = if let Some((_, next_duration)) = iter.next() {
                            duration.saturating_add(next_duration)
                        } else {
                            duration
                        };
                        compacted.push((image, combined_duration));
                    }
                    frames = compacted;
                }
                frames.push((color_image, delay));
            } else {
                frames.push((color_image, delay));
            }
        }
        if frames.len() > 1 {
            let initial = frames[0].0.clone();
            let next_frame_at = Instant::now() + frames[0].1;
            return Ok((
                initial,
                Some(AnimatedCatalogImage {
                    frames,
                    frame_index: 0,
                    next_frame_at,
                }),
            ));
        }
        if let Some((image, _)) = frames.into_iter().next() {
            return Ok((image, None));
        }
        return Err("GIF contains no frames".into());
    }

    let decoded = image::load_from_memory(bytes).map_err(|error| error.to_string())?;
    if decoded.width() == 0
        || decoded.height() == 0
        || u64::from(decoded.width()) * u64::from(decoded.height()) > MAX_GIF_PIXELS
    {
        return Err("image dimensions are too large".into());
    }
    let rgba = prepare_catalog_rgba(decoded, key, false);
    Ok((rgba_to_color_image(rgba), None))
}

fn prepare_catalog_rgba(
    image: image::DynamicImage,
    key: &str,
    animation_frame: bool,
) -> image::RgbaImage {
    let mut rgba = if key.starts_with("loader:") {
        image.to_rgba8()
    } else if key.starts_with("gallery:") && animation_frame {
        // Animated artwork is scaled proportionally; never stretch/crop it.
        image
            .resize(480, 320, image::imageops::FilterType::Lanczos3)
            .to_rgba8()
    } else if key.starts_with("gallery:") {
        // Preserve the source resolution for normal-sized screenshots. Only
        // downscale very large originals, and retain their native aspect ratio.
        if image.width() > 2048 || image.height() > 1536 {
            image
                .resize(2048, 1536, image::imageops::FilterType::Lanczos3)
                .to_rgba8()
        } else {
            image.to_rgba8()
        }
    } else {
        image
            .resize_to_fill(128, 128, image::imageops::FilterType::Triangle)
            .to_rgba8()
    };
    if !key.starts_with("loader:") && !key.starts_with("gallery:") {
        round_icon_corners(&mut rgba);
    }
    rgba
}

fn rgba_to_color_image(rgba: image::RgbaImage) -> egui::ColorImage {
    let size = [rgba.width() as usize, rgba.height() as usize];
    egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw())
}

fn is_known_loader_asset(key: &str, url: &str) -> bool {
    LOADER_BRAND_ASSETS
        .iter()
        .any(|(known_key, known_url)| *known_key == key && *known_url == url)
}

/// Extracts provider:project from `provider:project:body_ptr:body_len`.
/// Keeping the project prefix stable prevents gallery textures from being
/// cleared and downloaded again on every egui repaint.
fn catalog_project_key_from_description_cache_key(cache_key: &str) -> Option<String> {
    let mut segments = cache_key.split(':');
    let provider = segments.next()?;
    let project_id = segments.next()?;
    if provider.is_empty() || project_id.is_empty() {
        return None;
    }
    Some(format!("{provider}:{project_id}"))
}

pub(crate) fn catalog_image_url_allowed(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" || parsed.username() != "" || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    host == "cdn.modrinth.com"
        || host.ends_with(".modrinth.com")
        || host == "api.stserver.ru"
        || host == "horizon-rust.github.io"
        || host == "forgecdn.net"
        || host.ends_with(".forgecdn.net")
        || host == "curseforge.com"
        || host.ends_with(".curseforge.com")
        // Trusted assets commonly used for CurseForge/Modrinth README badges,
        // screenshots and GitHub/sponsor banners.
        || host == "static-beta.curseforge.com"
        || host == "dcvke.github.io"
        || host.ends_with(".github.io")
        || host == "raw.githubusercontent.com"
        || host == "user-images.githubusercontent.com"
        || host == "camo.githubusercontent.com"
        || host == "avatars.githubusercontent.com"
        || host == "img.shields.io"
        || host == "shields.io"
        || host == "badge.fury.io"
        || host == "github.com"
        || host.ends_with(".github.com")
        || host == "githubusercontent.com"
        || host.ends_with(".githubusercontent.com")
        || host == "gitlab.com"
        || host == "cdn.jsdelivr.net"
        || host == "i.imgur.com"
        || host == "imgur.com"
        || host == "i.postimg.cc"
        || host == "postimg.cc"
        || host == "i.gyazo.com"
        || host == "images.unsplash.com"
        || host == "cdn.discordapp.com"
        || host == "media.discordapp.net"
        || host == "i.ibb.co"
        || host == "static.wikia.nocookie.net"
        || host == "bisecthosting.com"
        || host.ends_with(".bisecthosting.com")
        || host == "apexminecrafthosting.com"
        || host.ends_with(".apexminecrafthosting.com")
}

pub(crate) fn round_icon_corners(image: &mut image::RgbaImage) {
    let width = image.width() as f32;
    let height = image.height() as f32;
    let radius = width.min(height) * 0.18;

    for y in 0..image.height() {
        for x in 0..image.width() {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let cx = px.clamp(radius, width - radius);
            let cy = py.clamp(radius, height - radius);
            let in_corner =
                (px < radius || px > width - radius) && (py < radius || py > height - radius);

            if in_corner {
                let distance = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
                let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
                let pixel = image.get_pixel_mut(x, y);
                pixel[3] = (pixel[3] as f32 * coverage) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        catalog_project_key_from_description_cache_key, is_known_loader_asset, is_svg_image_path,
    };

    #[test]
    fn description_cache_key_extracts_project_prefix_without_body_pointer() {
        assert_eq!(
            catalog_project_key_from_description_cache_key("modrinth:YL57xq9U:0x7ffd1234:4096"),
            Some("modrinth:YL57xq9U".to_owned()),
        );
        assert_eq!(
            catalog_project_key_from_description_cache_key("curseforge:123456:0x7ffd5678:2048"),
            Some("curseforge:123456".to_owned()),
        );
        assert_eq!(
            catalog_project_key_from_description_cache_key("broken"),
            None
        );
    }

    #[test]
    fn loader_assets_are_recognized_for_redirect_validation() {
        assert!(is_known_loader_asset(
            "loader:forge",
            "https://files.minecraftforge.net/static/images/apple-touch-icon.png"
        ));
        assert!(is_known_loader_asset(
            "loader:optifine",
            "https://mine-go.com/optifine/icon.png"
        ));
        assert!(is_known_loader_asset(
            "loader:minecraft",
            "https://blockrender.dev/render/block/grass_block.png?size=128"
        ));
        assert!(!is_known_loader_asset(
            "loader:forge",
            "https://evil.example/icon.png"
        ));
    }

    #[test]
    fn svg_image_paths_are_detected_with_query_and_fragment() {
        assert!(is_svg_image_path(
            "https://img.shields.io/badge/a-b.svg?style=flat"
        ));
        assert!(is_svg_image_path("https://example.com/icon.SVGZ#top"));
        assert!(!is_svg_image_path(
            "https://cdn.modrinth.com/data/x/icon.png?v=1"
        ));
    }
}
