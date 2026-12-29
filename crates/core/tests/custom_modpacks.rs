//! Export -> import round trip for community `.mrpack` sharing.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use stl_core::{
    AuthEndpoints, Command, Config, Core, Endpoints, Event, Instance, Loader, TokenStore,
};
use stl_meta::Platform;

fn test_core(dir: &Path) -> Core {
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

fn wait_event<F>(core: &Core, timeout: Duration, mut matches: F) -> Event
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

fn wait_instance_saved(core: &Core) -> String {
    match wait_event(core, Duration::from_secs(10), |event| {
        matches!(event, Event::InstanceSaved(_))
    }) {
        Event::InstanceSaved(id) => id,
        _ => unreachable!(),
    }
}

#[test]
fn exports_selected_files_and_imports_them_with_icon() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let core = test_core(tmp.path());
    let avatar = tmp.path().join("avatar.png");
    fs::write(&avatar, b"\x89PNG\r\n\x1a\nfake-avatar-bytes").unwrap();

    core.send(Command::SaveInstance(Instance {
        name: "Round Trip Source".into(),
        version: "1.21.1".into(),
        loader: Loader::Fabric {
            version: "0.16.9".into(),
        },
        icon_path: Some(avatar),
        ..Instance::default()
    }));
    let source_id = wait_instance_saved(&core);
    let source_root = core.instance_folder(&source_id);
    fs::create_dir_all(source_root.join("config")).unwrap();
    fs::write(source_root.join("config/game.toml"), b"difficulty=hard").unwrap();
    fs::write(source_root.join("options.txt"), b"fov:90").unwrap();
    fs::write(source_root.join("unselected.txt"), b"do not include").unwrap();

    let destination = tmp.path().join("shared/my-pack.mrpack");
    core.send(Command::ExportCustomModpack {
        request_id: 7,
        instance: source_id.clone(),
        selection: vec!["config".into(), "options.txt".into()],
        name: "Round Trip Pack".into(),
        description: "A shared test pack".into(),
        destination: destination.clone(),
    });
    match wait_event(&core, Duration::from_secs(20), |event| {
        matches!(event, Event::CustomModpackExported { request_id: 7, .. })
    }) {
        Event::CustomModpackExported { result, .. } => {
            let path = result.expect("export should succeed");
            assert_eq!(path, destination);
        }
        _ => unreachable!(),
    }
    assert!(destination.is_file());

    let file = fs::File::open(&destination).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let names: Vec<String> = (0..archive.len())
        .filter_map(|index| {
            archive
                .by_index(index)
                .ok()
                .map(|entry| entry.name().to_owned())
        })
        .collect();
    assert!(names.contains(&"modrinth.index.json".to_owned()));
    assert!(names.contains(&"overrides/config/game.toml".to_owned()));
    assert!(names.contains(&"overrides/options.txt".to_owned()));
    assert!(names.contains(&"pack.png".to_owned()));
    assert!(!names.iter().any(|name| name.contains("unselected")));
    assert!(!names.iter().any(|name| name.contains("instance.json")));

    let mut manifest = String::new();
    {
        use std::io::Read as _;
        archive
            .by_name("modrinth.index.json")
            .unwrap()
            .read_to_string(&mut manifest)
            .unwrap();
    }
    let manifest: serde_json::Value = serde_json::from_str(&manifest).unwrap();
    assert_eq!(manifest["formatVersion"], 1);
    assert_eq!(manifest["game"], "minecraft");
    assert_eq!(manifest["name"], "Round Trip Pack");
    assert_eq!(manifest["summary"], "A shared test pack");
    assert_eq!(manifest["dependencies"]["minecraft"], "1.21.1");
    assert_eq!(manifest["dependencies"]["fabric-loader"], "0.16.9");
    assert!(manifest["files"].as_array().is_some_and(Vec::is_empty));

    // Import the archive as a brand-new instance.
    core.send(Command::InstallMrpack {
        archive: destination,
        instance: Instance::default(),
    });
    let mut imported_id = None;
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline && imported_id.is_none() {
        match core.wait_event(Duration::from_millis(250)) {
            Some(Event::InstanceSaved(id)) => imported_id = Some(id),
            Some(Event::JobFinished(Ok(_))) => {
                assert!(
                    imported_id.is_some(),
                    "InstanceSaved should arrive before JobFinished"
                );
                break;
            }
            Some(Event::JobFinished(Err(error))) => panic!("import failed: {error}"),
            Some(Event::Error(error)) => panic!("import error: {error}"),
            _ => {}
        }
    }
    let imported_id = imported_id.expect("import produced an instance");
    let imported_root = core.instance_folder(&imported_id);
    assert_eq!(
        fs::read(imported_root.join("config/game.toml")).unwrap(),
        b"difficulty=hard"
    );
    assert_eq!(
        fs::read(imported_root.join("options.txt")).unwrap(),
        b"fov:90"
    );
    assert!(imported_root.join("icon.png").is_file());
    let instance_json: serde_json::Value =
        serde_json::from_slice(&fs::read(imported_root.join("instance.json")).unwrap()).unwrap();
    assert_eq!(instance_json["name"], "Round Trip Pack");
    assert_eq!(instance_json["version"], "1.21.1");
    assert_eq!(instance_json["loader"]["kind"], "fabric");
    assert_eq!(instance_json["loader"]["version"], "0.16.9");
    assert!(
        instance_json["icon_path"]
            .as_str()
            .is_some_and(|path| path.ends_with("icon.png"))
    );
}

#[test]
fn rejects_unsafe_or_empty_export_selection() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let core = test_core(tmp.path());
    core.send(Command::SaveInstance(Instance {
        name: "Unsafe".into(),
        version: "1.21.1".into(),
        ..Instance::default()
    }));
    let id = wait_instance_saved(&core);
    core.send(Command::ExportCustomModpack {
        request_id: 9,
        instance: id.clone(),
        selection: vec!["../outside".into()],
        name: "Bad".into(),
        description: String::new(),
        destination: tmp.path().join("bad.mrpack"),
    });
    match wait_event(&core, Duration::from_secs(10), |event| {
        matches!(event, Event::CustomModpackExported { request_id: 9, .. })
    }) {
        Event::CustomModpackExported { result, .. } => {
            assert!(result.is_err());
        }
        _ => unreachable!(),
    }
    assert!(!tmp.path().join("bad.mrpack").exists());

    core.send(Command::ExportCustomModpack {
        request_id: 10,
        instance: id,
        selection: Vec::new(),
        name: "Bad".into(),
        description: String::new(),
        destination: tmp.path().join("empty.mrpack"),
    });
    match wait_event(&core, Duration::from_secs(10), |event| {
        matches!(event, Event::CustomModpackExported { request_id: 10, .. })
    }) {
        Event::CustomModpackExported { result, .. } => assert!(result.is_err()),
        _ => unreachable!(),
    }
}
