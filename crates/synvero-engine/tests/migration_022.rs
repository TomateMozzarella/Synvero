use std::{fs, path::PathBuf};
use synvero_engine::SynveroService;
use synvero_state::AppPaths;
use synvero_core::{JobConfig,SyncMode,CompareMethod};
use tempfile::{TempDir,tempdir};

fn fixture() -> (TempDir,PathBuf,PathBuf,SynveroService,JobConfig) {
        let dir = tempdir().unwrap();
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let paths = AppPaths::from_portable_root(dir.path().join("data"), true).unwrap();
        let svc = SynveroService::from_paths(paths).unwrap();
        let job = JobConfig {
            id: "j-undo".into(),
            name: "Undo Test".into(),
            source: synvero_core::EndpointConfig {
                path: src.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: synvero_core::EndpointConfig {
                path: dst.display().to_string(),
                expected_marker_id: None,
                require_marker: false,
            },
            extra_targets: Vec::new(),
            mode: SyncMode::Update,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: synvero_core::FilterConfig::default(),
            deletion_guard: synvero_core::DeletionGuardConfig::default(),
            deletion_policy: synvero_core::DeletionPolicy::Versioning {
                folder_name: ".synvero-versions".into(),
                max_versions: 5,
                max_age_days: 0,
            },
            transfer: synvero_core::TransferConfig::default(),
            trigger: synvero_core::TriggerConfig::default(),
            conflict_policy: synvero_core::ConflictPolicy::default(),
            hooks: synvero_core::HooksConfig::default(),
            min_free_space_mb: 0,
            detect_renames: true,
            app_exit_process: None,
            trigger_on_resume: false,
            pause_on_battery: false,
            timestamp_tolerance_secs: 2,
            enabled: true,
        };
    (dir,src,dst,svc,job)
}

const ID: &str = "j-undo";
fn same_time(path:&std::path::Path, value:&[u8]) {
    let before=fs::metadata(path).unwrap().modified().unwrap();
    fs::write(path,value).unwrap();
    fs::File::options().write(true).open(path).unwrap().set_modified(before).unwrap();
}

fn migration_root()->PathBuf{
    PathBuf::from(std::env::var_os("SYNVERO_REVIEW_EMPTY_DIR").expect("Use a fresh disposable test directory"))
}
#[test]
#[ignore]
fn setup_with_old_version(){
    let root=migration_root();
    fs::create_dir(&root).unwrap();
    let (_tmp,_,_,_,mut j)=fixture();
    let src=root.join("src");
    let dst=root.join("dst");
    fs::create_dir(&src).unwrap();
    fs::create_dir(&dst).unwrap();
    let svc=SynveroService::from_paths(AppPaths::from_portable_root(root.join("data"),true).unwrap()).unwrap();
    j.source.path=src.display().to_string();
    j.target.path=dst.display().to_string();
    j.mode=SyncMode::TwoWay;
    fs::write(src.join("unique"),b"original").unwrap();
    svc.upsert_job(j.clone()).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_copied,1);
    fs::rename(&dst,root.join("previous")).unwrap();
    fs::create_dir(&dst).unwrap();
    for x in 0..9 {fs::write(src.join(x.to_string()),b"other").unwrap();}
    j.id="legacy-update".into();
    j.mode=SyncMode::Update;
    j.source.path=root.join("up-src").display().to_string();
    j.target.path=root.join("up-dst").display().to_string();
    fs::create_dir(&j.source.path).unwrap();
    fs::create_dir(&j.target.path).unwrap();
    fs::write(root.join("up-src/a"),b"updated").unwrap();
    fs::write(root.join("up-dst/a"),b"old").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job("legacy-update",false).unwrap().run.files_updated,1);
    let v=svc.list_archived_versions("legacy-update").unwrap().remove(0);
    same_time(&root.join("up-dst/.synvero-versions").join(v.archived_relative_path),b"bad");
}
#[test]
#[ignore]
fn w15_real_020_upgrade_preserves_original(){
    let root=migration_root();
    let svc=SynveroService::from_paths(AppPaths::from_portable_root(root.join("data"),true).unwrap()).unwrap();
    for _ in 0..2 {
        svc.execute_job(ID,false).unwrap();
        for folder in ["src","dst"]{
            assert_eq!(fs::read(root.join(folder).join("unique")).unwrap(),b"original");
        }
    }
    assert!(svc.preview_job(ID).unwrap().items.is_empty());
}
#[test]
#[ignore]
fn w16_undo_does_not_trust_damaged_legacy_archive(){
    let root=migration_root();
    let svc=SynveroService::from_paths(AppPaths::from_portable_root(root.join("data"),true).unwrap()).unwrap();
    let r=svc.undo_last_run("legacy-update"); println!("Legacy Undo {r:?}");
    assert_eq!(fs::read_to_string(root.join("up-dst/a")).unwrap(),"updated","{r:?}");
}


