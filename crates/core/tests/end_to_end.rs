//! Drives the core exactly as the interface does, against mock services. The
//! "Java runtime" is a shell script that prints its arguments, so this is
//! Unix only.
#![cfg(unix)]

mod support;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stl_core::*;
use stl_fetch::sha1_bytes;
use support::{Fault, Mock};

const FAKE_JAVA: &str = "#!/bin/sh\nif [ \"$1\" = \"-version\" ]; then echo 'openjdk version \"17.0.1\"' 1>&2; exit 0; fi\nfor a in \"$@\"; do echo \"arg $a\"; done\nexit 7\n";
const SECRET: &str = "mc-secret-token";

/// Publishes `body` and returns the `{url, sha1, size}` that describes it.
fn file(mock: &Mock, path: &str, body: &[u8]) -> Value {
    mock.put(path, body);
    json!({ "url": format!("{}{path}", mock.url), "sha1": sha1_bytes(body), "size": body.len() })
}

fn natives_jar() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("liblwjgl.so", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"native code").unwrap();
    zip.finish().unwrap().into_inner()
}

fn publish(mock: &Mock) {
    let asset = b"an asset";
    let hash = sha1_bytes(asset);
    mock.put(&format!("/res/{}/{hash}", &hash[..2]), asset);
    let index = json!({ "objects": { "minecraft/a.ogg": { "hash": hash, "size": asset.len() } } });
    let mut index_ref = file(mock, "/index.json", index.to_string().as_bytes());
    index_ref["id"] = json!("12");

    let mut natives = file(mock, "/natives.jar", &natives_jar());
    natives["path"] = json!("x/y/1/y-1-natives-linux.jar");
    let version = json!({
        "id": "1.20.4", "type": "release", "mainClass": "net.minecraft.client.main.Main",
        "assetIndex": index_ref,
        "downloads": { "client": file(mock, "/client.jar", b"client jar contents") },
        "libraries": [
            { "name": "x:lib:1", "downloads": { "artifact": file(mock, "/lib.jar", b"library contents") } },
            { "name": "x:y:1", "natives": { "linux": "natives-linux" },
              "downloads": { "classifiers": { "natives-linux": natives } } },
            { "name": "x:winonly:1", "rules": [{ "action": "allow", "os": { "name": "windows" } }],
              "downloads": { "artifact": { "url": "http://unused", "sha1": "0".repeat(40), "size": 1 } } }
        ],
        "arguments": {
            "jvm": ["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"],
            "game": ["--username", "${auth_player_name}", "--accessToken", "${auth_access_token}"]
        },
        "javaVersion": { "component": "java-runtime-gamma", "majorVersion": 17 }
    });
    let version = file(mock, "/1.20.4.json", version.to_string().as_bytes());
    let legacy_index = json!({
        "objects": { "minecraft/a.ogg": { "hash": hash.clone(), "size": asset.len() } },
        "map_to_resources": true
    });
    let mut legacy_index_ref = file(
        mock,
        "/legacy-index.json",
        legacy_index.to_string().as_bytes(),
    );
    legacy_index_ref["id"] = json!("pre-1.6");
    mock.put(
        "/libraries/org/apache/commons/commons-lang3/3.3.2/commons-lang3-3.3.2.jar",
        "legacy maven library",
    );
    mock.put(
        "/libraries/org/lwjgl/lwjgl/lwjgl-platform/2.9.0/lwjgl-platform-2.9.0-natives-linux.jar",
        natives_jar(),
    );
    let legacy_version_json = json!({
        "id": "1.12.2",
        "type": "release",
        "mainClass": "net.minecraft.client.main.Main",
        "minecraftArguments": "--username ${auth_player_name} --version ${version_name} --gameDir ${game_directory} --assetsDir ${game_assets} --assetIndex ${assets_index_name} --uuid ${auth_uuid} --accessToken ${auth_access_token} --userProperties ${user_properties} --userType ${user_type}",
        "assetIndex": legacy_index_ref,
        "downloads": { "client": file(mock, "/legacy-client.jar", b"legacy client contents") },
        "libraries": [
            { "name": "x:legacy:1", "downloads": { "artifact": file(mock, "/legacy-lib.jar", b"legacy library contents") } },
            { "name": "org.apache.commons:commons-lang3:3.3.2" },
            { "name": "org.lwjgl.lwjgl:lwjgl-platform:2.9.0",
              "natives": { "linux": "natives-linux" },
              "extract": { "exclude": ["META-INF/"] } }
        ]
    });
    let legacy_version = file(
        mock,
        "/1.12.2.json",
        legacy_version_json.to_string().as_bytes(),
    );
    mock.put(
        "/manifest.json",
        json!({ "versions": [
            { "id": "1.20.4", "type": "release", "url": version["url"], "sha1": version["sha1"],
              "releaseTime": "2023-12-07T12:00:00+00:00" },
            { "id": "1.12.2", "type": "release", "url": legacy_version["url"], "sha1": legacy_version["sha1"],
              "releaseTime": "2017-09-18T00:00:00+00:00" }
        ]})
        .to_string(),
    );

    let java = file(mock, "/java-bin", FAKE_JAVA.as_bytes());
    let runtime = json!({ "files": {
        "bin": { "type": "directory" },
        "bin/java": { "type": "file", "executable": true, "downloads": { "raw": java } },
        "bin/java-link": { "type": "link", "target": "java" }
    }});
    let runtime = file(mock, "/runtime.json", runtime.to_string().as_bytes());
    mock.put(
        "/java-all.json",
        json!({ "linux": {
            "java-runtime-gamma": [{ "manifest": &runtime }],
            "jre-legacy": [{ "manifest": &runtime }]
        }})
        .to_string(),
    );

    mock.put(
        "/fabric/versions/loader/1.20.4",
        json!([{ "loader": { "version": "0.15.0", "stable": true } }]).to_string(),
    );
    mock.put(
        "/maven/net/fabricmc/loader/0.15.0/loader-0.15.0.jar",
        "fabric loader",
    );
    mock.put("/fabric/versions/loader/1.20.4/0.15.0/profile/json", json!({
        "inheritsFrom": "1.20.4", "mainClass": "net.fabricmc.KnotClient",
        "libraries": [{ "name": "net.fabricmc:loader:0.15.0", "url": format!("{}/maven/", mock.url) }]
    }).to_string());

    let forge_profile = json!({
        "mainClass": "net.minecraft.launchwrapper.Launch",
        "+tweakers": ["net.minecraftforge.fml.common.launcher.FMLTweaker"],
        "libraries": [
            { "name": "net.minecraft:launchwrapper:1.12", "url": format!("{}/maven/", mock.url) }
        ]
    });
    let forge_profile_bytes = forge_profile.to_string().into_bytes();
    let forge_profile_sha256 = format!("{:x}", Sha256::digest(&forge_profile_bytes));
    mock.put(
        "/loader-meta/net.minecraftforge/1.12.2-14.23.5.2860.json",
        forge_profile_bytes,
    );
    mock.put(
        "/loader-meta/net.minecraftforge/index.json",
        json!({ "versions": [{
            "version": "1.12.2-14.23.5.2860",
            "sha256": forge_profile_sha256,
            "recommended": true,
            "requires": [{ "uid": "net.minecraft", "equals": "1.12.2" }]
        }]})
        .to_string(),
    );
    mock.put(
        "/maven/net/minecraft/launchwrapper/1.12/launchwrapper-1.12.jar",
        "launchwrapper",
    );

    mock.put(
        "/device",
        json!({ "user_code": "ABCD", "verification_uri": "https://example.test",
        "device_code": "d", "expires_in": 60, "interval": 1 })
        .to_string(),
    );
    mock.put(
        "/token",
        json!({ "access_token": "ms", "refresh_token": "r" }).to_string(),
    );
    mock.put(
        "/xbox",
        json!({ "Token": "xbl", "DisplayClaims": {} }).to_string(),
    );
    mock.put(
        "/xsts",
        json!({ "Token": "xsts", "DisplayClaims": { "xui": [{ "uhs": "h" }] } }).to_string(),
    );
    mock.put(
        "/mc/authentication/login_with_xbox",
        json!({ "access_token": SECRET, "expires_in": 86400 }).to_string(),
    );
    mock.put(
        "/mc/minecraft/profile",
        json!({ "id": "0123", "name": "Steve" }).to_string(),
    );
}

fn start(mock: &Mock, dir: &Path) -> Core {
    let url = |p: &str| format!("{}{p}", mock.url);
    let mut config = Config::new(dir.to_path_buf());
    config.endpoints = Endpoints {
        version_manifest: url("/manifest.json"),
        resources: url("/res"),
        libraries: url("/libraries/"),
        fabric: url("/fabric"),
        fabric_maven: url("/maven/"),
        java_runtimes: url("/java-all.json"),
        loader_meta: url("/loader-meta"),
    };
    config.auth = AuthEndpoints {
        device_code: url("/device"),
        token: url("/token"),
        xbox: url("/xbox"),
        xsts: url("/xsts"),
        minecraft: url("/mc"),
    };
    config.tokens = TokenStore::None;
    config.allow_http = true;
    let core = Core::start(config, || {}).unwrap();
    core.send(Command::SaveSettings(Settings::default()));
    core
}

fn wait<T>(core: &Core, mut pick: impl FnMut(Event) -> Option<T>) -> T {
    loop {
        let event = core.wait_event(Duration::from_secs(30)).expect("timed out");
        if let Some(value) = pick(event) {
            return value;
        }
    }
}

fn job(core: &Core) -> Result<usize, String> {
    wait(core, |e| match e {
        Event::JobFinished(r) => Some(r),
        _ => None,
    })
}

fn create(core: &Core, name: &str, loader: Loader) -> String {
    core.send(Command::SaveInstance(Instance {
        name: name.into(),
        version: "1.20.4".into(),
        loader,
        jvm_args: "\"-Dgreeting=hello world\"".into(),
        ..Instance::default()
    }));
    wait(core, |e| match e {
        Event::InstanceSaved(id) => Some(id),
        _ => None,
    })
}

fn sign_in(core: &Core) -> Result<String, String> {
    core.send(Command::SignIn);
    wait(core, |e| match e {
        Event::SignedIn { name, .. } => Some(Ok(name)),
        Event::SignInFailed(e) => Some(Err(e)),
        _ => None,
    })
}

fn play(core: &Core, id: &str) -> (Option<i32>, String) {
    core.send(Command::Play(id.into()));
    job(core).expect("job failed");
    let code = wait(core, |e| match e {
        Event::GameExited(code) => Some(code),
        _ => None,
    });
    let log = core.log();
    let text = log
        .lock()
        .unwrap()
        .lines
        .iter()
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    (code, text)
}

#[test]
fn install_launch_and_repair() {
    let mock = Mock::start();
    publish(&mock);
    mock.fail("/client.jar", &[Fault::Truncate]);
    mock.fail("/lib.jar", &[Fault::Corrupt, Fault::Truncate]);
    let tmp = tempfile::tempdir().unwrap();
    let core = start(&mock, tmp.path());

    core.send(Command::LoadVersions);
    let versions = wait(&core, |e| match e {
        Event::Versions { versions, .. } => Some(versions),
        _ => None,
    });
    let ids: Vec<&str> = versions.iter().map(|v| v.id.as_str()).collect();
    assert!(
        ids.contains(&"1.20.4") && ids.contains(&"1.12.2"),
        "all Minecraft versions must be listed, got {ids:?}"
    );

    let id = create(&core, "Test", Loader::Vanilla);

    // Without a verified account nothing is launched or downloaded.
    core.send(Command::Play(id.clone()));
    assert!(job(&core).unwrap_err().contains("Sign in"));
    assert_eq!(mock.hits("/client.jar"), 0);
    assert_eq!(sign_in(&core).unwrap(), "Steve");

    let (code, log) = play(&core, &id);
    assert_eq!(code, Some(7));
    assert!(
        log.contains("arg --username") && log.contains("arg Steve"),
        "{log}"
    );
    assert!(log.contains("arg -Dgreeting=hello world") && log.contains("arg -Xmx4096M"));
    assert!(
        log.contains("arg -Dsun.net.client.defaultConnectTimeout=5000")
            && log.contains("arg -Dsun.net.client.defaultReadTimeout=15000"),
        "default HTTP timeouts must be applied to avoid startup hangs: {log}"
    );
    assert!(
        log.contains("arg ***") && !log.contains(SECRET),
        "token must be masked"
    );
    assert_eq!(
        mock.hits("/client.jar"),
        2,
        "interrupted download is retried"
    );
    assert_eq!(mock.hits("/lib.jar"), 3, "corrupted download is retried");
    let launcher_log = fs::read_to_string(tmp.path().join("logs/launcher.log")).unwrap();
    assert!(!launcher_log.contains(SECRET));

    // A second launch with everything cached touches no file server.
    let before = mock.total_hits();
    play(&core, &id);
    assert_eq!(mock.total_hits(), before, "no network for installed files");

    // Repair restores damaged and missing files and leaves the world alone.
    let world = tmp
        .path()
        .join("instances")
        .join(&id)
        .join("saves/world.dat");
    fs::create_dir_all(world.parent().unwrap()).unwrap();
    fs::write(&world, "my world").unwrap();
    let hash = sha1_bytes(b"library contents");
    let lib = tmp
        .path()
        .join("store")
        .join(&hash[..2])
        .join(format!("{hash}.jar"));
    fs::write(&lib, "library CONTENTS").unwrap();
    fs::remove_file(tmp.path().join("java/java-runtime-gamma/bin/java")).unwrap();
    core.send(Command::Repair(id.clone()));
    assert_eq!(job(&core), Ok(2));
    assert_eq!(fs::read(&lib).unwrap(), b"library contents");
    assert_eq!(fs::read_to_string(&world).unwrap(), "my world");

    // Fabric merges its profile over the base version.
    let fabric = create(
        &core,
        "Test",
        Loader::Fabric {
            version: "0.15.0".into(),
        },
    );
    assert_ne!(fabric, id);
    let (_, log) = play(&core, &fabric);
    assert!(log.contains("arg net.fabricmc.KnotClient") && log.contains("loader-0.15.0.jar"));

    core.send(Command::DeleteInstance(fabric.clone()));
    wait(&core, |e| {
        matches!(e, Event::Instances(all) if all.len() == 1).then_some(())
    });
    assert!(!tmp.path().join("instances").join(fabric).exists());
}

#[test]
fn launches_legacy_version_with_minecraft_arguments() {
    let mock = Mock::start();
    publish(&mock);
    let tmp = tempfile::tempdir().unwrap();
    let core = start(&mock, tmp.path());

    core.send(Command::LoadVersions);
    let versions = wait(&core, |e| match e {
        Event::Versions { versions, .. } => Some(versions),
        _ => None,
    });
    assert!(versions.iter().any(|v| v.id == "1.12.2"));

    core.send(Command::SaveInstance(Instance {
        name: "Legacy".into(),
        version: "1.12.2".into(),
        ..Instance::default()
    }));
    let id = wait(&core, |e| match e {
        Event::InstanceSaved(id) => Some(id),
        _ => None,
    });
    assert_eq!(sign_in(&core).unwrap(), "Steve");

    let (code, log) = play(&core, &id);
    assert_eq!(code, Some(7));
    assert!(log.contains("arg net.minecraft.client.main.Main"), "{log}");
    assert!(log.contains("arg -Djava.library.path="), "{log}");
    assert!(
        log.contains("arg -cp") && log.contains("arg --username") && log.contains("arg Steve"),
        "{log}"
    );
    assert!(
        log.contains("arg --assetsDir") && log.contains("arg --assetIndex"),
        "{log}"
    );
    assert!(!log.contains("${user_properties}"), "{log}");
    assert!(
        log.contains("commons-lang3-3.3.2.jar"),
        "legacy library without downloads must resolve from the Mojang libraries repository: {log}"
    );

    let copied = tmp
        .path()
        .join("instances")
        .join(&id)
        .join("resources/minecraft/a.ogg");
    assert!(copied.is_file(), "legacy map_to_resources asset missing");
    let natives_extracted = fs::read_dir(tmp.path().join("store/natives"))
        .unwrap()
        .flatten()
        .any(|entry| entry.path().join("liblwjgl.so").is_file());
    assert!(
        natives_extracted,
        "legacy natives classifier must be extracted"
    );
}

#[test]
fn launches_legacy_forge_with_prism_tweakers() {
    let mock = Mock::start();
    publish(&mock);
    let tmp = tempfile::tempdir().unwrap();
    let core = start(&mock, tmp.path());

    core.send(Command::SaveInstance(Instance {
        name: "Legacy Forge".into(),
        version: "1.12.2".into(),
        loader: Loader::Forge {
            version: "14.23.5.2860".into(),
        },
        ..Instance::default()
    }));
    let id = wait(&core, |e| match e {
        Event::InstanceSaved(id) => Some(id),
        _ => None,
    });
    assert_eq!(sign_in(&core).unwrap(), "Steve");

    let (code, log) = play(&core, &id);
    assert_eq!(code, Some(7));
    assert!(
        log.contains("arg net.minecraft.launchwrapper.Launch"),
        "{log}"
    );
    assert!(
        log.contains("arg --tweakClass")
            && log.contains("arg net.minecraftforge.fml.common.launcher.FMLTweaker"),
        "{log}"
    );
    assert!(
        log.contains("arg --username") && log.contains("arg Steve"),
        "{log}"
    );
    assert!(log.contains("launchwrapper-1.12.jar"), "{log}");
    assert!(
        log.contains("arg -Dsun.net.client.defaultConnectTimeout=5000"),
        "default HTTP timeouts must be applied to legacy instances: {log}"
    );
}

#[test]
fn account_without_the_game_cannot_launch() {
    let mock = Mock::start();
    publish(&mock);
    mock.status("/mc/minecraft/profile", 404, "");
    let tmp = tempfile::tempdir().unwrap();
    let core = start(&mock, tmp.path());
    let id = create(&core, "Test", Loader::Vanilla);
    assert!(sign_in(&core).unwrap_err().contains("does not own"));
    core.send(Command::Play(id));
    assert!(job(&core).is_err());
}

#[test]
fn failed_download_reports_and_can_be_retried() {
    let mock = Mock::start();
    publish(&mock);
    mock.status("/client.jar", 500, "");
    let tmp = tempfile::tempdir().unwrap();
    let core = start(&mock, tmp.path());
    let id = create(&core, "Test", Loader::Vanilla);
    core.send(Command::Repair(id.clone()));
    assert!(job(&core).unwrap_err().contains("client.jar"));
    assert_eq!(mock.hits("/client.jar"), 4, "one attempt and three retries");

    mock.put("/client.jar", "client jar contents");
    core.send(Command::Repair(id));
    assert!(job(&core).is_ok());
}

#[test]
fn download_can_be_cancelled() {
    let mock = Mock::start();
    publish(&mock);
    mock.fail("/client.jar", &[Fault::Stall]);
    let tmp = tempfile::tempdir().unwrap();
    let core = start(&mock, tmp.path());
    let id = create(&core, "Test", Loader::Vanilla);
    core.send(Command::Repair(id));
    while mock.hits("/client.jar") == 0 {
        std::thread::sleep(Duration::from_millis(10));
    }
    let asked = std::time::Instant::now();
    core.send(Command::CancelJob);
    assert_eq!(job(&core), Err("Cancelled.".into()));
    assert!(asked.elapsed() < Duration::from_secs(5));
}

#[cfg(feature = "test-launch")]
#[test]
fn test_launch_needs_no_account_and_is_always_the_demo() {
    let mock = Mock::start();
    publish(&mock);
    let tmp = tempfile::tempdir().unwrap();
    let core = start(&mock, tmp.path());
    let id = create(&core, "Test", Loader::Vanilla);
    core.send(Command::PlayDemo {
        instance: id,
        nickname: "Tester_1".into(),
    });
    job(&core).expect("job failed");
    wait(&core, |e| matches!(e, Event::GameExited(_)).then_some(()));
    let log = core.log();
    let lines = log
        .lock()
        .unwrap()
        .lines
        .iter()
        .cloned()
        .collect::<Vec<_>>();
    assert!(lines.contains(&"arg Tester_1".to_owned()));
    assert_eq!(lines.last().unwrap(), "arg --demo");
    assert_eq!(mock.hits("/xbox"), 0);
}
