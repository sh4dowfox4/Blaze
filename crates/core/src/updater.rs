//! GitHub Releases self-updater for Windows (`.exe`) and Linux (`.AppImage`).

use std::path::Path;
#[cfg(any(target_os = "linux", target_os = "windows"))]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use serde::Deserialize;
use stl_fetch::{HttpClient, Progress};
use tokio::io::AsyncWriteExt;

pub const GITHUB_REPO: &str = "sh4dowfox4/Blaze";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_UPDATE_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub release_name: String,
    pub release_notes: String,
    pub html_url: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub asset_size: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Parses `v1.2.3` / `1.2.3` / `1.2` / `v1.2.3-beta.1` into `(major, minor, patch, is_prerelease)`.
fn parse_semver(raw: &str) -> Option<(u64, u64, u64, bool)> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let stripped = stripped.split('+').next().unwrap_or(stripped);
    let (core, is_prerelease) = match stripped.split_once('-') {
        Some((c, _pre)) => (c, true),
        None => (stripped, false),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, is_prerelease))
}

/// Returns `true` when `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some((cmaj, cmin, cpat, cpre)), Some((nmaj, nmin, npat, npre))) =
        (parse_semver(current), parse_semver(candidate))
    else {
        return false;
    };
    if (nmaj, nmin, npat) != (cmaj, cmin, cpat) {
        return (nmaj, nmin, npat) > (cmaj, cmin, cpat);
    }
    // Same major.minor.patch: stable release is newer than a pre-release.
    cpre && !npre
}

/// Ensures update downloads strictly come from GitHub over HTTPS.
pub fn is_allowed_github_download_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    host == "github.com" || host.ends_with(".githubusercontent.com")
}

fn asset_arch_tag(lower_name: &str) -> Option<&'static str> {
    if lower_name.contains("aarch64") || lower_name.contains("arm64") {
        Some("aarch64")
    } else if lower_name.contains("x86_64")
        || lower_name.contains("amd64")
        || lower_name.contains("x64")
        || lower_name.contains("win64")
    {
        Some("x86_64")
    } else if lower_name.contains("i686")
        || lower_name.contains("x86")
        || lower_name.contains("win32")
    {
        Some("x86")
    } else {
        None
    }
}

fn select_asset<'a>(assets: &'a [GitHubAsset], os: &str, arch: &str) -> Option<&'a GitHubAsset> {
    let expected_ext = match os {
        "windows" => ".exe",
        "linux" => ".appimage",
        _ => return None,
    };

    let mut neutral_fallback: Option<&GitHubAsset> = None;
    for asset in assets {
        let lower = asset.name.to_ascii_lowercase();
        if !lower.ends_with(expected_ext) {
            continue;
        }
        if !is_allowed_github_download_url(&asset.browser_download_url) {
            continue;
        }
        match asset_arch_tag(&lower) {
            Some(found) if found == arch => return Some(asset),
            Some(_) => continue,
            None => {
                if neutral_fallback.is_none() {
                    neutral_fallback = Some(asset);
                }
            }
        }
    }
    neutral_fallback
}

/// Checks GitHub Releases for a newer stable version of Blaze.
pub async fn check_for_update(client: &HttpClient) -> Result<Option<UpdateInfo>> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let response = client
        .inner()
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .with_context(|| "failed to contact GitHub Releases API")?;

    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }

    let response = response
        .error_for_status()
        .with_context(|| "GitHub Releases API returned an error")?;
    let release: GitHubRelease = response
        .json()
        .await
        .with_context(|| "invalid JSON response from GitHub Releases API")?;

    if release.draft || release.prerelease {
        return Ok(None);
    }

    if !is_newer_version(CURRENT_VERSION, &release.tag_name) {
        return Ok(None);
    }

    let latest_version = release
        .tag_name
        .trim()
        .strip_prefix('v')
        .or_else(|| release.tag_name.trim().strip_prefix('V'))
        .unwrap_or(release.tag_name.trim())
        .to_owned();

    let asset = select_asset(
        &release.assets,
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    let release_name = release
        .name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| release.tag_name.clone());

    Ok(Some(UpdateInfo {
        current_version: CURRENT_VERSION.to_owned(),
        latest_version,
        tag_name: release.tag_name,
        release_name,
        release_notes: release.body.unwrap_or_default(),
        html_url: release.html_url,
        asset_name: asset.map(|a| a.name.clone()),
        download_url: asset.map(|a| a.browser_download_url.clone()),
        asset_size: asset.and_then(|a| (a.size > 0).then_some(a.size)),
    }))
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
async fn stream_download(
    client: &HttpClient,
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
    progress: &Progress,
) -> Result<()> {
    let response = client
        .inner()
        .get(url)
        .header(reqwest::header::ACCEPT, "application/octet-stream")
        .send()
        .await
        .with_context(|| "failed to start update download")?
        .error_for_status()
        .with_context(|| "update server returned an error")?;

    let content_len = response.content_length().or(expected_size).unwrap_or(0);
    if content_len > MAX_UPDATE_BYTES {
        bail!("update archive exceeds maximum allowed size ({MAX_UPDATE_BYTES} bytes)");
    }

    progress.files_total.store(1, Ordering::Relaxed);
    progress.files_done.store(0, Ordering::Relaxed);
    progress.bytes_total.store(content_len, Ordering::Relaxed);
    progress.bytes_done.store(0, Ordering::Relaxed);

    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .with_context(|| format!("cannot create directory {}", parent.display()))?;
    }

    let mut file = tokio::fs::File::create(dest)
        .await
        .with_context(|| format!("cannot create temporary update file {}", dest.display()))?;

    let mut stream = response.bytes_stream();
    let mut downloaded: u64 = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.with_context(|| "update download interrupted")?;
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > MAX_UPDATE_BYTES {
            drop(file);
            let _ = tokio::fs::remove_file(dest).await;
            bail!("update download exceeded maximum allowed size");
        }
        file.write_all(&chunk)
            .await
            .with_context(|| format!("failed writing update to {}", dest.display()))?;
        progress.bytes_done.store(downloaded, Ordering::Relaxed);
        if content_len == 0 {
            progress.bytes_total.store(downloaded, Ordering::Relaxed);
        }
    }

    file.flush()
        .await
        .with_context(|| format!("failed flushing update file {}", dest.display()))?;
    progress.bytes_total.store(downloaded, Ordering::Relaxed);
    progress.files_done.store(1, Ordering::Relaxed);
    Ok(())
}

/// Downloads the release asset and replaces/relaunches the current executable.
pub async fn download_and_apply_update(
    client: &HttpClient,
    updates_dir: &Path,
    info: &UpdateInfo,
    progress: Arc<Progress>,
) -> Result<()> {
    let url = info
        .download_url
        .as_deref()
        .ok_or_else(|| anyhow!("no compatible download asset for this platform"))?;
    if !is_allowed_github_download_url(url) {
        bail!("refusing to download update from untrusted URL");
    }

    #[cfg(target_os = "linux")]
    {
        return apply_linux_update(client, updates_dir, info, url, &progress).await;
    }

    #[cfg(target_os = "windows")]
    {
        let _ = updates_dir;
        return apply_windows_update(client, info, url, &progress).await;
    }

    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (client, updates_dir, info, progress);
        bail!(
            "automatic in-place updates are only supported on Windows (.exe) and Linux (.AppImage); please download from GitHub Releases"
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "windows", test))]
fn resolved_update_target(old_target: &Path, asset_name: Option<&str>) -> PathBuf {
    let Some(raw) = asset_name.map(str::trim).filter(|s| !s.is_empty()) else {
        return old_target.to_path_buf();
    };
    if raw.contains("..") || raw.contains('\0') {
        return old_target.to_path_buf();
    }
    let Some(name) = raw.rsplit(['/', '\\']).next().map(str::trim).filter(|s| {
        !s.is_empty()
            && *s != "."
            && *s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    }) else {
        return old_target.to_path_buf();
    };
    match old_target.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
        _ => old_target.to_path_buf(),
    }
}

#[cfg(any(target_os = "windows", test))]
fn escape_windows_batch_path(path: &Path) -> Result<String> {
    let s = path.display().to_string();
    if s.chars().any(|c| {
        matches!(
            c,
            '"' | '\r' | '\n' | '&' | '|' | '<' | '>' | '^' | '!' | '\0'
        )
    }) {
        bail!("update path contains characters unsafe for the Windows update script");
    }
    Ok(s.replace('%', "%%"))
}

#[cfg(target_os = "linux")]
async fn apply_linux_update(
    client: &HttpClient,
    updates_dir: &Path,
    info: &UpdateInfo,
    url: &str,
    progress: &Progress,
) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let appimage_env = std::env::var_os("APPIMAGE").filter(|s| !s.is_empty());
    let pid = std::process::id();

    if let Some(appimage_path) = appimage_env {
        let old_target = PathBuf::from(appimage_path);
        let new_target = resolved_update_target(&old_target, info.asset_name.as_deref());
        let parent = old_target
            .parent()
            .ok_or_else(|| anyhow!("APPIMAGE path has no parent directory"))?;
        let tmp = parent.join(format!(".blaze-update-{pid}.tmp"));
        if let Err(err) = stream_download(client, url, &tmp, info.asset_size, progress).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(err);
        }
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("failed to make {} executable", tmp.display()))?;
        std::fs::rename(&tmp, &new_target).with_context(|| {
            let _ = std::fs::remove_file(&tmp);
            format!(
                "failed to replace AppImage at {} with {}",
                new_target.display(),
                tmp.display()
            )
        })?;
        if new_target != old_target {
            let _ = std::fs::remove_file(&old_target);
        }
        std::process::Command::new(&new_target)
            .env_remove("APPIMAGE")
            .env_remove("APPDIR")
            .env_remove("OWD")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .with_context(|| {
                format!(
                    "updated AppImage, but failed to relaunch {}",
                    new_target.display()
                )
            })?;
        Ok(())
    } else {
        let file_name = info
            .asset_name
            .as_deref()
            .unwrap_or("Blaze-updated.AppImage")
            .rsplit('/')
            .next()
            .unwrap_or("Blaze-updated.AppImage");
        let dest = updates_dir.join(file_name);
        let tmp = updates_dir.join(format!(".blaze-update-{pid}.tmp"));
        if let Err(err) = stream_download(client, url, &tmp, info.asset_size, progress).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(err);
        }
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("failed to make {} executable", tmp.display()))?;
        std::fs::rename(&tmp, &dest)
            .with_context(|| format!("failed to save updated AppImage to {}", dest.display()))?;
        std::process::Command::new(&dest)
            .env_remove("APPIMAGE")
            .env_remove("APPDIR")
            .env_remove("OWD")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .with_context(|| {
                format!(
                    "downloaded AppImage to {}, but failed to launch it",
                    dest.display()
                )
            })?;
        Ok(())
    }
}

#[cfg(target_os = "windows")]
async fn apply_windows_update(
    client: &HttpClient,
    info: &UpdateInfo,
    url: &str,
    progress: &Progress,
) -> Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let old_target = std::env::current_exe().context("cannot determine current executable path")?;
    let new_target = resolved_update_target(&old_target, info.asset_name.as_deref());
    let pid = std::process::id();
    let parent = old_target
        .parent()
        .ok_or_else(|| anyhow!("current executable path has no parent directory"))?;
    let new_path = parent.join(format!(".blaze-update-{pid}.exe.new"));

    if let Err(err) = stream_download(client, url, &new_path, info.asset_size, progress).await {
        let _ = tokio::fs::remove_file(&new_path).await;
        return Err(err);
    }

    let script_path = std::env::temp_dir().join(format!("blaze-update-{pid}.cmd"));
    let old_s = escape_windows_batch_path(&old_target)?;
    let new_target_s = escape_windows_batch_path(&new_target)?;
    let new_s = escape_windows_batch_path(&new_path)?;
    let script = if new_target == old_target {
        format!(
            "@echo off\r\n\
             setlocal\r\n\
             set /a tries=0\r\n\
             :retry\r\n\
             move /Y \"{new_s}\" \"{old_s}\" >nul 2>&1\r\n\
             if not errorlevel 1 goto launch\r\n\
             set /a tries+=1\r\n\
             if %tries% GEQ 60 goto end\r\n\
             ping -n 2 127.0.0.1 >nul\r\n\
             goto retry\r\n\
             :launch\r\n\
             start \"\" \"{old_s}\"\r\n\
             :end\r\n\
             del \"%~f0\" >nul 2>&1\r\n"
        )
    } else {
        format!(
            "@echo off\r\n\
             setlocal\r\n\
             move /Y \"{new_s}\" \"{new_target_s}\" >nul 2>&1\r\n\
             if errorlevel 1 goto end\r\n\
             start \"\" \"{new_target_s}\"\r\n\
             set /a tries=0\r\n\
             :cleanup\r\n\
             del /F /Q \"{old_s}\" >nul 2>&1\r\n\
             if not exist \"{old_s}\" goto end\r\n\
             set /a tries+=1\r\n\
             if %tries% GEQ 60 goto end\r\n\
             ping -n 2 127.0.0.1 >nul\r\n\
             goto cleanup\r\n\
             :end\r\n\
             del \"%~f0\" >nul 2>&1\r\n"
        )
    };
    std::fs::write(&script_path, script).with_context(|| {
        format!(
            "failed to write update helper script {}",
            script_path.display()
        )
    })?;

    std::process::Command::new("cmd")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .context("failed to launch Windows update helper script")?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str, url: &str) -> GitHubAsset {
        GitHubAsset {
            name: name.to_owned(),
            browser_download_url: url.to_owned(),
            size: 1024,
        }
    }

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.2.0", "0.2.1"));
        assert!(is_newer_version("0.2.0", "1.0.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "v0.2.0"));
        assert!(!is_newer_version("0.2.1", "0.2.0"));
        assert!(!is_newer_version("1.0.0", "0.9.9"));
        assert!(!is_newer_version("0.2.0", "0.2.0-beta.1"));
        assert!(!is_newer_version("0.2.0", "invalid"));
    }

    #[test]
    fn validates_github_download_urls() {
        assert!(is_allowed_github_download_url(
            "https://github.com/sh4dowfox4/Blaze/releases/download/v0.2.0/blaze.exe"
        ));
        assert!(is_allowed_github_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/123"
        ));
        assert!(!is_allowed_github_download_url(
            "http://github.com/sh4dowfox4/Blaze/releases/download/v0.2.0/blaze.exe"
        ));
        assert!(!is_allowed_github_download_url(
            "https://evil.example/blaze.exe"
        ));
        assert!(!is_allowed_github_download_url(
            "https://notgithub.com/blaze.exe"
        ));
    }

    #[test]
    fn resolves_versioned_update_target_filename() {
        let old_linux = Path::new("/home/user/apps/Blaze-0.7.14-x86_64.AppImage");
        assert_eq!(
            resolved_update_target(old_linux, Some("Blaze-0.8.0-x86_64.AppImage")),
            PathBuf::from("/home/user/apps/Blaze-0.8.0-x86_64.AppImage")
        );
        assert_eq!(
            resolved_update_target(old_linux, Some("../evil.AppImage")),
            old_linux.to_path_buf()
        );
        assert_eq!(
            resolved_update_target(old_linux, None),
            old_linux.to_path_buf()
        );
        assert_eq!(
            resolved_update_target(
                Path::new("/apps/Blaze-0.7.14-x86_64.exe"),
                Some("sub/Blaze-0.8.0-x86_64.exe")
            ),
            PathBuf::from("/apps/Blaze-0.8.0-x86_64.exe")
        );
        assert_eq!(
            resolved_update_target(old_linux, Some("Blaze&calc.exe.AppImage")),
            old_linux.to_path_buf()
        );
    }

    #[test]
    fn escapes_and_rejects_unsafe_windows_batch_paths() {
        assert_eq!(
            escape_windows_batch_path(Path::new(r"C:\Apps\100%Blaze\blaze.exe")).unwrap(),
            r"C:\Apps\100%%Blaze\blaze.exe"
        );
        for bad in [
            r#"C:\Apps\bad"quote.exe"#,
            r"C:\Apps\bad&calc.exe",
            r"C:\Apps\bad|calc.exe",
            r"C:\Apps\bad^calc.exe",
            r"C:\Apps\bad!var!.exe",
        ] {
            assert!(escape_windows_batch_path(Path::new(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn selects_matching_platform_and_arch_assets() {
        let base = "https://github.com/sh4dowfox4/Blaze/releases/download/v0.3.0";
        let assets = vec![
            asset(
                "Blaze-0.3.0-x86_64.AppImage",
                &format!("{base}/Blaze-0.3.0-x86_64.AppImage"),
            ),
            asset(
                "Blaze-0.3.0-aarch64.AppImage",
                &format!("{base}/Blaze-0.3.0-aarch64.AppImage"),
            ),
            asset("blaze-x86_64.exe", &format!("{base}/blaze-x86_64.exe")),
            asset("blaze-arm64.exe", &format!("{base}/blaze-arm64.exe")),
        ];

        assert_eq!(
            select_asset(&assets, "linux", "x86_64").map(|a| a.name.as_str()),
            Some("Blaze-0.3.0-x86_64.AppImage")
        );
        assert_eq!(
            select_asset(&assets, "linux", "aarch64").map(|a| a.name.as_str()),
            Some("Blaze-0.3.0-aarch64.AppImage")
        );
        assert_eq!(
            select_asset(&assets, "windows", "x86_64").map(|a| a.name.as_str()),
            Some("blaze-x86_64.exe")
        );
        assert_eq!(
            select_asset(&assets, "windows", "aarch64").map(|a| a.name.as_str()),
            Some("blaze-arm64.exe")
        );

        let neutral = vec![
            asset("blaze.exe", &format!("{base}/blaze.exe")),
            asset("Blaze.AppImage", &format!("{base}/Blaze.AppImage")),
        ];
        assert_eq!(
            select_asset(&neutral, "windows", "x86_64").map(|a| a.name.as_str()),
            Some("blaze.exe")
        );
        assert_eq!(
            select_asset(&neutral, "linux", "x86_64").map(|a| a.name.as_str()),
            Some("Blaze.AppImage")
        );

        // Do not pick wrong arch when only a different arch exists.
        let arm_only = vec![asset("blaze-arm64.exe", &format!("{base}/blaze-arm64.exe"))];
        assert_eq!(select_asset(&arm_only, "windows", "x86_64"), None);
    }
}
