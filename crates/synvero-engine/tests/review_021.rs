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

#[test]
fn v01_restore_only_retained_version() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.deletion_policy=synvero_core::DeletionPolicy::Versioning {
        folder_name: ".synvero-versions".into(),max_versions:1,max_age_days:0
    };
    fs::write(src.join("a"),b"updated").unwrap();
    fs::write(dst.join("a"),b"old").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_updated,1);
    let version=svc.list_archived_versions(ID).unwrap().remove(0);
    std::thread::sleep(std::time::Duration::from_millis(35));
    let res=svc.restore_archived_version(ID,&version.archived_relative_path,"a");
    let archive=svc.list_archived_versions(ID).unwrap();
    let old_safe=fs::read(dst.join("a")).unwrap()==b"old" || archive.iter().any(|e|
        fs::read(dst.join(".synvero-versions").join(&e.archived_relative_path)).unwrap()==b"old");
    assert!(old_safe,"Only retained copy lost during restore: {res:?}");
    assert!(res.is_ok());
    assert_eq!(fs::read(dst.join("a")).unwrap(),b"old");
}

#[test]
fn v02_preview_binds_expanded_target() {
    let (dir,src,dst,svc,mut j)=fixture();
    let other=dir.path().join("elsewhere");
    fs::create_dir(&other).unwrap();
    let key="SYNVERO_TEST_021_V02";
    std::env::set_var(key,&dst);
    j.target.path=format!("%{key}%");
    fs::write(src.join("a"),b"private").unwrap();
    svc.upsert_job(j).unwrap();
    let p=svc.preview_job(ID).unwrap();
    std::env::set_var(key,&other);
    let _=svc.execute_job_verified(ID,false,&[],Some(&p.fingerprint),None,None);
    std::env::remove_var(key);
    assert!(!other.join("a").exists(),"Verified plan wrote into a different directory");
}

#[test]
fn v03_two_way_does_not_replace_new_target_after_scan() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::TwoWay;
    fs::write(src.join("a"),b"source").unwrap();
    svc.upsert_job(j).unwrap();
    let p=svc.preview_job(ID).unwrap();
    let f=dst.join("a");
    let cb=std::sync::Arc::new(move |ev:synvero_core::SyncProgressEvent| {
        if ev.completed_files==0 { fs::write(&f,b"local edit").unwrap(); }
    });
    let _=svc.execute_job_verified(ID,false,&[],Some(&p.fingerprint),None,Some(cb));
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"local edit");
}

#[test]
fn v04_rename_preserves_late_destination() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::Mirror;
    j.compare_method=CompareMethod::ContentHash;
    fs::write(src.join("new"),b"same").unwrap();
    fs::write(dst.join("old"),b"same").unwrap();
    svc.upsert_job(j).unwrap();
    let p=svc.preview_job(ID).unwrap();
    assert_eq!(p.summary.files_to_rename,1);
    let f=dst.join("new");
    let cb=std::sync::Arc::new(move |ev:synvero_core::SyncProgressEvent| {
        if ev.completed_files==0 { fs::write(&f,b"late edit").unwrap(); }
    });
    let _=svc.execute_job_verified(ID,false,&[],Some(&p.fingerprint),None,Some(cb));
    assert_eq!(fs::read_to_string(dst.join("new")).unwrap(),"late edit");
}

#[test]
fn v05_delete_rechecks_content_after_scan() {
    let (_dir,_src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::Mirror;
    j.compare_method=CompareMethod::ContentHash;
    j.deletion_policy=synvero_core::DeletionPolicy::Permanent;
    fs::write(dst.join("a"),b"old").unwrap();
    svc.upsert_job(j).unwrap();
    let p=svc.preview_job(ID).unwrap();
    assert_eq!(p.summary.files_to_delete,1);
    let f=dst.join("a");
    let cb=std::sync::Arc::new(move |ev:synvero_core::SyncProgressEvent| {
        if ev.completed_files==0 { same_time(&f,b"new"); }
    });
    let _=svc.execute_job_verified(ID,true,&[],Some(&p.fingerprint),None,Some(cb));
    assert_eq!(fs::read_to_string(dst.join("a")).ok().as_deref(),Some("new"));
}

#[test]
fn v06_guard_confirmation_for_extra_is_honored_or_rejected_before_primary() {
    let (dir,src,dst,svc,mut j)=fixture();
    let extra=dir.path().join("extra");
    fs::create_dir(&extra).unwrap();
    let mut ep=j.target.clone();
    ep.path=extra.display().to_string();
    j.extra_targets.push(ep);
    j.mode=SyncMode::Mirror;
    fs::write(src.join("a"),b"new").unwrap();
    fs::write(extra.join("obsolete"),b"old").unwrap();
    svc.upsert_job(j).unwrap();
    let p=svc.preview_job(ID).unwrap();
    assert!(p.safety.blocked);
    let r=svc.execute_job_verified(ID,true,&[],Some(&p.fingerprint),None,None);
    assert!(!dst.join("a").exists() || !extra.join("obsolete").exists(),
        "Primary changed but extra stayed blocked: {:?}",r.map(|e|e.run.status));
}

#[test]
fn v07_legacy_baseline_needs_known_identity_before_deletion() {
    let (_dir,src,_dst,svc,mut j)=fixture();
    j.mode=SyncMode::TwoWay;
    for name in ["a","b","c","d","e","f","g","h","i","unique"] {
        fs::write(src.join(name),b"same").unwrap();
    }
    svc.upsert_job(j).unwrap();
    // Simulate an upgraded database with a real baseline and no endpoint-state row.
    let db=synvero_state::StateDb::open(svc.paths().db_file()).unwrap();
    assert!(db.get_job_endpoint_state(ID).unwrap().is_none());
    let ms=fs::metadata(src.join("unique")).unwrap().modified().unwrap()
        .duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    db.upsert_baseline_entry(ID,&synvero_core::BaselineEntry {
        relative_path:"unique".into(),size:4,modified_ms:ms,hash:None,synced_at_ms:ms
    }).unwrap();
    drop(db);
    let _=svc.execute_job(ID,false);
    assert!(src.join("unique").exists(),"Unbound pre-upgrade baseline deleted source");
}

#[test]
fn v08_versioning_preserves_current_content_with_room() {
    let (_dir,src,dst,svc,j)=fixture();
    fs::write(src.join("a"),b"updated").unwrap();
    fs::write(dst.join("a"),b"old").unwrap();
    svc.upsert_job(j).unwrap();
    svc.execute_job(ID,false).unwrap();
    let v=svc.list_archived_versions(ID).unwrap().remove(0);
    std::thread::sleep(std::time::Duration::from_millis(35));
    svc.restore_archived_version(ID,&v.archived_relative_path,"a").unwrap();
    assert_eq!(fs::read(dst.join("a")).unwrap(),b"old");
    assert!(svc.list_archived_versions(ID).unwrap().iter().any(|e|
        fs::read(dst.join(".synvero-versions").join(&e.archived_relative_path)).unwrap()==b"updated"));
}

#[test]
fn v09_changed_source_marker_prevents_undo_on_replacement_medium() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::Restore;
    svc.init_target_marker(&j.source.path,Some("first")).unwrap();
    j.source.expected_marker_id=Some("first".into());
    j.source.require_marker=true;
    fs::write(dst.join("a"),b"same").unwrap();
    svc.upsert_job(j.clone()).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_copied,1);
    svc.init_target_marker(&j.source.path,Some("second")).unwrap();
    j.source.expected_marker_id=Some("second".into());
    svc.upsert_job(j).unwrap();
    let _=svc.undo_last_run(ID);
    assert!(src.join("a").exists(),"Undo ignored change of source marker");
}

#[test]
fn v10_do_not_undo_from_corrupt_archive() {
    let (_dir,src,dst,svc,j)=fixture();
    fs::write(src.join("a"),b"updated").unwrap();
    fs::write(dst.join("a"),b"original").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_updated,1);
    let v=svc.list_archived_versions(ID).unwrap().remove(0);
    fs::write(dst.join(".synvero-versions").join(v.archived_relative_path),b"").unwrap();
    let _=svc.undo_last_run(ID);
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"updated");
}
