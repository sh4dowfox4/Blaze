//! Live integration tests against Modrinth and the CurseForge proxy (`api.stserver.ru/v1`).
//!
//! Run explicitly with network access:
//!   cargo test -p stl-core --test live_catalog_and_modpacks -- --ignored --nocapture

use std::time::{Duration, Instant};

use stl_core::{
    AuthEndpoints, CatalogAutoInstallRequest, CatalogProject, CatalogProvider,
    CatalogSearchRequest, CatalogVersion, CatalogVersionsRequest, Command, Config, Core, Endpoints,
    Event, Instance, Loader, TokenStore,
};
use stl_meta::Platform;

fn is_valid_zip(path: &std::path::Path) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    zip::ZipArchive::new(file).is_ok()
}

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

fn wait_for_search(core: &Core, request_id: u64, timeout: Duration) -> Vec<CatalogProject> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for search {request_id}"
        );
        match core.wait_event(remaining.min(Duration::from_millis(500))) {
            Some(Event::CatalogSearchResults {
                request_id: id,
                results,
                ..
            }) if id == request_id => return results,
            Some(Event::CatalogSearchFailed {
                request_id: id,
                error,
            }) if id == request_id => panic!("search {id} failed: {error}"),
            _ => {}
        }
    }
}

fn wait_for_versions(core: &Core, request_key: &str, timeout: Duration) -> Vec<CatalogVersion> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for versions {request_key}"
        );
        match core.wait_event(remaining.min(Duration::from_millis(500))) {
            Some(Event::CatalogVersionsLoaded {
                request_key: key,
                versions,
            }) if key == request_key => return versions,
            Some(Event::CatalogVersionsFailed {
                request_key: key,
                error,
            }) if key == request_key => panic!("versions {key} failed: {error}"),
            _ => {}
        }
    }
}

fn wait_for_saved_instance(core: &Core, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for InstanceSaved");
        match core.wait_event(remaining.min(Duration::from_millis(500))) {
            Some(Event::InstanceSaved(id)) => return id,
            Some(Event::Error(e)) => panic!("error saving instance: {e}"),
            _ => {}
        }
    }
}

fn wait_for_catalog_install(
    core: &Core,
    request_id: u64,
    timeout: Duration,
) -> Result<String, String> {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(format!(
                "timed out waiting for catalog install request {request_id}"
            ));
        }
        match core.wait_event(remaining.min(Duration::from_millis(500))) {
            Some(Event::CatalogInstallFinished {
                request_id: id,
                instance,
                result,
                ..
            }) if id == request_id => return result.map(|()| instance),
            Some(Event::Warning(msg)) => eprintln!("[warning] {msg}"),
            Some(Event::Error(msg)) => eprintln!("[error] {msg}"),
            _ => {}
        }
    }
}

#[test]
#[ignore]
fn live_modrinth_selective_mod_and_duplicate_check() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let core = test_core(tmp.path());

    core.send(Command::SaveInstance(Instance {
        name: "Fabric Test".into(),
        version: "1.21.1".into(),
        loader: Loader::Fabric {
            version: "0.16.9".into(),
        },
        ..Instance::default()
    }));
    let inst_id = wait_for_saved_instance(&core, Duration::from_secs(10));

    // 1. Search Sodium on Modrinth
    core.send(Command::SearchCatalog {
        request_id: 1,
        request: CatalogSearchRequest {
            provider: CatalogProvider::Modrinth,
            kind: "mods".into(),
            query: "sodium".into(),
            game_version: "1.21.1".into(),
            loader: "Fabric".into(),
            environment: String::new(),
            account: String::new(),
            limit: 5,
            offset: 0,
            sort: "downloads".into(),
        },
    });
    let hits = wait_for_search(&core, 1, Duration::from_secs(20));
    assert!(!hits.is_empty(), "expected Sodium search hits");
    let sodium = &hits[0];
    println!(
        "[modrinth] top hit: {} ({})",
        sodium.title, sodium.project_id
    );

    // 2. Auto-install latest compatible version
    core.send(Command::InstallCatalogAuto {
        request_id: 10,
        instance: inst_id.clone(),
        request: CatalogAutoInstallRequest {
            provider: CatalogProvider::Modrinth,
            project_id: sodium.project_id.clone(),
            project_title: sodium.title.clone(),
            kind: "mods".into(),
            icon_url: None,
        },
    });
    wait_for_catalog_install(&core, 10, Duration::from_secs(60))
        .expect("modrinth auto install should succeed");

    let mods_dir = core.instance_folder(&inst_id).join("mods");
    let jars: Vec<_> = std::fs::read_dir(&mods_dir)
        .expect("read mods")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    assert_eq!(jars.len(), 1, "expected 1 jar in mods/, got {jars:?}");
    assert!(is_valid_zip(&jars[0]), "downloaded jar is not a valid zip");
    println!("[modrinth] installed {}", jars[0].display());

    // 3. Rename to .disabled and verify duplicate protection blocks re-install
    let disabled = jars[0].with_file_name(format!(
        "{}.disabled",
        jars[0].file_name().unwrap().to_string_lossy()
    ));
    std::fs::rename(&jars[0], &disabled).expect("rename to disabled");

    core.send(Command::InstallCatalogAuto {
        request_id: 11,
        instance: inst_id,
        request: CatalogAutoInstallRequest {
            provider: CatalogProvider::Modrinth,
            project_id: sodium.project_id.clone(),
            project_title: sodium.title.clone(),
            kind: "mods".into(),
            icon_url: None,
        },
    });
    let dup_res = wait_for_catalog_install(&core, 11, Duration::from_secs(60));
    assert!(
        dup_res.is_err(),
        "expected duplicate error when .disabled file exists"
    );
    println!(
        "[modrinth] duplicate .disabled protection OK: {}",
        dup_res.unwrap_err()
    );
}

#[test]
#[ignore]
fn live_curseforge_selective_mod_and_loader_separation() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let core = test_core(tmp.path());

    core.send(Command::SaveInstance(Instance {
        name: "CF Fabric Test".into(),
        version: "1.21.1".into(),
        loader: Loader::Fabric {
            version: "0.16.9".into(),
        },
        ..Instance::default()
    }));
    let inst_id = wait_for_saved_instance(&core, Duration::from_secs(10));

    // 1. Search Sodium on CurseForge proxy
    core.send(Command::SearchCatalog {
        request_id: 2,
        request: CatalogSearchRequest {
            provider: CatalogProvider::CurseForge,
            kind: "mods".into(),
            query: "sodium".into(),
            game_version: "1.21.1".into(),
            loader: "Fabric".into(),
            environment: String::new(),
            account: String::new(),
            limit: 5,
            offset: 0,
            sort: "downloads".into(),
        },
    });
    let hits = wait_for_search(&core, 2, Duration::from_secs(20));
    assert!(!hits.is_empty(), "expected CurseForge Sodium hits");
    let sodium = hits
        .iter()
        .find(|p| p.title.eq_ignore_ascii_case("sodium"))
        .unwrap_or(&hits[0]);
    println!(
        "[curseforge] hit: {} (id={})",
        sodium.title, sodium.project_id
    );

    // 2. Fetch versions with empty loader and verify specific loaders don't also carry "any"
    core.send(Command::LoadCatalogVersions(CatalogVersionsRequest {
        request_key: "cf-check".into(),
        provider: CatalogProvider::CurseForge,
        project_id: sodium.project_id.clone(),
        kind: "mods".into(),
        game_version: "1.21.1".into(),
        loader: String::new(),
    }));
    let all_versions = wait_for_versions(&core, "cf-check", Duration::from_secs(30));
    assert!(!all_versions.is_empty(), "expected CurseForge versions");
    for v in &all_versions {
        if v.loaders.iter().any(|l| l != "any") {
            assert!(
                !v.loaders.iter().any(|l| l == "any"),
                "version {} has both specific loader and 'any': {:?}",
                v.file_name,
                v.loaders
            );
        }
    }
    println!(
        "[curseforge] loader separation OK across {} versions",
        all_versions.len()
    );

    // 3. Auto-install latest Fabric 1.21.1 version
    core.send(Command::InstallCatalogAuto {
        request_id: 20,
        instance: inst_id.clone(),
        request: CatalogAutoInstallRequest {
            provider: CatalogProvider::CurseForge,
            project_id: sodium.project_id.clone(),
            project_title: sodium.title.clone(),
            kind: "mods".into(),
            icon_url: None,
        },
    });
    wait_for_catalog_install(&core, 20, Duration::from_secs(60))
        .expect("curseforge auto install should succeed");

    let mods_dir = core.instance_folder(&inst_id).join("mods");
    let jars: Vec<_> = std::fs::read_dir(&mods_dir)
        .expect("read mods")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    assert_eq!(jars.len(), 1, "expected 1 jar in mods/, got {jars:?}");
    assert!(
        is_valid_zip(&jars[0]),
        "downloaded CF jar is not a valid zip"
    );
    println!("[curseforge] installed {}", jars[0].display());
}

#[test]
#[ignore]
fn live_modrinth_modpack_async_install() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let core = test_core(tmp.path());

    core.send(Command::InstallCatalogModpack {
        request_id: 30,
        request: CatalogAutoInstallRequest {
            provider: CatalogProvider::Modrinth,
            project_id: "additive".into(),
            project_title: "Additive".into(),
            kind: "modpacks".into(),
            icon_url: None,
        },
    });

    let start = Instant::now();
    let instance_id = wait_for_catalog_install(&core, 30, Duration::from_secs(180))
        .expect("Modrinth modpack install should succeed");
    let elapsed = start.elapsed();

    let inst_dir = core.instance_folder(&instance_id);
    assert!(
        inst_dir.join("instance.json").is_file(),
        "missing instance.json"
    );
    let mods_count = std::fs::read_dir(inst_dir.join("mods"))
        .map(|rd| rd.filter_map(|e| e.ok()).count())
        .unwrap_or(0);
    assert!(
        mods_count > 0,
        "expected mods downloaded into {}",
        inst_dir.display()
    );
    println!(
        "[mrpack] installed '{instance_id}' with {mods_count} mod files in {:.1}s",
        elapsed.as_secs_f32()
    );
}

#[test]
#[ignore]
fn live_curseforge_modpack_async_install() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let core = test_core(tmp.path());

    core.send(Command::SearchCatalog {
        request_id: 4,
        request: CatalogSearchRequest {
            provider: CatalogProvider::CurseForge,
            kind: "modpacks".into(),
            query: "fabulously optimized".into(),
            game_version: String::new(),
            loader: String::new(),
            environment: String::new(),
            account: String::new(),
            limit: 5,
            offset: 0,
            sort: "downloads".into(),
        },
    });
    let hits = wait_for_search(&core, 4, Duration::from_secs(20));
    assert!(!hits.is_empty(), "expected CurseForge modpack hits");
    let pack = &hits[0];
    println!(
        "[cf-modpack] installing '{}' (id={})",
        pack.title, pack.project_id
    );

    core.send(Command::InstallCatalogModpack {
        request_id: 40,
        request: CatalogAutoInstallRequest {
            provider: CatalogProvider::CurseForge,
            project_id: pack.project_id.clone(),
            project_title: pack.title.clone(),
            kind: "modpacks".into(),
            icon_url: pack.icon_url.clone(),
        },
    });

    let start = Instant::now();
    let instance_id = wait_for_catalog_install(&core, 40, Duration::from_secs(240))
        .expect("CurseForge modpack install should succeed");
    let elapsed = start.elapsed();

    let inst_dir = core.instance_folder(&instance_id);
    assert!(
        inst_dir.join("instance.json").is_file(),
        "missing instance.json"
    );
    let mods_count = std::fs::read_dir(inst_dir.join("mods"))
        .map(|rd| rd.filter_map(|e| e.ok()).count())
        .unwrap_or(0);
    assert!(
        mods_count > 0,
        "expected mods downloaded into {}",
        inst_dir.display()
    );
    println!(
        "[cf-modpack] installed '{instance_id}' with {mods_count} mod files in {:.1}s",
        elapsed.as_secs_f32()
    );
}
