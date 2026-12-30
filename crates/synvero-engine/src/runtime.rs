use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chrono::Utc;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use synvero_core::{
    is_internal_artifact, JobConfig, RuntimeJobPhase, RuntimeJobSnapshot, TriggerConfig,
};

use crate::executor::EngineError;
use crate::notifications::{dispatch_notification, NotificationEventKind};
use crate::service::SynveroService;

const RECONNECT_BACKOFF_SECS: [u32; 4] = [5, 15, 30, 60];

/// Returns the stepped reconnect delay in seconds: `5 → 15 → 30 → 60 → 60...`.
pub fn backoff_for_attempt(attempt: u32) -> u32 {
    let idx = (attempt as usize).min(RECONNECT_BACKOFF_SECS.len() - 1);
    RECONNECT_BACKOFF_SECS[idx]
}

struct WorkerHandle {
    config: JobConfig,
    stop: Arc<AtomicBool>,
    join: JoinHandle<()>,
}

/// Manages background real-time watchers, interval schedules, and automatic NAS/USB
/// reconnect state machines without ever silently disabling a job.
pub struct RuntimeManager {
    service: Arc<SynveroService>,
    states: Arc<Mutex<HashMap<String, RuntimeJobSnapshot>>>,
    workers: Mutex<HashMap<String, WorkerHandle>>,
    global_paused: Arc<AtomicBool>,
}

impl RuntimeManager {
    pub fn new(service: Arc<SynveroService>) -> Self {
        Self {
            service,
            states: Arc::new(Mutex::new(HashMap::new())),
            workers: Mutex::new(HashMap::new()),
            global_paused: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_paused(&self) -> bool {
        self.global_paused.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.global_paused.store(paused, Ordering::Relaxed);
        let mut states = self.states.lock().unwrap();
        for snap in states.values_mut() {
            if paused && !matches!(snap.phase, RuntimeJobPhase::ManualOnly) {
                snap.phase = RuntimeJobPhase::Paused;
            }
        }
        tracing::info!(paused, "Background sync runtime pause state changed");
    }

    pub fn snapshot_for(&self, job_id: &str, trigger: &TriggerConfig) -> RuntimeJobSnapshot {
        if let Some(existing) = self.states.lock().unwrap().get(job_id) {
            return existing.clone();
        }
        let phase = match trigger {
            TriggerConfig::Manual => RuntimeJobPhase::ManualOnly,
            _ if self.is_paused() => RuntimeJobPhase::Paused,
            _ => RuntimeJobPhase::Watching,
        };
        RuntimeJobSnapshot {
            job_id: job_id.to_string(),
            phase,
            last_event_ms: None,
        }
    }

    pub fn all_snapshots(&self) -> Vec<RuntimeJobSnapshot> {
        self.states.lock().unwrap().values().cloned().collect()
    }

    /// Incrementally reconciles background workers with current config (P2-04):
    /// only stops/restarts workers whose job was removed, disabled, or modified, leaving
    /// unchanged interval/schedule/realtime jobs running with their existing timers intact.
    pub fn reload_jobs(&self) {
        let jobs = match self.service.list_jobs() {
            Ok(j) => j,
            Err(err) => {
                tracing::error!(error = %err, "Failed to load jobs for RuntimeManager");
                return;
            }
        };

        let mut desired_active: HashMap<String, JobConfig> = HashMap::new();
        let mut states = self.states.lock().unwrap();
        let desired_ids: std::collections::HashSet<&str> =
            jobs.iter().map(|j| j.id.as_str()).collect();
        states.retain(|id, _| desired_ids.contains(id.as_str()));

        for job in &jobs {
            let has_app_exit = job
                .app_exit_process
                .as_deref()
                .is_some_and(|p| !p.trim().is_empty());
            let should_run =
                job.enabled && (!matches!(job.trigger, TriggerConfig::Manual) || has_app_exit);
            if should_run {
                desired_active.insert(job.id.clone(), job.clone());
            }

            let default_phase = if !should_run {
                RuntimeJobPhase::ManualOnly
            } else if self.is_paused() {
                RuntimeJobPhase::Paused
            } else {
                RuntimeJobPhase::Watching
            };
            states
                .entry(job.id.clone())
                .and_modify(|snap| {
                    if !should_run {
                        snap.phase = RuntimeJobPhase::ManualOnly;
                    }
                })
                .or_insert_with(|| RuntimeJobSnapshot {
                    job_id: job.id.clone(),
                    phase: default_phase,
                    last_event_ms: None,
                });
        }
        drop(states);

        let mut to_join: Vec<WorkerHandle> = Vec::new();
        {
            let mut workers = self.workers.lock().unwrap();
            let existing_ids: Vec<String> = workers.keys().cloned().collect();
            for id in existing_ids {
                let keep = desired_active
                    .get(&id)
                    .is_some_and(|desired| workers.get(&id).is_some_and(|w| w.config == *desired));
                if !keep {
                    if let Some(handle) = workers.remove(&id) {
                        handle.stop.store(true, Ordering::Relaxed);
                        to_join.push(handle);
                    }
                }
            }

            for (id, job) in desired_active {
                if workers.contains_key(&id) {
                    continue;
                }
                let stop = Arc::new(AtomicBool::new(false));
                let stop_clone = Arc::clone(&stop);
                let service = Arc::clone(&self.service);
                let states_ref = Arc::clone(&self.states);
                let paused_ref = Arc::clone(&self.global_paused);
                let config_snapshot = job.clone();

                let join = thread::spawn(move || {
                    run_job_loop(job, service, states_ref, paused_ref, stop_clone);
                });
                workers.insert(
                    id,
                    WorkerHandle {
                        config: config_snapshot,
                        stop,
                        join,
                    },
                );
            }
        }

        for handle in to_join {
            let _ = handle.join.join();
        }
    }

    pub fn stop_all(&self) {
        let handles: Vec<WorkerHandle> = {
            let mut workers = self.workers.lock().unwrap();
            for h in workers.values() {
                h.stop.store(true, Ordering::Relaxed);
            }
            workers.drain().map(|(_, h)| h).collect()
        };
        for h in handles {
            let _ = h.join.join();
        }
    }
}

impl Drop for RuntimeManager {
    fn drop(&mut self) {
        self.stop_all();
    }
}

#[cfg(windows)]
fn is_on_battery() -> bool {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
    }
    let mut status = SystemPowerStatus {
        ac_line_status: 255,
        battery_flag: 0,
        battery_life_percent: 255,
        system_status_flag: 0,
        battery_life_time: u32::MAX,
        battery_full_life_time: u32::MAX,
    };
    // SAFETY: valid stack pointer to SystemPowerStatus.
    let ok = unsafe { GetSystemPowerStatus(&mut status) };
    ok != 0 && status.ac_line_status == 0
}

#[cfg(not(windows))]
fn is_on_battery() -> bool {
    if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
        for entry in entries.flatten() {
            let p = entry.path();
            if std::fs::read_to_string(p.join("type"))
                .map(|s| s.trim() == "Mains")
                .unwrap_or(false)
            {
                if let Ok(online) = std::fs::read_to_string(p.join("online")) {
                    return online.trim() == "0";
                }
            }
        }
    }
    false
}

#[cfg(windows)]
fn logical_drives_mask() -> u32 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
    }
    // SAFETY: Win32 GetLogicalDrives takes no arguments.
    unsafe { GetLogicalDrives() }
}

#[cfg(not(windows))]
fn logical_drives_mask() -> u32 {
    0
}

fn is_process_running(process_name: &str) -> bool {
    let trimmed = process_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let filter = format!("IMAGENAME eq {trimmed}");
        std::process::Command::new("tasklist")
            .args(["/FI", &filter, "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| {
                let text = String::from_utf8_lossy(&o.stdout);
                text.to_ascii_lowercase()
                    .contains(&trimmed.to_ascii_lowercase())
            })
            .unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("pgrep")
            .args(["-ix", trimmed])
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }
}

fn update_phase(
    states: &Arc<Mutex<HashMap<String, RuntimeJobSnapshot>>>,
    job_id: &str,
    phase: RuntimeJobPhase,
) {
    let mut map = states.lock().unwrap();
    map.insert(
        job_id.to_string(),
        RuntimeJobSnapshot {
            job_id: job_id.to_string(),
            phase,
            last_event_ms: Some(Utc::now().timestamp_millis()),
        },
    );
}

fn run_job_loop(
    job: JobConfig,
    service: Arc<SynveroService>,
    states: Arc<Mutex<HashMap<String, RuntimeJobSnapshot>>>,
    global_paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let (tx, rx) = mpsc::channel::<()>();
    let is_realtime = matches!(job.trigger, TriggerConfig::Realtime { .. });
    let watch_target = is_realtime
        && matches!(
            job.mode,
            synvero_core::SyncMode::TwoWay | synvero_core::SyncMode::Restore
        );

    let mut source_watcher = if is_realtime {
        start_local_watcher(&job.source.path, tx.clone())
    } else {
        None
    };
    let mut target_watcher = if watch_target {
        start_local_watcher(&job.target.path, tx.clone())
    } else {
        None
    };
    let mut last_watcher_retry = Instant::now();

    let debounce = match job.trigger {
        TriggerConfig::Realtime { debounce_secs, .. } => {
            Duration::from_secs(u64::from(debounce_secs.max(1)))
        }
        _ => Duration::from_secs(1),
    };

    let configured_periodic_interval = match job.trigger {
        TriggerConfig::Realtime {
            fallback_scan_minutes,
            ..
        } if fallback_scan_minutes > 0 => {
            Some(Duration::from_secs(u64::from(fallback_scan_minutes) * 60))
        }
        TriggerConfig::Interval { every_minutes } => {
            Some(Duration::from_secs(u64::from(every_minutes.max(1)) * 60))
        }
        _ => None,
    };

    // P2-02: Store timezone-aware absolute UTC deadline instead of truncated monotonic seconds.
    let mut next_scheduled_utc: Option<chrono::DateTime<Utc>> = match &job.trigger {
        TriggerConfig::Schedule {
            hour,
            minute,
            days_of_week,
            days_of_month,
        } => synvero_core::next_scheduled_utc(
            chrono::Local::now(),
            *hour,
            *minute,
            days_of_week,
            days_of_month,
        ),
        _ => None,
    };

    // Perform an initial catch-up check shortly after startup (except for calendar schedules / pure app-exit).
    let mut pending_sync = !matches!(
        job.trigger,
        TriggerConfig::Schedule { .. } | TriggerConfig::Manual
    );
    let mut last_fs_change: Option<Instant> = None;
    let mut last_periodic_run = Instant::now();
    let mut last_wall = std::time::SystemTime::now();
    let mut last_mono = Instant::now();
    let mut last_drives_mask = logical_drives_mask();
    let mut last_proc_check = Instant::now();
    let mut watched_proc_was_running = job
        .app_exit_process
        .as_deref()
        .is_some_and(is_process_running);
    let mut reconnect_attempt: u32 = 0;
    let mut next_retry_at: Option<Instant> = None;
    let mut wol_sent_for_offline = false;

    while !stop.load(Ordering::Relaxed) {
        // P1-19: If a realtime watcher failed to attach (e.g. directory missing at startup),
        // retry attaching every 30s and keep polling active so no changes are silently missed.
        if is_realtime
            && (source_watcher.is_none() || (watch_target && target_watcher.is_none()))
            && last_watcher_retry.elapsed() >= Duration::from_secs(30)
        {
            last_watcher_retry = Instant::now();
            if source_watcher.is_none() {
                if let Some(w) = start_local_watcher(&job.source.path, tx.clone()) {
                    tracing::info!(job_id = %job.id, "Re-attached realtime source watcher");
                    source_watcher = Some(w);
                    pending_sync = true;
                }
            }
            if watch_target && target_watcher.is_none() {
                if let Some(w) = start_local_watcher(&job.target.path, tx.clone()) {
                    tracing::info!(job_id = %job.id, "Re-attached realtime target watcher");
                    target_watcher = Some(w);
                    pending_sync = true;
                }
            }
        }

        // Detect standby/sleep resume via wall-clock jump vs monotonic clock.
        if job.trigger_on_resume {
            let now_wall = std::time::SystemTime::now();
            let now_mono = Instant::now();
            let wall_delta = now_wall
                .duration_since(last_wall)
                .unwrap_or(Duration::ZERO);
            let mono_delta = now_mono.duration_since(last_mono);
            if wall_delta > mono_delta + Duration::from_secs(30) {
                tracing::info!(job_id = %job.id, "Standby resume detected; triggering catch-up sync");
                pending_sync = true;
                next_retry_at = None;
            }
            last_wall = now_wall;
            last_mono = now_mono;
        }

        // Fast USB / removable drive arrival detection (< 1s wake-up on Windows).
        let current_drives = logical_drives_mask();
        if current_drives != last_drives_mask {
            let added = current_drives & !last_drives_mask;
            last_drives_mask = current_drives;
            if added != 0 && next_retry_at.is_some() {
                tracing::info!(job_id = %job.id, "New drive detected; probing target immediately");
                next_retry_at = Some(Instant::now());
            }
        }

        // App-exit trigger (e.g. sync immediately after KeePass / Thunderbird closes).
        if let Some(ref proc_name) = job.app_exit_process {
            if !proc_name.trim().is_empty() && last_proc_check.elapsed() >= Duration::from_secs(5) {
                last_proc_check = Instant::now();
                let running_now = is_process_running(proc_name);
                if watched_proc_was_running && !running_now {
                    tracing::info!(job_id = %job.id, process = %proc_name, "Watched process exited; triggering sync");
                    pending_sync = true;
                    next_retry_at = None;
                }
                watched_proc_was_running = running_now;
            }
        }

        // Drain any file watcher events.
        while rx.try_recv().is_ok() {
            pending_sync = true;
            last_fs_change = Some(Instant::now());
        }

        if global_paused.load(Ordering::Relaxed) || (job.pause_on_battery && is_on_battery()) {
            update_phase(&states, &job.id, RuntimeJobPhase::Paused);
            thread::sleep(Duration::from_millis(500));
            continue;
        }

        // P1-19: When any required realtime watcher is unavailable, fall back to a 30s poll.
        let watcher_degraded =
            is_realtime && (source_watcher.is_none() || (watch_target && target_watcher.is_none()));
        let effective_periodic = match (configured_periodic_interval, watcher_degraded) {
            (Some(d), true) => Some(d.min(Duration::from_secs(30))),
            (None, true) => Some(Duration::from_secs(30)),
            (other, false) => other,
        };
        if let Some(interval) = effective_periodic {
            if last_periodic_run.elapsed() >= interval {
                pending_sync = true;
                last_periodic_run = Instant::now();
            }
        }

        // P2-02: Verify absolute UTC deadline before firing and advance strictly past Utc::now().
        if let TriggerConfig::Schedule {
            hour,
            minute,
            days_of_week,
            days_of_month,
        } = &job.trigger
        {
            let now_utc = Utc::now();
            if next_scheduled_utc.is_some_and(|t| now_utc >= t) {
                pending_sync = true;
                next_scheduled_utc = synvero_core::next_scheduled_utc(
                    chrono::Local::now(),
                    *hour,
                    *minute,
                    days_of_week,
                    days_of_month,
                );
            }
        }

        let retry_due = next_retry_at.is_some_and(|t| Instant::now() >= t);
        let debounce_elapsed = last_fs_change
            .map(|t| t.elapsed() >= debounce)
            .unwrap_or(true);

        if (pending_sync && debounce_elapsed && next_retry_at.is_none()) || retry_due {
            let probe_side = |ep_cfg: &synvero_core::EndpointConfig| match crate::open_endpoint_resolved(
                &ep_cfg.path,
                job.symlink_policy,
            ) {
                Ok(ep) => ep.probe(ep_cfg.expected_marker_id.as_deref(), ep_cfg.require_marker),
                Err(e) => synvero_core::ProbeStatus::TargetUnavailable {
                    reason: e.to_string(),
                },
            };

            let src_probe = probe_side(&job.source);
            let mut dst_probe = probe_side(&job.target);

            // P1-20: Unified Wake-on-LAN before entering reconnect backoff so sleeping NAS
            // targets are woken in background realtime/interval/schedule runs too.
            if src_probe.is_ready() && !dst_probe.is_ready() && !wol_sent_for_offline {
                if let Some(mac) = job
                    .hooks
                    .wol_mac
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                {
                    wol_sent_for_offline = true;
                    tracing::info!(job_id = %job.id, mac = %mac, "Sending Wake-on-LAN before reconnect backoff");
                    if let Err(err) = crate::hooks::send_wol(mac) {
                        tracing::warn!(job_id = %job.id, error = %err, "Wake-on-LAN packet failed");
                    } else if job.hooks.wol_wait_secs > 0 {
                        let wait_until = Instant::now()
                            + Duration::from_secs(u64::from(job.hooks.wol_wait_secs.min(120)));
                        while Instant::now() < wait_until && !stop.load(Ordering::Relaxed) {
                            thread::sleep(Duration::from_millis(250));
                        }
                        if !stop.load(Ordering::Relaxed) {
                            dst_probe = probe_side(&job.target);
                        }
                    }
                }
            }

            if !src_probe.is_ready() || !dst_probe.is_ready() {
                let reason = format!(
                    "source={src_probe:?}, target={dst_probe:?}"
                );
                let delay_secs = backoff_for_attempt(reconnect_attempt);
                if reconnect_attempt == 0 {
                    tracing::warn!(job_id = %job.id, job = %job.name, %reason, "Target unavailable, entering automatic reconnect loop");
                    if let Ok(prefs) = service.get_preferences() {
                        dispatch_notification(
                            &prefs,
                            NotificationEventKind::TargetOffline,
                            &format!("Synvero: {} waiting for target", job.name),
                            &format!("Target unavailable. Retrying automatically in {delay_secs}s."),
                        );
                    }
                }
                reconnect_attempt = reconnect_attempt.saturating_add(1);
                next_retry_at = Some(Instant::now() + Duration::from_secs(u64::from(delay_secs)));
                update_phase(
                    &states,
                    &job.id,
                    RuntimeJobPhase::WaitingForTarget {
                        retry_in_secs: delay_secs,
                        attempt: reconnect_attempt,
                        reason,
                    },
                );
            } else {
                // Target is reachable! Run catch-up sync.
                let was_offline = reconnect_attempt > 0;
                reconnect_attempt = 0;
                next_retry_at = None;
                wol_sent_for_offline = false;
                pending_sync = false;
                last_fs_change = None;
                last_periodic_run = Instant::now();

                if was_offline {
                    if let Ok(prefs) = service.get_preferences() {
                        dispatch_notification(
                            &prefs,
                            NotificationEventKind::TargetReconnected,
                            &format!("Synvero: {} target reconnected", job.name),
                            "Target is back online. Starting catch-up synchronization.",
                        );
                    }
                }

                update_phase(&states, &job.id, RuntimeJobPhase::Syncing);
                match service.execute_job(&job.id, false) {
                    Ok(res) => {
                        tracing::info!(
                            job_id = %job.id,
                            copied = res.run.files_copied,
                            updated = res.run.files_updated,
                            deleted = res.run.files_deleted,
                            reconnected = was_offline,
                            "Background sync completed"
                        );
                        if let Ok(prefs) = service.get_preferences() {
                            if res.run.error_count > 0 {
                                dispatch_notification(
                                    &prefs,
                                    NotificationEventKind::Error,
                                    &format!("Synvero: {} partial failure", job.name),
                                    &format!("{} file(s) failed during sync.", res.run.error_count),
                                );
                            } else if res.run.files_copied + res.run.files_updated + res.run.files_deleted > 0 {
                                dispatch_notification(
                                    &prefs,
                                    NotificationEventKind::SyncCompleted,
                                    &format!("Synvero: {} synced", job.name),
                                    &format!(
                                        "+{} copied, {} updated, {} deleted",
                                        res.run.files_copied,
                                        res.run.files_updated,
                                        res.run.files_deleted
                                    ),
                                );
                            }
                        }
                        update_phase(&states, &job.id, RuntimeJobPhase::Watching);
                    }
                    Err(EngineError::EndpointUnavailable { reason, .. }) => {
                        let delay_secs = backoff_for_attempt(0);
                        reconnect_attempt = 1;
                        next_retry_at =
                            Some(Instant::now() + Duration::from_secs(u64::from(delay_secs)));
                        pending_sync = true;
                        update_phase(
                            &states,
                            &job.id,
                            RuntimeJobPhase::WaitingForTarget {
                                retry_in_secs: delay_secs,
                                attempt: 1,
                                reason,
                            },
                        );
                    }
                    Err(err) => {
                        tracing::error!(job_id = %job.id, error = %err, "Background sync failed");
                        let ev = match &err {
                            EngineError::BlockedBySafety(_) => NotificationEventKind::SafetyBlocked,
                            _ => NotificationEventKind::Error,
                        };
                        if let Ok(prefs) = service.get_preferences() {
                            dispatch_notification(
                                &prefs,
                                ev,
                                &format!("Synvero: {} error", job.name),
                                &err.to_string(),
                            );
                        }
                        update_phase(
                            &states,
                            &job.id,
                            RuntimeJobPhase::Error {
                                message: err.to_string(),
                            },
                        );
                    }
                }
            }
        }

        thread::sleep(Duration::from_millis(300));
    }
}

fn start_local_watcher(source_path: &str, tx: mpsc::Sender<()>) -> Option<RecommendedWatcher> {
    let root = Path::new(source_path);
    let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
        if let Ok(event) = res {
            let relevant = event.paths.iter().any(|p| {
                let s = p.to_string_lossy().replace('\\', "/");
                !is_internal_artifact(&s)
            });
            if relevant {
                let _ = tx.send(());
            }
        }
    })
    .ok()?;

    if let Err(err) = watcher.watch(root, RecursiveMode::Recursive) {
        tracing::warn!(path = %source_path, error = %err, "Failed to watch source directory");
        return None;
    }
    Some(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use synvero_core::{
        CompareMethod, DeletionGuardConfig, DeletionPolicy, EndpointConfig, FilterConfig,
        SyncMode, TransferConfig,
    };
    use synvero_state::AppPaths;
    use tempfile::tempdir;

    #[test]
    fn backoff_sequence_caps_at_60_seconds() {
        assert_eq!(backoff_for_attempt(0), 5);
        assert_eq!(backoff_for_attempt(1), 15);
        assert_eq!(backoff_for_attempt(2), 30);
        assert_eq!(backoff_for_attempt(3), 60);
        assert_eq!(backoff_for_attempt(10), 60);
    }

    #[test]
    fn realtime_worker_recovers_after_target_appears() {
        let root = tempdir().unwrap();
        let data_dir = root.path().join("data");
        let src_dir = root.path().join("src");
        let dst_dir = root.path().join("nas_share");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("hello.txt"), b"from-pc").unwrap();

        let paths = AppPaths::from_portable_root(&data_dir, true).unwrap();
        let svc = Arc::new(SynveroService::from_paths(paths).unwrap());
        let job = svc
            .upsert_job(JobConfig {
                id: String::new(),
                name: "Realtime NAS".into(),
                source: EndpointConfig {
                    path: src_dir.display().to_string(),
                    expected_marker_id: None,
                    require_marker: false,
                },
                target: EndpointConfig {
                    path: dst_dir.display().to_string(),
                    expected_marker_id: None,
                    require_marker: false,
                },
                extra_targets: Vec::new(),
                mode: SyncMode::Update,
                custom_rules: None,
                compare_method: CompareMethod::SizeAndTime,
                symlink_policy: synvero_core::SymlinkPolicy::Ignore,
                preserve_permissions: false,
                filters: FilterConfig::default(),
                deletion_guard: DeletionGuardConfig::default(),
                deletion_policy: DeletionPolicy::default(),
                transfer: TransferConfig::default(),
                trigger: TriggerConfig::Realtime {
                    debounce_secs: 1,
                    fallback_scan_minutes: 0,
                },
                conflict_policy: synvero_core::ConflictPolicy::default(),
                hooks: synvero_core::HooksConfig::default(),
                min_free_space_mb: 0,
                detect_renames: true,
                app_exit_process: None,
                trigger_on_resume: false,
                pause_on_battery: false,
                timestamp_tolerance_secs: 2,
                enabled: true,
            })
            .unwrap();

        let runtime = RuntimeManager::new(Arc::clone(&svc));
        runtime.reload_jobs();

        // Give worker a moment to observe target unavailable (NAS offline)
        thread::sleep(Duration::from_millis(600));
        let snap = runtime.snapshot_for(&job.id, &job.trigger);
        assert!(matches!(snap.phase, RuntimeJobPhase::WaitingForTarget { .. }));

        // Now bring "NAS" online; worker retries after 5s backoff and catches up automatically
        fs::create_dir_all(&dst_dir).unwrap();
        let deadline = Instant::now() + Duration::from_secs(9);
        while Instant::now() < deadline {
            if dst_dir.join("hello.txt").exists() {
                break;
            }
            thread::sleep(Duration::from_millis(250));
        }

        runtime.stop_all();
        assert_eq!(fs::read(dst_dir.join("hello.txt")).unwrap(), b"from-pc");
    }
}
