use std::time::{Duration, Instant};
use stl_core::*;
use stl_meta::Platform;
fn test_core(dir: &std::path::Path) -> Core { Core::start(Config { data_dir: dir.to_path_buf(), endpoints: Endpoints::default(), auth: AuthEndpoints::default(), tokens: TokenStore::None, platform: Platform::current(), allow_http: false }, || {}).expect("start") }
fn wait<F: FnMut(&Event)->bool>(core:&Core, timeout:Duration, mut f:F)->Event { let d=Instant::now()+timeout; loop { let r=d.saturating_duration_since(Instant::now()); assert!(!r.is_zero()); if let Some(e)=core.wait_event(r.min(Duration::from_millis(250))) { if f(&e) { return e; } } } }
#[test]
#[ignore]
fn repro() {
 let tmp=tempfile::tempdir().unwrap(); let core=test_core(tmp.path());
 core.send(Command::SaveInstance(Instance{name:"h".into(),version:"26.4.1".into(),loader:Loader::Horizon,..Default::default()}));
 let id=match wait(&core,Duration::from_secs(10),|e| matches!(e,Event::InstanceSaved(_))){ Event::InstanceSaved(id)=>id,_=>unreachable!()};
 core.send(Command::InstallCatalogAuto{request_id:1,instance:id.clone(),request:CatalogAutoInstallRequest{provider:CatalogProvider::Horizon,project_id:"zoom".into(),project_title:"Zoom".into(),kind:"mods".into(),icon_url:None}});
 match wait(&core,Duration::from_secs(120),|e| matches!(e,Event::CatalogInstallFinished{request_id,..} if *request_id==1)){ Event::CatalogInstallFinished{result,..}=>assert_eq!(result,Ok(())),_=>unreachable!()}
 println!("files on disk: {:?}", std::fs::read_dir(core.instance_folder(&id).join("horizon-mods")).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>());
 core.send(Command::RefreshInstanceFiles(id.clone()));
 let files = match wait(&core,Duration::from_secs(10),|e| matches!(e,Event::InstanceFiles{..})){ Event::InstanceFiles{files,..}=>files,_=>unreachable!()};
 println!("listed: {:?}", files.iter().map(|f| (&f.name,&f.filename,&f.author,&f.provider,&f.project_id)).collect::<Vec<_>>());
 let deadline=Instant::now()+Duration::from_secs(25);
 loop {
  if Instant::now()>deadline { break; }
  if let Some(e)=core.wait_event(Duration::from_millis(500)) {
    match e {
      Event::InstanceFileIconUpdated{filename,icon_path,..}=>println!("ICON {filename} -> {}",icon_path.display()),
      Event::InstanceFileHashUpdated{filename,..}=>println!("HASH {filename}"),
      Event::InstanceFileMetadataUpdated{filename,..}=>println!("META {filename}"),
      Event::Error(e)=>println!("ERROR {e}"),
      _=>{}
    }
  }
 }
}
