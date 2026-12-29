//! Carries out a plan: makes files present, then starts the game.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result};
use stl_fetch::{Downloader, FileIndex, Progress};
use stl_java::LaunchSpec;
use stl_meta::Platform;
use tokio_util::sync::CancellationToken;

use crate::instance::Instance;
use crate::layout::Layout;
use crate::plan::LaunchPlan;
use crate::player::Player;

/// Downloads bad or missing managed files and prepares natives. With `repair`
/// every file is rehashed. Only `store/` and `java/` are written to.
pub(crate) async fn install(
    plan: &LaunchPlan,
    downloader: &Downloader,
    index: Arc<FileIndex>,
    repair: bool,
    progress: Arc<Progress>,
    cancel: CancellationToken,
) -> Result<usize> {
    let files = plan.files.clone();
    let result = downloader
        .ensure(files, index.clone(), repair, progress, cancel)
        .await;
    // Keep what was verified even if the job failed or was cancelled.
    let saved = index.save();
    let count = result?;
    saved?;

    for dir in &plan.dirs {
        std::fs::create_dir_all(dir)?;
    }
    for link in &plan.links {
        make_link(link)?;
    }
    if !plan.asset_copies.is_empty() {
        let copies = plan.asset_copies.clone();
        tokio::task::spawn_blocking(move || materialize_asset_copies(&copies)).await??;
    }
    let (natives, dir) = (plan.natives.clone(), plan.natives_dir.clone());
    tokio::task::spawn_blocking(move || crate::natives::extract(&natives, &dir, repair)).await??;
    Ok(count)
}

fn materialize_asset_copies(copies: &[crate::plan::AssetCopy]) -> Result<()> {
    for copy in copies {
        let source_len = std::fs::metadata(&copy.source)
            .with_context(|| format!("missing asset object {}", copy.source.display()))?
            .len();
        if std::fs::metadata(&copy.dest).is_ok_and(|meta| meta.len() == source_len) {
            continue;
        }
        if let Some(parent) = copy.dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let _ = std::fs::remove_file(&copy.dest);
        if std::fs::hard_link(&copy.source, &copy.dest).is_err() {
            std::fs::copy(&copy.source, &copy.dest)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn make_link(link: &stl_java::Link) -> Result<()> {
    if std::fs::read_link(&link.path).is_ok_and(|t| t.as_os_str() == link.target.as_str()) {
        return Ok(());
    }
    if let Some(parent) = link.path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(&link.path);
    std::os::unix::fs::symlink(&link.target, &link.path)
        .with_context(|| format!("cannot link {}", link.path.display()))
}

/// Windows runtimes contain no links.
#[cfg(not(unix))]
pub(crate) fn make_link(_: &stl_java::Link) -> Result<()> {
    Ok(())
}

pub(crate) fn launch_spec(
    plan: &LaunchPlan,
    layout: &Layout,
    instance: &Instance,
    player: &Player,
    platform: Platform,
    default_wrapper: &str,
) -> Result<LaunchSpec> {
    let game_dir = layout.instance(&instance.id);
    std::fs::create_dir_all(&game_dir).context("cannot create the instance directory")?;

    let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let assets_root = layout.assets();
    let game_assets = plan.game_assets.as_ref().unwrap_or(&assets_root);
    let mut classpath = Vec::with_capacity(plan.classpath.len());
    classpath.extend(plan.classpath.iter().map(|p| path(p)));
    let values = HashMap::from([
        ("auth_player_name", player.name.clone()),
        ("auth_uuid", player.uuid.clone()),
        ("auth_access_token", player.token.clone()),
        (
            "auth_session",
            format!("token:{}:{}", player.token, player.uuid),
        ),
        ("user_properties", "{}".to_owned()),
        ("profile_name", player.name.clone()),
        ("auth_xuid", String::new()),
        ("clientid", String::new()),
        (
            "user_type",
            match (player.demo, player.offline) {
                (true, _) | (_, true) => "legacy",
                (false, false) => "msa",
            }
            .to_owned(),
        ),
        ("version_name", instance.version.clone()),
        ("version_type", plan.version_type.clone()),
        ("game_directory", path(&game_dir)),
        ("assets_root", path(&assets_root)),
        ("game_assets", path(game_assets)),
        ("assets_index_name", plan.asset_index.clone()),
        ("natives_directory", path(&plan.natives_dir)),
        ("library_directory", path(&layout.store().join("maven"))),
        ("classpath", classpath.join(platform.classpath_separator())),
        (
            "classpath_separator",
            platform.classpath_separator().to_owned(),
        ),
        ("launcher_name", "Blaze".to_owned()),
        ("launcher_version", env!("CARGO_PKG_VERSION").to_owned()),
    ]);
    let fill = |a: &String| crate::args::substitute(a, &values);
    let mut args = Vec::with_capacity(plan.jvm_args.len() + 1 + plan.game_args.len() + 2);
    args.extend(plan.jvm_args.iter().map(fill));
    args.push(plan.main_class.clone());
    args.extend(plan.game_args.iter().map(fill));

    append_server_quick_play_args(&mut args, instance);

    let mut secrets = Vec::with_capacity(1);
    match (player.demo, player.offline) {
        (true, _) => args.push("--demo".into()),
        (false, false) => secrets.push(player.token.clone()),
        (false, true) => {}
    }

    let wrapper_raw = instance
        .wrapper_command
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_wrapper)
        .trim();
    let wrapper = if wrapper_raw.is_empty() {
        Vec::new()
    } else {
        crate::args::split(wrapper_raw)?
    };

    Ok(LaunchSpec {
        java: plan.java.clone(),
        wrapper,
        args,
        cwd: game_dir,
        secrets,
    })
}

/// Adds Minecraft Quick Play arguments only to server-season instances.
fn append_server_quick_play_args(args: &mut Vec<String>, instance: &Instance) {
    let Some(server_address) = instance
        .season
        .as_ref()
        .and_then(|season| season.server_address.as_deref())
    else {
        return;
    };

    args.push("--quickPlayMultiplayer".into());
    args.push(server_address.to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::season::SeasonInstance;

    #[test]
    fn adds_quick_play_only_for_server_season_instances() {
        let mut instance = Instance::default();
        instance.season = Some(SeasonInstance {
            id: "season-7".into(),
            revision: 1,
            server_address: Some("play.example.com:25565".into()),
        });

        let mut args = Vec::new();
        append_server_quick_play_args(&mut args, &instance);

        assert_eq!(
            args,
            vec![
                "--quickPlayMultiplayer".to_owned(),
                "play.example.com:25565".to_owned(),
            ]
        );
    }

    #[test]
    fn personal_instances_do_not_receive_quick_play_args() {
        let instance = Instance::default();
        let mut args = Vec::new();

        append_server_quick_play_args(&mut args, &instance);

        assert!(args.is_empty());
    }
}
