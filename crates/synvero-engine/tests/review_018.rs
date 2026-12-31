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

#[test]
fn undo_must_preserve_recreated_file() {
    let (_dir,_src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::Mirror;
    let f=dst.join("a");
    fs::write(&f,b"original").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job("j-undo",true).unwrap().run.files_deleted,1);
    fs::write(&f,b"new user file").unwrap();
    let _=svc.undo_last_run("j-undo");
    assert_eq!(fs::read_to_string(f).unwrap(),"new user file");
}

#[test]
fn undo_must_not_apply_to_reconfigured_target() {
    let (dir,src,dst,svc,mut j)=fixture();
    fs::write(src.join("a"),b"111").unwrap();
    svc.upsert_job(j.clone()).unwrap();
    assert_eq!(svc.execute_job("j-undo",false).unwrap().run.files_copied,1);
    let other=dir.path().join("other");
    fs::create_dir(&other).unwrap();
    let unrelated=other.join("a");
    fs::write(&unrelated,b"222").unwrap();
    fs::File::options().write(true).open(&unrelated).unwrap()
        .set_modified(fs::metadata(dst.join("a")).unwrap().modified().unwrap()).unwrap();
    j.target.path=other.display().to_string();
    svc.upsert_job(j).unwrap();
    let _=svc.undo_last_run("j-undo");
    assert!(unrelated.exists(),"Undo deleted a file on a different target");
}

#[test]
fn verified_preview_must_cover_extra_targets() {
    let (dir,_src,_dst,svc,mut j)=fixture();
    j.mode=SyncMode::Mirror;
    let extra=dir.path().join("extra");
    fs::create_dir(&extra).unwrap();
    let mut ep=j.target.clone();
    ep.path=extra.display().to_string();
    j.extra_targets.push(ep);
    for name in ["a","b","c","d","e","f","g","h","i"] {
        for root in [&_src,&_dst,&extra] { fs::write(root.join(name),b"same").unwrap(); }
    }
    svc.upsert_job(j).unwrap();
    let plan=svc.preview_job("j-undo").unwrap();
    assert!(plan.items.is_empty());
    fs::write(extra.join("j"),b"new").unwrap();
    let _=svc.execute_job_verified("j-undo",false,&[],Some(&plan.fingerprint),None,None);
    assert!(extra.join("j").exists(),"Unpreviewed deletion");
}

#[test]
fn unknown_toml_must_preserve_jobs() {
    let (_dir,_src,_dst,svc,j)=fixture();
    svc.upsert_job(j).unwrap();
    let _=svc.import_config_toml("unrelated = 123");
    assert_eq!(svc.list_jobs().unwrap().len(),1);
}

#[test]
fn statistics_must_not_count_an_extra_target_twice() {
    let (dir,src,_dst,svc,mut j)=fixture();
    let extra=dir.path().join("extra");
    fs::create_dir(&extra).unwrap();
    let mut ep=j.target.clone();
    ep.path=extra.display().to_string();
    j.extra_targets.push(ep);
    fs::write(src.join("a"),b"one").unwrap();
    svc.upsert_job(j).unwrap();
    let run=svc.execute_job("j-undo",false).unwrap().run;
    assert_eq!(run.files_copied,2);
    assert_eq!(svc.get_statistics().unwrap().total_files_copied,2);
}

#[test]
fn small_folder_guard_must_respect_percent() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::Mirror;
    j.deletion_guard.enabled=true;
    j.deletion_guard.max_delete_percent=20;
    fs::write(src.join("a"),b"same").unwrap();
    for name in ["a","b","c","d"] { fs::write(dst.join(name),b"same").unwrap(); }
    svc.upsert_job(j).unwrap();
    let plan=svc.preview_job("j-undo").unwrap();
    assert_eq!(plan.safety.delete_count,3);
    assert!(plan.safety.blocked,"75% exceeds the 20% limit");
}


#[test]
fn undo_two_way_must_not_delete_original_on_next_run() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::TwoWay;
    fs::write(src.join("a"),b"original").unwrap();
    for name in ["b","c","d","e","f","g","h","i","k"] {
        for root in [&src,&dst] { fs::write(root.join(name),b"same").unwrap(); }
    }
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job("j-undo",false).unwrap().run.files_copied,1);
    assert_eq!(svc.undo_last_run("j-undo").unwrap(),1);
    svc.execute_job("j-undo",false).unwrap();
    assert!(src.join("a").exists(),"Next TwoWay run deleted the original");
}

#[test]
fn preview_must_bind_target_identity() {
    let (dir,src,_dst,svc,mut j)=fixture();
    fs::write(src.join("a"),b"test").unwrap();
    svc.upsert_job(j.clone()).unwrap();
    let plan=svc.preview_job("j-undo").unwrap();
    let other=dir.path().join("other");
    fs::create_dir(&other).unwrap();
    j.target.path=other.display().to_string();
    svc.upsert_job(j).unwrap();
    let _=svc.execute_job_verified("j-undo",false,&[],Some(&plan.fingerprint),None,None);
    assert!(!other.join("a").exists(),"Old preview accepted for another target");
}

#[test]
fn invalid_fanout_must_fail_before_restore() {
    let (dir,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::Restore;
    let extra=dir.path().join("extra");
    fs::create_dir(&extra).unwrap();
    let mut ep=j.target.clone();
    ep.path=extra.display().to_string();
    j.extra_targets.push(ep);
    fs::write(dst.join("a"),b"unexpected").unwrap();
    if svc.upsert_job(j).is_ok() { let _=svc.execute_job("j-undo",false); }
    assert!(!src.join("a").exists(),"Invalid fan-out changed primary data before error");
}

#[test]
fn missing_marker_must_block_version_browser_restore() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.target.require_marker=true;
    fs::write(src.join("a"),b"updated").unwrap();
    fs::write(dst.join("a"),b"old").unwrap();
    svc.upsert_job(j).unwrap();
    assert_eq!(svc.execute_job("j-undo",false).unwrap().run.files_updated,1);
    let version=svc.list_archived_versions("j-undo").unwrap().remove(0);
    fs::remove_file(dst.join(synvero_core::TARGET_MARKER_FILENAME)).unwrap();
    let _=svc.restore_archived_version("j-undo",&version.archived_relative_path,"a");
    assert_eq!(fs::read_to_string(dst.join("a")).unwrap(),"updated");
}

#[test]
fn filtered_path_must_keep_baseline() {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.mode=SyncMode::TwoWay;
    fs::write(src.join("a"),b"original").unwrap();
    svc.upsert_job(j.clone()).unwrap();
    assert_eq!(svc.execute_job("j-undo",false).unwrap().run.files_copied,1);
    j.filters.exclude_globs=vec!["a".into()];
    svc.upsert_job(j.clone()).unwrap();
    svc.execute_job("j-undo",false).unwrap();
    fs::remove_file(dst.join("a")).unwrap();
    j.filters.exclude_globs.clear();
    svc.upsert_job(j).unwrap();
    let plan=svc.preview_job("j-undo").unwrap();
    assert_eq!(plan.summary.files_to_delete,1,"Lost history causes resurrection instead of guarded deletion");
}

fn smoke(mode: SyncMode) {
    let (_dir,src,dst,svc,mut j)=fixture();
    j.mode=mode;
    let (from,to)=if mode==SyncMode::Restore { (dst,src) } else { (src,dst) };
    fs::create_dir(from.join("Unterordner")).unwrap();
    let name="Unterordner/Grüße 01.txt";
    fs::write(from.join(name),b"content").unwrap();
    svc.upsert_job(j).unwrap();
    let plan=svc.preview_job("j-undo").unwrap();
    assert_eq!(plan.items.len(),1);
    let res=svc.execute_job_verified("j-undo",false,&[],Some(&plan.fingerprint),None,None).unwrap();
    assert_eq!(res.run.status,synvero_core::RunStatus::Succeeded);
    assert_eq!(fs::read(to.join(name)).unwrap(),b"content");
    assert!(svc.preview_job("j-undo").unwrap().items.is_empty());
    assert_eq!(svc.execute_job("j-undo",false).unwrap().run.bytes_transferred,0);
}
#[test] fn smoke_update(){ smoke(SyncMode::Update); }
#[test] fn smoke_add_only(){ smoke(SyncMode::AddOnly); }
#[test] fn smoke_mirror(){ smoke(SyncMode::Mirror); }
#[test] fn smoke_restore(){ smoke(SyncMode::Restore); }
#[test] fn smoke_two_way(){ smoke(SyncMode::TwoWay); }
#[test] fn smoke_custom(){ smoke(SyncMode::Custom); }
