//! Verifies that Horizon `.hmod` files are resolved from `horizon-mods/`
//! and their embedded icons are extracted into the metadata cache.

use std::io::Write as _;
use std::time::{Duration, Instant};

use stl_core::{
    AuthEndpoints, Command, Config, Core, Endpoints, Event, Instance, Loader, TokenStore,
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
fn horizon_hmod_icons_are_extracted_from_horizon_mods_directory() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let core = test_core(tmp.path());
    core.send(Command::SaveInstance(Instance {
        name: "Horizon Icons".into(),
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

    let root = core.instance_folder(&instance_id);
    let mods_dir = root.join("horizon-mods");
    std::fs::create_dir_all(&mods_dir).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    let pixels = image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 180, 220, 255]));
    image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let hmod = mods_dir.join("demo.hmod");
    {
        let file = std::fs::File::create(&hmod).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(
            "horizon-mod.toml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(b"id = \"demo\"\nname = \"Demo Mod\"\nversion = \"1.0.0\"\nauthors = [\"Blaze\"]\napi = \"0.2\"\n")
            .unwrap();
        zip.start_file("icon.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(png.get_ref()).unwrap();
        zip.finish().unwrap();
    }
    std::fs::write(root.join("horizon-mods.txt"), "mod.demo:true\n").unwrap();

    core.send(Command::RefreshInstanceFiles(instance_id.clone()));
    let files = match wait_for_event(&core, Duration::from_secs(10), |event| {
        matches!(event, Event::InstanceFiles { instance, .. } if instance == &instance_id)
    }) {
        Event::InstanceFiles { files, .. } => files,
        _ => unreachable!(),
    };
    let demo = files
        .iter()
        .find(|file| file.filename == "demo.hmod")
        .expect("demo.hmod listed");
    assert_eq!(demo.author.as_deref(), Some("Blaze"));
    assert_eq!(demo.provider.as_deref(), Some("Horizon"));
    assert!(demo.enabled);

    let icon = match wait_for_event(&core, Duration::from_secs(10), |event| {
        matches!(event, Event::InstanceFileIconUpdated { filename, .. } if filename == "demo.hmod")
    }) {
        Event::InstanceFileIconUpdated { icon_path, .. } => icon_path,
        _ => unreachable!(),
    };
    assert!(icon.is_file(), "icon should exist at {}", icon.display());
    let decoded = image::open(&icon).expect("valid extracted icon");
    assert_eq!((decoded.width(), decoded.height()), (96, 96));
}
