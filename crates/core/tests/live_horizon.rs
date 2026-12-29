//! Live checks against the public Horizon mod registry.
//!
//! Run with network access:
//!   cargo test -p stl-core --test live_horizon -- --ignored --nocapture

use std::time::{Duration, Instant};

use stl_core::{
    AuthEndpoints, CatalogAutoInstallRequest, CatalogDetailsRequest, CatalogProvider,
    CatalogSearchRequest, CatalogVersionsRequest, Command, Config, Core, Endpoints, Event,
    Instance, Loader, TokenStore,
};
use stl_meta::Platform;

fn test_core(dir: &std::path::Path) -> Core {
    Core::start(
        Config {
            data_dir: dir.to_path_buf(),
            endpoints: Endpoints::default(),
            auth: AuthEndpoints::default(),
            tokens: TokenStore::None,
            platform: Platform::current(),
            allow_http: false,
        },
        || {},
    )
    .expect("core should start")
}

fn wait_for_event<F>(core: &Core, timeout: Duration, mut matches: F) -> Event
where
    F: FnMut(&Event) -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for event");
        if let Some(event) = core.wait_event(remaining.min(Duration::from_millis(250)))
            && matches(&event)
        {
            return event;
        }
    }
}

#[test]
#[ignore]
fn live_horizon_search_versions_details_and_mod_install() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let core = test_core(tmp.path());

    core.send(Command::SearchCatalog {
        request_id: 1,
        request: CatalogSearchRequest {
            provider: CatalogProvider::Horizon,
            kind: "mods".into(),
            query: "Zoom".into(),
            game_version: String::new(),
            loader: String::new(),
            environment: String::new(),
            account: String::new(),
            limit: 10,
            offset: 0,
            sort: "downloads".into(),
        },
    });
    let results = match wait_for_event(&core, Duration::from_secs(60), |event| {
        matches!(event, Event::CatalogSearchResults { request_id: 1, .. })
    }) {
        Event::CatalogSearchResults {
            results,
            total_hits,
            available_game_versions,
            ..
        } => (results, total_hits, available_game_versions),
        _ => unreachable!(),
    };
    assert!(!results.0.is_empty(), "Horizon search should return mods");
    let zoom = results
        .0
        .iter()
        .find(|project| project.project_id == "zoom" || project.title.eq_ignore_ascii_case("Zoom"))
        .expect("Zoom mod should be in the Horizon registry");
    assert_eq!(zoom.provider, CatalogProvider::Horizon);
    assert_eq!(zoom.kind, "mods");
    assert!(zoom.icon_url.is_some());
    assert!(!zoom.game_versions.is_empty());
    assert!(results.1.is_some());
    assert!(
        !results.2.is_empty(),
        "Horizon filter should list supported game versions"
    );
    for version in &zoom.game_versions {
        assert!(results.2.contains(version));
    }

    core.send(Command::LoadCatalogDetails(CatalogDetailsRequest {
        request_key: "horizon:zoom".into(),
        provider: CatalogProvider::Horizon,
        project_id: "zoom".into(),
        kind: "mods".into(),
    }));
    match wait_for_event(
        &core,
        Duration::from_secs(60),
        |event| matches!(event, Event::CatalogDetailsLoaded { request_key, .. } if request_key == "horizon:zoom"),
    ) {
        Event::CatalogDetailsLoaded { details, .. } => {
            assert!(!details.title.is_empty());
            assert!(!details.body.is_empty());
        }
        _ => unreachable!(),
    }

    core.send(Command::LoadCatalogVersions(CatalogVersionsRequest {
        request_key: "horizon:zoom:versions".into(),
        provider: CatalogProvider::Horizon,
        project_id: "zoom".into(),
        kind: "mods".into(),
        game_version: String::new(),
        loader: String::new(),
    }));
    match wait_for_event(
        &core,
        Duration::from_secs(60),
        |event| matches!(event, Event::CatalogVersionsLoaded { request_key, .. } if request_key == "horizon:zoom:versions"),
    ) {
        Event::CatalogVersionsLoaded { versions, .. } => {
            assert!(!versions.is_empty());
            assert!(versions.iter().all(|version| {
                version
                    .download_url
                    .starts_with("https://github.com/horizon-rust/horizon-mods/releases/download/")
            }));
            assert!(versions.iter().any(|version| version.sha256.is_some()));
        }
        _ => unreachable!(),
    }

    core.send(Command::SaveInstance(Instance {
        name: "Horizon Live".into(),
        version: "26.4.1".into(),
        loader: Loader::Horizon,
        ..Instance::default()
    }));
    let instance_id = match wait_for_event(&core, Duration::from_secs(10), |event| {
        matches!(event, Event::InstanceSaved(_))
    }) {
        Event::InstanceSaved(id) => id,
        _ => unreachable!(),
    };

    core.send(Command::InstallCatalogAuto {
        request_id: 42,
        instance: instance_id.clone(),
        request: CatalogAutoInstallRequest {
            provider: CatalogProvider::Horizon,
            project_id: "zoom".into(),
            project_title: "Zoom".into(),
            kind: "mods".into(),
            icon_url: None,
        },
    });
    match wait_for_event(&core, Duration::from_secs(120), |event| {
        matches!(event, Event::CatalogInstallFinished { request_id: 42, .. })
    }) {
        Event::CatalogInstallFinished { result, .. } => {
            assert_eq!(result, Ok(()), "Horizon mod install should succeed");
        }
        _ => unreachable!(),
    }
    let root = core.instance_folder(&instance_id);
    let installed = root.join("horizon-mods/zoom.hmod");
    assert!(installed.is_file(), "expected {}", installed.display());
    assert!(std::fs::metadata(&installed).unwrap().len() > 4096);
    let enabled = std::fs::read_to_string(root.join("horizon-mods.txt")).unwrap();
    assert!(enabled.lines().any(|line| line == "mod.zoom:true"));
}
