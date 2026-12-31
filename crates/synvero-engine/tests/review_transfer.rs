#![allow(dead_code)]
use synvero_engine::{delta, throttle};
include!("../src/executor.rs");

#[test]
fn review_018_cancellation_must_stop_reading() {
    struct Bounded<R>(R, usize);
    impl<R: Read> Read for Bounded<R> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.1 += 1;
            if self.1 >= 10 { return Err(std::io::Error::other("test retry limit")); }
            self.0.read(buf)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let dst = synvero_storage::LocalEndpoint::new(dir.path());
    let reader = CancellableReader {
        inner: std::io::Cursor::new(b"test"),
        cancel_flag: Some(Arc::new(AtomicBool::new(true))),
    };
    let mut bounded = Bounded(reader, 0);
    assert!(dst.write_atomic("a", &mut bounded, 5000).is_err());
    assert_eq!(bounded.1, 1, "Cancellation was retried until the test limit");
}

#[test]
fn review_018_size_check_must_precede_publication() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    let dst = dir.path().join("dst");
    std::fs::create_dir(&src).unwrap();
    std::fs::create_dir(&dst).unwrap();
    std::fs::write(src.join("a"),b"short").unwrap();
    std::fs::write(dst.join("a"),b"intact").unwrap();
    let mut job = test_job(synvero_core::SyncMode::Update, false);
    job.deletion_policy = synvero_core::DeletionPolicy::Permanent;
    let result = transfer_file_with_options(
        &synvero_storage::LocalEndpoint::new(src),
        &synvero_storage::LocalEndpoint::new(&dst),
        "a",true,Some(500),&job,None,None,
    );
    assert!(result.is_err());
    assert_eq!(std::fs::read_to_string(dst.join("a")).unwrap(),"intact");
}

use synvero_core::{EndpointConfig,FilterConfig,DeletionGuardConfig,SyncMode};
    fn test_job(mode: SyncMode, require_marker: bool) -> JobConfig {
        JobConfig {
            id: "job-test".into(),
            name: "Test Job".into(),
            source: EndpointConfig {
                path: "/src".into(),
                expected_marker_id: None,
                require_marker: false,
            },
            target: EndpointConfig {
                path: "/dst".into(),
                expected_marker_id: require_marker.then(|| "nas-expected".into()),
                require_marker,
            },
            extra_targets: Vec::new(),
            mode,
            custom_rules: None,
            compare_method: CompareMethod::SizeAndTime,
            symlink_policy: synvero_core::SymlinkPolicy::Ignore,
            preserve_permissions: false,
            filters: FilterConfig::default(),
            deletion_guard: DeletionGuardConfig::default(),
            deletion_policy: DeletionPolicy::default(),
            transfer: TransferConfig::default(),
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
        }
    }
