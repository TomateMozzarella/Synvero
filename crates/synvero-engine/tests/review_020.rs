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
fn n01_undo_preserves_equal_length_user_edit() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.compare_method=CompareMethod::ContentHash;
    fs::write(src.join("a"),b"111").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_copied,1);
    same_time(&dst.join("a"),b"222");
    let _=svc.undo_last_run(ID);
    assert_eq!(fs::read_to_string(dst.join("a")).ok().as_deref(),Some("222"));
}

#[test]
fn n02_undo_binds_resolved_root() {
    let (dir,src,dst,svc,mut j)=fixture();
    let alt=dir.path().join("other");
    fs::create_dir(&alt).unwrap();
    // Only this test reads its unique process-local variable.
    let key="SYNVERO_REVIEW_020_ONLY_N02";
    std::env::set_var(key,&dst);
    j.target.path=format!("%{key}%");
    fs::write(src.join("a"),b"111").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_copied,1);
    fs::write(alt.join("a"),b"222").unwrap();
    fs::File::options().write(true).open(alt.join("a")).unwrap()
        .set_modified(fs::metadata(dst.join("a")).unwrap().modified().unwrap()).unwrap();
    std::env::set_var(key,&alt);
    let _=svc.undo_last_run(ID);
    std::env::remove_var(key);
    assert!(alt.join("a").exists(),"Undo deleted a file outside the original target");
}

#[test]
fn n03_preview_must_cover_existing_extra_deletion() {
    let (dir,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::Mirror;
    let extra=dir.path().join("extra");
    fs::create_dir(&extra).unwrap();
    let mut ep=j.target.clone();
    ep.path=extra.display().to_string();
    j.extra_targets.push(ep);
    for name in ["a","b","c","d","e","f","g","h","i"] {
        for root in [&src,&dst,&extra] { fs::write(root.join(name),b"same").unwrap(); }
    }
    fs::write(src.join("normal"),b"copy").unwrap();
    fs::write(extra.join("j"),b"unique").unwrap();
    svc.upsert_job(j).unwrap();
    let p=svc.preview_job(ID).unwrap();
    assert!(!p.items.is_empty());
    let visible=p.items.iter().any(|i| i.relative_path=="j");
    let _=svc.execute_job_verified(ID,false,&[],Some(&p.fingerprint),None,None);
    assert!(visible || extra.join("j").exists(),"Unlisted file on extra target was deleted");
}

#[test]
fn n04_verify_content_hash_in_preview() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.compare_method=CompareMethod::ContentHash;
    fs::write(src.join("a"),b"111").unwrap();
    fs::write(dst.join("a"),b"222").unwrap();
    svc.upsert_job(j).unwrap();
    let p=svc.preview_job(ID).unwrap();
    assert_eq!(p.summary.files_to_update,1);
    same_time(&dst.join("a"),b"333");
    let _=svc.execute_job_verified(ID,false,&[],Some(&p.fingerprint),None,None);
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"333");
}

#[test]
fn n05_add_only_preserves_file_created_after_scan() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::AddOnly;
    fs::write(src.join("a"),b"from source").unwrap();
    svc.upsert_job(j).unwrap();
    let file=dst.join("a");
    let cb=std::sync::Arc::new(move |ev:synvero_core::SyncProgressEvent| {
        if ev.completed_files==0 { fs::write(&file,b"new user file").unwrap(); }
    });
    let _=svc.execute_job_with_progress(ID,false,None,Some(cb));
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"new user file");
}

#[test]
fn n06_import_missing_jobs_preserves_current_jobs() {
    let (_dir,_src,_dst,svc,j)=fixture();
    svc.upsert_job(j).unwrap();
    let _=svc.import_config_toml("schema_version = 1");
    assert_eq!(svc.list_jobs().unwrap().len(),1);
}

#[test]
fn n07_undo_must_cover_extra_copies() {
    let (dir,src,dst,svc,mut j)=fixture();
    let extra=dir.path().join("extra");
    fs::create_dir(&extra).unwrap();
    let mut ep=j.target.clone();
    ep.path=extra.display().to_string();
    j.extra_targets.push(ep);
    fs::write(src.join("a"),b"one").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_copied,2);
    let n=svc.undo_last_run(ID).unwrap();
    assert!(!dst.join("a").exists() && !extra.join("a").exists(),"Only {n} of two copies undone");
}

#[test]
fn n08_extra_blocked_by_safety_is_not_an_independent_run() {
    let (dir,_src,_dst,svc,mut j)=fixture();
    let extra=dir.path().join("extra");
    fs::create_dir(&extra).unwrap();
    let mut ep=j.target.clone();
    ep.path=extra.display().to_string();
    j.extra_targets.push(ep);
    j.mode=SyncMode::Mirror;
    fs::write(extra.join("a"),b"one").unwrap();
    svc.upsert_job(j).unwrap();
    let _=svc.execute_job(ID,false);
    assert!(extra.join("a").exists());
    assert_eq!(svc.get_statistics().unwrap().total_runs,1);
}

#[test]
fn n09_undo_does_not_restore_over_a_manual_deletion() {
    let (_dir,src,dst,svc,j)=fixture();
    fs::write(src.join("a"),b"updated").unwrap();
    fs::write(dst.join("a"),b"old").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_updated,1);
    fs::remove_file(dst.join("a")).unwrap();
    let _=svc.undo_last_run(ID);
    assert!(!dst.join("a").exists(),"User deletion was reversed without a conflict");
}

#[test]
fn n10_changing_extra_after_initial_verification_requires_new_preview() {
    let (dir,src,dst,svc,mut j)=fixture();
    let extra=dir.path().join("extra");
    fs::create_dir(&extra).unwrap();
    let mut ep=j.target.clone();
    ep.path=extra.display().to_string();
    j.extra_targets.push(ep);
    j.mode=SyncMode::Mirror;
    for name in ["a","b","c","d","e","f","g","h","i"] {
        for root in [&src,&dst,&extra] { fs::write(root.join(name),b"same").unwrap(); }
    }
    fs::write(src.join("normal"),b"copy").unwrap();
    svc.upsert_job(j).unwrap();
    let p=svc.preview_job(ID).unwrap();
    assert!(!p.items.is_empty());
    let file=extra.join("j");
    let cb=std::sync::Arc::new(move |ev:synvero_core::SyncProgressEvent| {
        if ev.completed_files==0 { fs::write(&file,b"late edit").unwrap(); }
    });
    let _=svc.execute_job_verified(ID,false,&[],Some(&p.fingerprint),None,Some(cb));
    assert!(extra.join("j").exists(),"File added after initial verification was deleted");
}


#[test]
fn n11_two_way_does_not_apply_old_baseline_to_new_macro_target() {
    let (dir,src,dst,svc,mut j)=fixture();
    let alt=dir.path().join("other");
    fs::create_dir(&alt).unwrap();
    let key="SYNVERO_REVIEW_020_ONLY_N11";
    std::env::set_var(key,&dst);
    j.mode=SyncMode::TwoWay;
    j.target.path=format!("%{key}%");
    fs::write(src.join("unique"),b"original").unwrap();
    for name in ["a","b","c","d","e","f","g","h","i"] {
        for root in [&src,&dst,&alt] { fs::write(root.join(name),b"same").unwrap(); }
    }
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_copied,1);
    std::env::set_var(key,&alt);
    let _=svc.execute_job(ID,false);
    std::env::remove_var(key);
    assert!(src.join("unique").exists(),"New target caused deletion on source");
}

#[test]
fn n12_rejected_configuration_must_not_create_marker() {
    let (dir,_src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::Restore;
    j.target.require_marker=true;
    let mut ep=j.target.clone();
    ep.path=dir.path().join("extra").display().to_string();
    j.extra_targets.push(ep);
    assert!(svc.upsert_job(j).is_err());
    assert!(!dst.join(synvero_core::TARGET_MARKER_FILENAME).exists(),
        "Rejected job wrote its target marker before validation");
}

#[test]
fn n13_partial_undo_must_not_repeat_completed_deletions() {
    let (_dir,src,dst,svc,j)=fixture();
    fs::write(src.join("done"),b"123").unwrap();
    fs::write(src.join("blocked"),b"123").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_copied,2);
    let time=fs::metadata(dst.join("done")).unwrap().modified().unwrap();
    fs::write(dst.join("blocked"),b"user change").unwrap();
    let _=svc.undo_last_run(ID);
    if !dst.join("done").exists() {
        fs::write(dst.join("done"),b"123").unwrap();
        fs::File::options().write(true).open(dst.join("done")).unwrap().set_modified(time).unwrap();
        let _=svc.undo_last_run(ID);
        assert!(dst.join("done").exists(),"Second undo repeated a previously successful action");
    }
}

#[test]
fn n14_version_restore_preserves_current_version() {
    let (_dir,src,dst,svc,j)=fixture();
    fs::write(src.join("a"),b"updated").unwrap();
    fs::write(dst.join("a"),b"old").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_updated,1);
    let v=svc.list_archived_versions(ID).unwrap().remove(0);
    fs::write(dst.join("a"),b"local unique edit").unwrap();
    let _=svc.restore_archived_version(ID,&v.archived_relative_path,"a");
    let archived=svc.list_archived_versions(ID).unwrap().into_iter()
        .any(|v| fs::read(dst.join(".synvero-versions").join(v.archived_relative_path)).unwrap()==b"local unique edit");
    assert!(archived || fs::read(dst.join("a")).unwrap()==b"local unique edit",
        "Version restore discarded a newer local edit without archiving it");
}

#[test]
fn n15_cancel_before_start_still_works() {
    let (_dir,src,dst,svc,j)=fixture();
    fs::write(src.join("a"),b"test").unwrap();
    svc.upsert_job(j).unwrap();
    let flag=std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let res=svc.execute_job_with_progress(ID,false,Some(flag),None).unwrap();
    assert_eq!(res.run.status,synvero_core::RunStatus::Cancelled);
    assert!(!dst.join("a").exists());
}

#[test]
fn n16_file_endpoint_rejects_marker_requirement() {
    let (_dir,src,dst,svc,mut j)=fixture();
    fs::write(src.join("a"),b"source").unwrap();
    fs::write(dst.join("a"),b"target").unwrap();
    j.source.path=src.join("a").display().to_string();
    j.target.path=dst.join("a").display().to_string();
    j.target.require_marker=true;
    j.target.expected_marker_id=Some("test-id".into());
    if svc.upsert_job(j).is_ok() { assert!(svc.preview_job(ID).is_err()); }
    assert_eq!(fs::read(dst.join("a")).unwrap(),b"target");
}
