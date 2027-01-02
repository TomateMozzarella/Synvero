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

fn late(which:&str,content:&'static [u8]) -> (TempDir,PathBuf,PathBuf) {
    let (dir,src,dst,svc,mut j)=fixture();
    j.compare_method=CompareMethod::ContentHash;
    j.deletion_policy=synvero_core::DeletionPolicy::Permanent;
    j.transfer.max_retries=0;
    fs::write(src.join("a"),b"source").unwrap();
    fs::write(dst.join("a"),b"first").unwrap();
    svc.upsert_job(j).unwrap();
    let p=svc.preview_job(ID).unwrap();
    assert_eq!(p.summary.files_to_update,1);
    let path=if which=="src" {src.join("a")} else {dst.join("a")};
    let cb=std::sync::Arc::new(move |ev:synvero_core::SyncProgressEvent| {
        if ev.completed_files==0 {
            if content.is_empty(){fs::remove_file(&path).unwrap()} else {same_time(&path,content)}
        }
    });
    let _=svc.execute_job_verified(ID,false,&[],Some(&p.fingerprint),None,Some(cb));
    (dir,src,dst)
}
#[test]
fn w01_update_rechecks_destination() {
    let (_d,_,dst)=late("dst",b"edits");
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"edits");
}
#[test]
fn w02_update_rechecks_source() {
    let (_d,_,dst)=late("src",b"change");
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"first");
}
#[test]
fn w03_update_respects_manual_removal() {
    let (_d,_,dst)=late("dst",b"");
    assert!(!dst.join("a").exists());
}
#[test]
fn w04_changed_size_control() {
    let (_d,_,dst)=late("src",b"x");
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"first");
}
#[test]
fn w05_conflict_rechecks_content() {
    let (_d,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::TwoWay;
    j.compare_method=CompareMethod::ContentHash;
    j.deletion_policy=synvero_core::DeletionPolicy::Permanent;
    fs::write(src.join("a"),b"source").unwrap();
    fs::write(dst.join("a"),b"first").unwrap();
    svc.upsert_job(j).unwrap();
    svc.execute_job(ID,false).unwrap();
    let c=svc.list_conflicts(None).unwrap();
    assert_eq!(c.len(),1);
    same_time(&dst.join("a"),b"edits");
    let r=svc.resolve_conflict(&c[0].id,synvero_core::ConflictResolution::KeepSource);
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"edits","{r:?}");
    assert!(r.is_err());
}
fn arch(limit:u32)->(TempDir,PathBuf,PathBuf,SynveroService,String) {
    let (dir,src,dst,svc,mut j)=fixture();
    j.deletion_policy=synvero_core::DeletionPolicy::Versioning {
        folder_name: ".synvero-versions".into(),max_versions:limit,max_age_days:0
    };
    j.transfer.max_retries=0;
    fs::write(src.join("a"),b"updated").unwrap();
    fs::write(dst.join("a"),b"old").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_updated,1);
    let v=svc.list_archived_versions(ID).unwrap().remove(0);
    std::thread::sleep(std::time::Duration::from_millis(40));
    (dir,src,dst,svc,v.archived_relative_path)
}
#[test]
fn w06_browser_rejects_bad_archive() {
    let (_d,_,dst,svc,v)=arch(5);
    same_time(&dst.join(".synvero-versions").join(&v),b"bad");
    let r=svc.restore_archived_version(ID,&v,"a");
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"updated","{r:?}");
    assert!(r.is_err());
}
#[test]
fn w07_undo_integrity_control() {
    let (_d,_,dst,svc,v)=arch(5);
    same_time(&dst.join(".synvero-versions").join(&v),b"bad");
    assert!(svc.undo_last_run(ID).is_err());
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"updated");
}
#[test]
fn w08_restore_respects_retention_after_success() {
    let (_d,_,dst,svc,v)=arch(1);
    svc.restore_archived_version(ID,&v,"a").unwrap();
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"old");
    let entries=svc.list_archived_versions(ID).unwrap();
    assert_eq!(entries.len(),1);
    assert_eq!(fs::read(dst.join(".synvero-versions").join(&entries[0].archived_relative_path)).unwrap(),b"updated");
}
#[test]
fn w09_failed_update_preserves_previous_history() {
    let (_d,src,dst,svc,v)=arch(1);
    fs::write(src.join("a"),b"next update").unwrap();
    let p=svc.preview_job(ID).unwrap();
    assert_eq!(p.summary.files_to_update,1);
    let cb=std::sync::Arc::new(move |ev:synvero_core::SyncProgressEvent| {
        if ev.completed_files==0 {fs::write(src.join("a"),b"x").unwrap();}
    });
    let _=svc.execute_job_verified(ID,false,&[],Some(&p.fingerprint),None,Some(cb));
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"updated");
    assert_eq!(fs::read_to_string(dst.join(".synvero-versions").join(v)).ok().as_deref(),Some("old"));
}
#[test]
fn w10_two_way_repeat_control() {
    let (_d,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::TwoWay;
    j.compare_method=CompareMethod::ContentHash;
    fs::write(src.join("a"),b"first").unwrap();
    svc.upsert_job(j).unwrap();
    svc.execute_job(ID,false).unwrap();
    same_time(&dst.join("a"),b"edits");
    svc.execute_job(ID,false).unwrap();
    assert_eq!(fs::read(src.join("a")).unwrap(),b"edits");
    assert!(svc.preview_job(ID).unwrap().items.is_empty());
}

#[test]
fn w17_add_only_different_files_are_not_synchronized(){
    let (_d,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::AddOnly;
    j.compare_method=CompareMethod::ContentHash;
    fs::write(src.join("a"),b"first").unwrap();
    fs::write(dst.join("a"),b"other").unwrap();
    svc.upsert_job(j.clone()).unwrap();
    svc.execute_job(ID,false).unwrap();
    assert_eq!(fs::read(dst.join("a")).unwrap(),b"other");
    j.mode=SyncMode::TwoWay;
    svc.upsert_job(j).unwrap();
    svc.execute_job(ID,false).unwrap();
    assert_eq!(fs::read_to_string(src.join("a")).unwrap(),"first");
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"other");
    assert_eq!(svc.list_conflicts(None).unwrap().len(),1);
}
#[test]
fn w18_partial_undo_must_report_skipped_edits(){
    let (_d,src,dst,svc,j)=fixture();
    fs::write(src.join("a"),b"first").unwrap();
    fs::write(src.join("b"),b"other").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_copied,2);
    same_time(&dst.join("a"),b"edits");
    let r=svc.undo_last_run(ID);
    assert_eq!(fs::read(dst.join("a")).unwrap(),b"edits");
    assert!(!dst.join("b").exists());
    assert!(r.is_err(),"Partial result indistinguishable from complete undo: {r:?}");
}
#[test]
fn w19_cancel_after_first_file_then_resume(){
    use std::sync::{Arc,atomic::{AtomicBool,Ordering}};
    let (_d,src,dst,svc,mut j)=fixture();
    j.transfer.concurrency=1;
    for x in 0..4 {fs::write(src.join(x.to_string()),b"first").unwrap();}
    svc.upsert_job(j).unwrap();
    let flag=Arc::new(AtomicBool::new(false));
    let stop=flag.clone();
    let cb=Arc::new(move |ev:synvero_core::SyncProgressEvent| {
        if ev.completed_files==1 {stop.store(true,Ordering::SeqCst);}
    });
    let r=svc.execute_job_verified(ID,false,&[],None,Some(flag.clone()),Some(cb)).unwrap();
    assert!(flag.load(Ordering::SeqCst));
    assert_eq!(r.run.files_copied,1);
    assert_eq!(svc.execute_job(ID,false).unwrap().run.files_copied,3);
    for x in 0..4 { assert_eq!(fs::read(dst.join(x.to_string())).unwrap(),b"first"); }
    assert!(svc.preview_job(ID).unwrap().items.is_empty());
}

#[test]
fn w20_add_only_must_not_license_later_deletion(){
    let (_d,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::AddOnly;
    j.compare_method=CompareMethod::ContentHash;
    j.deletion_policy=synvero_core::DeletionPolicy::Permanent;
    fs::write(src.join("unique"),b"first").unwrap();
    fs::write(dst.join("unique"),b"other").unwrap();
    for x in 0..9 {fs::write(src.join(x.to_string()),b"same").unwrap();}
    svc.upsert_job(j.clone()).unwrap();
    svc.execute_job(ID,false).unwrap();
    assert_eq!(fs::read(dst.join("unique")).unwrap(),b"other");
    fs::remove_file(dst.join("unique")).unwrap();
    j.mode=SyncMode::TwoWay;
    svc.upsert_job(j).unwrap();
    svc.execute_job(ID,false).unwrap();
    assert_eq!(fs::read_to_string(src.join("unique")).ok().as_deref(),Some("first"));
}
