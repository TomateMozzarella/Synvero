# Changelog

All notable changes to **Synvero** are documented in this file.

## [0.9.23] - 2027-01-02

### Data-Safety, Pre-Publish Verification, Mode-Binding & Integrity Hardening (`W01`–`W23`)
- **Pre-Publish Size & BLAKE3 Hash Verification (`W01`–`W04`):** Extended `Endpoint::write_staged_verified`, `LocalEndpoint`, `WebDavEndpoint`, `SftpEndpoint`, `MockEndpoint`, and `delta::sync_file_delta_verified` so staged transfers verify **both** exact byte count and BLAKE3 content hash **before** replacing any live destination file. `execute_single_item` re-verifies both destination and source live state (size, mtime, hash, and manual deletion) before archiving or transferring, and `delta_sync` never falls back to full copy on cancellation, size mismatch, or content-hash mismatch.
- **Mode & Compare-Method Baseline Binding (`W17`, `W20`):** `job_endpoint_state` now records `last_mode` and `last_compare_method`, and both `upsert_job` and the planner/executor reset/ignore baselines whenever sync mode, custom rules, or comparison method change. Switching from `AddOnly` to `TwoWay` can no longer treat unsynced differences as baseline deletions and delete original source files; post-run baseline updates also confirm matching sizes and BLAKE3 hashes on both sides.
- **Conflict Resolution Hash Recheck & Verified Writes (`W05`):** `ConflictRecord` now snapshots `source_hash` and `target_hash` in SQLite. `resolve_conflict` verifies live BLAKE3 hashes before overwriting or deleting, refuses stale/hash-missing conflicts, archives without premature pruning, uses `write_staged_verified` (exclusive for conflict copies), and prunes only after success.
- **Verified Version Browser Restore & Streaming Temp Verification (`W06`, `W08`, `W09`):** Introduced SQLite `archived_versions` checksum tracking plus decoupled `archive_without_pruning` / `prune_archived_versions` endpoint methods. Failed updates never prune older history, `restore_archived_version` verifies archived backups against SQLite via a RAII-cleaned temp file (no full-file RAM buffering) before touching the active file, and retention pruning runs **only after** the restore publish succeeds. `list_archived_versions` now returns `Unsupported` on endpoints without versioning support.
- **Strict Undo Integrity, Transactional Rollback & Partial-Undo Reporting (`W16`, `W18`, `P1-06`):** `undo_last_run` refuses legacy manifest entries missing `archive_size` or `archive_hash`, verifies archived copies via `copy_between_to_path_verified`, rolls back `run_manifest.undone` and `baseline_entries` atomically in a single immediate SQLite transaction (`complete_manifest_undo_entry`), and returns an explicit error whenever any item was skipped/failed even if other items succeeded.
- **WebDAV & SFTP Exclusivity / PROPFIND / Error Hardening (`W11`, `W12`, `W21`, `W23`):** `WebDavEndpoint::propfind_recursive` rejects duplicate self/child entries and enforces strict `Depth: 1` immediate-child paths. `WebDavEndpoint::rename_file_exclusive` sends `MOVE` with `Overwrite: F` (mapping HTTP 412 to `AlreadyExists`), `stat_file` only maps `NotFound` to `Ok(None)` and propagates HTTP/server errors (e.g., 503), and `SftpEndpoint` uses POSIX hard-link publish (`ln` + `rm`) for atomic exclusive creation and rename. Removed fake non-atomic default fallbacks on `Endpoint`.
- **Per-Target Preview Action IDs & Atomic Symlink Exclusivity (Section 5):** Added `target_id` and `action_id` to `PlanItem` (keying `PreviewDrawer.tsx` and multi-target `skip_paths` per target+action+path), and added `Endpoint::write_symlink_exclusive` for `SymlinkPolicy::CopyLink`.
- **Permanent 0.9.22 Review & Upgrade Test Suite:** Integrated `review_022.rs`, `review_dav022.rs`, and `migration_022.rs` (`W01`–`W23`) plus permanent regression tests covering legacy `0.9.21` Undo refusal, multi-target `action_id` skipping, and atomic exclusive symlink creation.

## [0.9.22] - 2027-01-02

### Data-Safety, Atomic Exclusivity & Archive Integrity Hardening (`V01`–`V14`)
- **Non-Destructive Version Restore Under `max_versions = 1` (`V01`, `V08`):** `restore_archived_version` now reads and verifies the selected archived version **before** archiving the active file, and archives the active file with a non-pruning policy so `max_versions = 1` (or `max_age_days`) can never prune the version currently being restored.
- **Expanded/Resolved Paths Bound into Preview Fingerprints (`V02`):** `compute_plan_fingerprint_for_job` now expands path macros (`%ENV%`, date tokens) and canonicalizes local paths, ensuring a macro redirect between preview and execution always aborts with `PlanChanged` before writing any file.
- **Atomic Exclusive Creation Across All Sync Modes & Symlinks (`V03`):** Every brand-new file creation (`CopyToTarget` / `CopyToSource`, `!is_update`) across Two-Way, Update, Mirror, AddOnly, Restore, and Custom now uses `Endpoint::write_new_exclusive` (and checks non-existence before `CopyLink`), preventing late user files from ever being silently overwritten.
- **Atomic No-Overwrite Renames (`V04`):** Added `Endpoint::rename_file_exclusive` (`publish_file_exclusive` on Local/SMB) and re-verified the old target entry (size, mtime, hash) before renaming so `RenameOnTarget` never clobbers a file created at the destination path after scan.
- **Content-Hash Verification Before Destructive Deletes (`V05`):** `verify_live_unchanged` now checks the scanned BLAKE3 content hash before `DeleteFromTarget`, `DeleteFromSource`, and `RenameOnTarget`, protecting same-size/same-mtime edits in `ContentHash` mode.
- **Consistent Extra-Target Deletion Guard Confirmation (`V06`):** `execute_job_verified` now honors `allow_guarded_deletions` for extra targets when bound to a verified combined preview fingerprint, preventing partial primary writes while extra targets remain blocked.
- **Safe Legacy Pre-Upgrade Baseline Handling (`V07`):** Two-Way planning and execution now require positively confirmed `(resolved_source_root, resolved_target_root)` in `job_endpoint_state` before trusting existing baselines, ensuring pre-0.9.21 databases without endpoint bindings never trigger deletions on source originals.
- **Source Marker Binding & Archive Integrity Checks in Undo (`V09`, `V10`):** `run_manifest` now persists `source_marker_id`, `archive_size`, and `archive_hash` (BLAKE3). `undo_last_run` refuses Undo if either source or target markers changed, and verifies archived backup size & BLAKE3 hash before replacing any live file.
- **WebDAV Encoded Base Paths, Collection Self-Check & Exclusive MOVE (`V11`, `V12`, `V13`, `V14`):** `WebDavEndpoint::propfind_recursive` decodes `base_url` symmetrically with `<href>` (supporting spaces like `/team%20files/`), requires the self-entry to be a `collection` (rejecting regular files masquerading as empty directories), and `WebDavEndpoint::write_new_exclusive` publishes with `MOVE` + `Overwrite: F` (mapping HTTP 412 to `AlreadyExists`).
- **Permanent 0.9.21 Review Test Suite:** Integrated all 14 new regression tests (`review_021.rs` & `review_dav021.rs`) permanently into `cargo test --workspace`.

## [0.9.21] - 2027-01-02

### Unified Job Operation Pipeline & Data-Safety Hardening (`N01`–`N19`)
- **Unified Preview / Execute / Undo / Restore / Conflict Architecture:** Consolidated fan-out validation (`validate_job_fanout`), canonical endpoint locking (`collect_job_lock_paths`), uniform marker & readiness probing (`probe_endpoint_ready`), extra-target job-ID generation (`extra_target_job_id`), and atomic verified transfers (`executor::copy_between_to_path`) into one shared pipeline in `SynveroService`. Version restore now operates directly on the resolved `Endpoint` (supporting path macros, `symlink_policy`, and remote backends identically to Sync and Undo) instead of bypassing it via raw local paths.
- **Content-Hash Protection in Undo & Preview (`N01`, `N04`):** `run_manifest` now records post-run BLAKE3 hashes (`new_hash`) and `undo_last_run` verifies the live content hash before deleting or overwriting, preserving equal-length same-mtime user edits. `SyncPlan` fingerprints now include source & target BLAKE3 hashes so same-size/same-mtime edits invalidate previews in `ContentHash` mode.
- **Resolved Endpoint Identity Across Macros (`N02`, `N11`):** Introduced `resolve_endpoint_identity` (macro expansion + canonicalization) and SQLite `job_endpoint_state`. Both Two-Way baseline matching and Undo root validation now bind to the **resolved** physical path, preventing macro/env-var target switches from deleting source originals or undoing files on the wrong directory.
- **Complete Extra-Target Preview, Execution Verification & Undo (`N03`, `N07`, `N08`, `N10`):**
  - `preview_job` now merges every extra target's planned items, summary counts, and safety warnings into the returned `SyncPlan` (no hidden extra-target deletions).
  - `execute_job_verified` retains per-target verified fingerprints so late edits on an extra target during primary execution abort with `PlanChanged` before mutating or deleting files.
  - `undo_last_run` loads and replays manifests across the primary run and all extra-target sub-runs under canonical locks.
  - Safety-blocked and error-path extra-target sub-runs are consistently recorded via `record_sub_run` so `get_statistics` never counts them as independent runs.
- **Atomic Exclusive Creation for Add-Only Mode (`N05`):** Added `Endpoint::write_new_exclusive` (atomic `hard_link` on Unix, `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING` on Windows) so `AddOnly` never overwrites a file created after the initial scan.
- **Idempotent & Manual-Deletion-Safe Undo (`N09`, `N13`):** `undo_last_run` now detects when a file created/updated by the run was manually deleted afterwards (reporting a conflict instead of silently restoring over a user deletion) and immediately marks each undone manifest entry (`undone = 1`) so retrying a partial Undo never repeats already-completed deletions.
- **Archive-Before-Restore (`N14`):** `restore_archived_version` now archives any existing target file into `.synvero-versions/` before restoring an older version, preserving newer local edits.
- **Pre-Marker Validation & Explicit TOML Sections (`N06`, `N12`):** `upsert_job` validates the candidate `AppConfig` **before** writing `.synvero-target` on disk; `import_config_scoped` checks explicit presence of `jobs` / `preferences` keys in raw TOML so metadata-only configs (`schema_version = 1`) never wipe existing jobs.
- **Strict WebDAV PROPFIND Validation (`N18`, `N19`):** `propfind_recursive` now requires the requested collection's self-entry (`saw_self`) per RFC 4918 §9.1 (preventing partial/empty responses from looking like an empty tree) and strictly rejects any `<href>` outside the configured endpoint base path.
- **Permanent 0.9.20 Review Test Suite:** Integrated all 19 new regression tests (`review_020.rs` & `review_dav020.rs`) permanently into `cargo test --workspace`.

## [0.9.20] - 2026-12-31

### Critical Data-Safety & Verification Hardening (`R01`–`R14`)
- **Two-Way Undo Baseline Rollback (`R01`):** `run_manifest` now captures the pre-run baseline state per file and `undo_last_run` rolls SQLite baselines back to their exact prior state, ensuring a subsequent Two-Way sync never misinterprets an undone copy as a user deletion and never deletes the source original.
- **Undo Bound to Run Endpoints & Markers (`R02`):** `run_manifest` records the exact `source_root`, `target_root`, and `target_marker_id` of each run; if a job is later reconfigured to a different target, Undo refuses before touching any file.
- **Undo Protects Recreated Files (`R03`):** When undoing a deletion, Undo explicitly checks that no new file has been created at that path since the deletion and refuses to overwrite recreated user files.
- **Preview Fingerprint Bound to Endpoint Identity & Extra Targets (`R04`, `R05`):** `SyncPlan` fingerprints now hash resolved source/target paths, markers, compare method, deletion policy, and all `extra_targets` plans; changing a target or mutating an extra target after preview aborts execution before any write.
- **Pre-Publish Size Validation (`R06`):** Added `Endpoint::write_atomic_expected_size` across Local/SMB, SFTP, and WebDAV so staged transfers verify exact byte counts **before** atomically replacing the live destination file (and before delta sync), leaving the intact target untouched if the source shrinks mid-transfer.
- **Version Browser Marker & Lock Enforcement (`R07`):** `restore_archived_version` now acquires canonical endpoint locks and enforces target identity marker verification (`require_marker`) identical to Sync and Undo.
- **Strict Closing `</multistatus>` Check in WebDAV XML Parser (`R08`):** `parse_propfind_responses` now requires the root `<multistatus>` element to be properly closed before accepting results, preventing truncated responses from producing false deletions.
- **Strict Config Import Schema (`R09`):** `AppConfig` now enforces `#[serde(deny_unknown_fields)]`, rejecting arbitrary/unknown TOML files (`unrelated = 123`) so existing jobs are never wiped.
- **Small-Folder Percentage Deletion Guard (`R10`):** `max_delete_percent` now applies to every non-empty folder (including 1–4 files), blocking e.g. 3 of 4 deletions (75%) under a 20% limit.
- **Immediate Terminal Cancellation (`R11`):** `CancellableReader` now returns a non-retryable `ErrorKind::Other` error instead of `ErrorKind::Interrupted` (which `std::io::copy` automatically retries), stopping reads immediately on the first check.
- **Pre-Flight Fan-Out Validation (`R12`):** Invalid `extra_targets` combinations with `Restore`/`TwoWay`/`Custom` are now rejected in `AppConfig::validate`, `preview_job`, and `execute_job_verified` before any hook or file write.
- **Filter-Safe Baseline Pruning (`R13`):** Baseline pruning now skips paths excluded by the active `PathFilter`, preserving sync history when files are temporarily filtered out.
- **Non-Double-Counted Extra-Target Statistics (`R14`):** Extra-target executions are stored as sub-runs (`parent_run_id`) in `run_history` and excluded from top-level `list_runs` / `get_statistics` aggregation.
- **Additional Hardening (`P0-05`, `P1-06`, `P2-03`):** Single-file endpoints reject `require_marker` instead of blindly reporting Ready; manifest insert errors are surfaced into run errors; delta sync propagates `set_modified` errors.
- **Permanent Review Test Suite:** Integrated all 14 regression tests and 6 mode smoke tests (`review_018.rs`, `review_transfer.rs`, `review_webdav.rs`) permanently into `cargo test --workspace`.

## [0.9.18] - 2026-12-30

### Remote Backends, Runtime Reliability & Operational Hardening (Welle 3 — Final Review Wave)
- **Exact Per-Run Manifest Undo (`P1-08`):** Every sync run now records exact per-file actions (`copy`, `update`, `delete`, `rename`, archive paths, and post-run sizes/mtimes) in SQLite `run_manifest`. 1-Click Undo replays the exact manifest under canonical endpoint locks, verifies target/source markers, reverses new files and renames as well as archived overwrites, and refuses to clobber files edited manually after the run.
- **Safe Marker Reuse & Path-Change Reset (`P1-09`):** `init_target_marker` now reuses existing `.synvero-target` markers instead of overwriting them and locking out sibling jobs; `upsert_job` binds existing markers or pauses offline `require_marker` jobs until verified; editing a job's source/target path in the Wizard clears stale marker IDs.
- **Two-Phase Atomic SFTP Staging (`P1-11`):** SFTP uploads now stage into unique `.synvero.tmp.<uuid>` sibling files, reliably kill/reap SSH child processes and clean up partial temp files on local read errors, and verify remote byte size before `touch` + atomic `mv`.
- **Honest Remote Capabilities & Real SFTP Mtime (`P1-12`):** Extended `EndpointCapabilities` with `supports_content_hash` and `supports_set_mtime`; SFTP queries actual remote mtime via `stat` on `open_read` and rejects unsupported server-side BLAKE3 hash scans explicitly instead of silently returning `None`.
- **Streaming WebDAV GET/PUT + Atomic MOVE (`P1-13`):** Eliminated full-file RAM buffering in WebDAV `open_read` and `write_atomic`, streaming uploads into unique sibling temp resources and publishing atomically via WebDAV `MOVE (Overwrite: T)` with automatic temp cleanup on failure.
- **Two-Way Realtime Watching & Watcher Auto-Recovery (`P1-19`):** Realtime jobs in *Two-Way* and *Restore* modes now watch both source and target directories; if any watcher fails to attach (e.g. offline drive at startup), the runtime automatically falls back to a 30s poll and retries attaching the watcher until recovered.
- **Unified Background Wake-on-LAN (`P1-20`):** Background realtime, interval, and scheduled workers now send bounded Wake-on-LAN packets (with interruptible wait) before entering the reconnect backoff loop so sleeping NAS targets wake automatically.
- **Mid-Transfer Mutation & Pre-Delete Verification (`P1-22`):** Destructive deletes verify live file metadata against the scanned snapshot before removing files; copies verify exact byte count and post-copy source stability so torn transfers are retried or surfaced instead of corrupting the baseline.
- **Secret Store Persistence Transparency (`P2-01`):** Added `secret_store_backend_name()` and `is_persistent_secret_store()` in `synvero-state` to make Windows Credential Manager vs. non-Windows session memory explicit.
- **Timezone & DST-Safe Calendar Scheduling (`P2-02`):** Added `next_scheduled_utc` with explicit DST spring-forward/fall-back handling, ceiling-rounded wait durations (`seconds_until_next_run`), and absolute UTC deadline verification in `RuntimeManager` so scheduled jobs never fire early or twice.
- **Surfaced Permission & Mtime Errors (`P2-03`):** `preserve_permissions` errors are now propagated into run errors (`PartialFailure`) instead of silently discarded, and `set_modified` failures are logged explicitly.
- **Incremental Background Worker Reload (`P2-04`):** `RuntimeManager::reload_jobs` now diffs active workers by `JobConfig`, restarting only modified/removed jobs so editing Job A never restarts or triggers unchanged Job B.

## [0.9.17] - 2026-12-30

### Reliability, Concurrency & Data-Safety Hardening (Welle 2)
- **Overlapping Roots, Safe Version Folders & Symlink-Escape Guard (`P1-02`):** Configuration validation now rejects identical or nested `source`/`target`/`extra_targets` paths and unsafe `version_dir` names; `LocalEndpoint::write_atomic` verifies that parent directories stay canonicalized inside the endpoint root; the Job Wizard blocks identical source/target paths.
- **Deadlock-Free Canonical Endpoint Locking (`P1-03`):** Replaced per-target locking with sorted, deduplicated canonical locks across source, target, and extra targets (`with_endpoint_locks`) so overlapping or mirrored jobs can never deadlock or race.
- **Safe `extra_targets` Fan-Out & Run Persistence (`P1-04`):** Restricted `extra_targets` fan-out strictly to forward-only modes (`Update`, `Mirror`, `AddOnly`), surfaced endpoint open errors instead of swallowing them, and persisted updated `RunRecord` outcomes to SQLite via `update_run_record`.
- **Two-Way Baseline Upkeep & Pruning (`P1-05`):** Synchronized unchanged equal files are now recorded in the baseline on initial runs, and baseline entries deleted from both sides are pruned so stale baselines cannot distort future syncs.
- **Propagated SQLite State Errors (`P1-06`):** Baseline and conflict write errors are now surfaced into run errors (`PartialFailure`) instead of silently ignored.
- **Hardened Conflict Resolution (`P1-07`):** `resolve_conflict` now opens endpoints via the shared credential-aware factory, acquires canonical endpoint locks, verifies live source/target metadata against the recorded conflict (rejecting stale conflicts), and writes millisecond + random conflict copy filenames.
- **Atomic Windows File Replacement (`P1-10`):** Replaced non-atomic `remove_file` + `rename` fallbacks in `LocalEndpoint` and `ConfigStore` with atomic `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)`.
- **Per-Side Deletion Guard & Free-Space Checks (`P1-14`):** `evaluate_safety_per_side` evaluates target and source deletions independently against their own total file counts (and catches 100% wipes even on small `< 5`-file folders); `min_free_space_mb` now checks the source side as well for `Restore` and `TwoWay` writes.
- **Safe Config Schema Validation & Scoped Imports (`P1-15`):** Enforced `schema_version` bounds, rejected empty/comment-only TOML imports, and tagged partial exports with `export_scope` so importing jobs-only or settings-only bundles never wipes the omitted section.
- **No Plaintext WebDAV Credentials & URI Password Stripping (`P1-16`):** Refused WebDAV Basic Auth over unencrypted `http://`/`webdav://` endpoints per RFC 7617 §4, and stripped inline URI passwords when exporting configs without secrets.
- **Cooperative Cancellation & CLI Exit Codes (`P1-18`):** Added explicit `RunStatus::Cancelled`, cooperative mid-file cancellation via `CancellableReader`, gated `post_sync` hooks strictly on `RunStatus::Succeeded` with zero errors, and returned non-zero exit codes in `synvero-cli` (`2` for `PartialFailure`, `130` for `Cancelled`, `1` for other failures).
- **Job Wizard Data Preservation (`P1-21`):** Editing existing jobs now preserves `0` retention days, custom versioning `folder_name`, `days_of_month`, source/extra endpoint markers, and `max_delete_count = 0`.
- **Serialized Config Mutations (`P1-23`):** Added `ConfigStore::mutate` with an in-process mutex and cross-process `.toml.lock` file to eliminate read-modify-write lost updates between UI and daemon.

## [0.9.16] - 2026-12-30

### Security & Data Safety Hardening (Welle 1)
- **Hash-Verified Rename Detection (`P0-01`):** `RenameOnTarget` now requires matching BLAKE3 content hashes on both source and target (lazily computed for equal-size candidates even in *Size & Time* mode), preventing unrelated files with identical size/mtime from being confused.
- **Explicit Remote Deletion-Policy Enforcement (`P0-02`):** SFTP and WebDAV endpoints now declare explicit capabilities and abort pre-flight before touching any file if *Recycle Bin* or *Versioning* is configured on a backend that does not support it.
- **Two-Way Baseline Reset on Endpoint/Marker Change (`P0-03`):** Changing a job's source/target path or identity marker automatically clears its stale baseline & conflict state so pointing a Two-Way job at a new or empty folder never triggers source deletions.
- **Persistent BLAKE3 Baseline Hashes (`P0-04`):** Streaming `HashingReader` and atomic delta sync now persist real BLAKE3 content hashes into SQLite baselines, and `ContentHash` comparison checks hashes conservatively so equal-length same-mtime edits raise conflicts instead of silent deletions.
- **Single-File Sync Isolation (`P0-05`):** Single-file endpoints reject unrelated relative paths (preventing `.synveroignore` from reading user files), reject invalid `dir -> single-file` combinations, and scope target scans strictly to the synced filename so *Mirror* never deletes unrelated files in a target folder.
- **Preview-to-Execution Plan Integrity (`P0-06`):** `SyncPlan` now carries a deterministic BLAKE3 fingerprint verified before execution when confirming from Preview, recomputes full summary & deletion-guard safety after `skip_paths`, and never inherits primary deletion-guard overrides onto `extra_targets`.
- **Safe Configuration Imports (`P0-07`):** Imported configurations (plain or encrypted) always disable imported jobs (`enabled = false`) and strip executable shell hooks (`pre_sync`, `post_sync`, `on_error`) so untrusted config files cannot trigger automatic command execution.
- **Crash-Safe Atomic Delta Sync (`P0-08`):** Block-level delta sync now reconstructs into a unique sibling temp file, fsyncs, and atomically replaces the target (`MoveFileExW` on Windows / `rename` on Unix) instead of mutating the target file in place.
- **Strict Version-Archive Pruning (`P0-09`):** Version retention pruning now validates strict timestamped archive suffixes (`YYYYMMDD-HHMMSS-mmm`) so similarly prefixed files can never delete each other's archived versions.
- **Namespace-Aware WebDAV XML Parser (`P0-10`):** Replaced string-matching PROPFIND parsing with a strict `quick-xml` namespace-aware parser with per-propstat HTTP 2xx validation, truncation rejection, and directory cycle guards.
- **Strictly Read-Only Scan & Preview (`P1-01`):** `LocalEndpoint::scan` no longer deletes `.synvero.tmp.*` files during scans; stale temp cleanup is now an explicit operation.
- **Mandatory Updater SHA-256 Verification (`P1-17`):** In-app update installation now fails closed and deletes the downloaded file whenever `SHA256SUMS.txt` or a matching SHA-256 checksum is missing, unreadable, or mismatched.

## [0.9.15] - 2026-12-29

### Polished
- **Diagnostics Refresh Icon Accent:** Styled the *Refresh* icon in *Settings → Diagnostics* with the sky-blue accent (`text-sky-600 dark:text-sky-400`) to match the *Open Logs Folder* icon.

## [0.9.14] - 2026-12-29

### Polished
- **Diagnostics Runtime Tiles:** Added 4 summary tiles inside *Settings → Diagnostics* (*Installed version*, *Platform*, *Daemon RAM*, and *Daemon uptime*) matching Haven's clean diagnostics overview.
- **Activity Tab-Glide Height (`h-11`):** Aligned Activity's filter `SegmentedTabs` (`size="lg"`) with Settings' main tabs so both share the exact same `h-11` height.
- **Fuller Update Banner:** Increased the top *Update available* banner height (`px-5 py-4`) with a full `h-10` *Update now* button.
- **Clean Windows Publisher Name:** Set the Inno Setup installer publisher to `Synvero` (instead of `Synvero Contributors`).

## [0.9.13] - 2026-12-29

### Polished & Unified
- **Unified `h-10` (40px) Control Scale Across the App:** Aligned Sidebar nav tabs, Sidebar Daemon indicator, the 3 bottom quick-action buttons (`DE/EN`, Theme, `?` with `flex-1` & `gap-1.5`), all Settings inputs/buttons, and Job Wizard footer buttons to `h-10 rounded-xl`, with `h-11` (`size="lg"`) for main Settings tabs, `h-8 w-8` for modal close buttons, and `h-9` for wizard stepper pills.
- **Single-Card Export & Import Settings:** Consolidated Backup & Import into one clean full-width card matching Haven — grouped toggle rows (*Include sync jobs*, *Include app settings & notifications*), a single optional passphrase input for encrypted export/import, and side-by-side `h-10` *Export settings* / *Import settings* buttons.
- **Cleaner Startup & Background Daemon Card:** Trimmed redundant helper text and removed the duplicate autostart info box so *General* feels calm and scannable.

## [0.9.12] - 2026-12-28

### Improved & Polished
- **Unified General Settings & Reduce Motion:** Merged *Startup & Tray* and *Background Daemon* into one clean **Startup & Background Daemon** card (renamed from *Headless Background Daemon*, removed CPU icon, added live RAM pill), added an in-app **Reduce motion & animations** toggle (`AppPreferences.reduce_motion`), and refined the *Updates* card with a periodic-check description and clearer *Check for updates* button.
- **Redesigned Backup & Import (2-Card Layout):** Split Export and Import into two side-by-side cards with clean toggles (*Include sync jobs*, *Include app settings*, optional *AES-256 password protection*), dated `.synvero` exports, and an inline password prompt for encrypted backups.
- **Diagnostics Bundle Export:** Added an **Export diagnostics** button in *Settings → Diagnostics* that saves a secret-free `synvero-diagnostics-YYYY-MM-DD.json` bundle (runtime info, daemon status, crash reports, and recent 100 log lines) alongside the native *Open Logs Folder* button.
- **Streamlined Inno Setup 6 Installer:** Reduced setup clicks by removing redundant Welcome, Start Menu Folder, and Ready pages (`DisableWelcomePage`, `DisableProgramGroupPage`, `DisableReadyPage`, `DisableDirPage=auto`), always starting with the Language picker (English default, German selectable), and adding an explicit Windows login **Autostart** option.
- **UI Polish:** Green status dot (`bg-emerald-500`) for the running Daemon in the sidebar, thicker top *Update available* banner pill (`rounded-2xl px-5 py-3.5`), and a permanently bordered *Back* button with left chevron (`<`) in the *New Sync Job* wizard.

## [0.9.11] - 2026-12-28

### Packaging & Installer
- **Modern Inno Setup 6 Windows Installer:** Replaced the legacy NSIS setup with a modern **Inno Setup 6** installer (`packaging/windows/synvero.iss`) featuring `WizardStyle=modern`, High-DPI Synvero branding (`inno-sidebar.bmp` & `inno-small.bmp`), crisp multi-res installer & uninstaller icons, native German & English localization (`ShowLanguageDialog=auto`), GPL-3.0 license page, and optional desktop shortcut.
- **Automatic Legacy NSIS Migration:** Installing v0.9.11 automatically and synchronously cleans up any previous NSIS uninstaller entry so Synvero never appears twice under *Windows → Installed Apps*, while keeping all settings, sync jobs, and database intact.
- **Clean Uninstall & Silent In-App Upgrades:** Updated the in-app updater to invoke Inno Setup with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`, gracefully stopping `synvero.exe` and `synvero-daemon.exe` before upgrading and automatically relaunching Synvero visibly upon completion. Interactive uninstalls cleanly prompt (DE/EN) whether to keep or remove user data and remove Windows Run autostart entries.

## [0.9.10] - 2026-12-27

### Fixed & Polished
- **Centered & Calm Notification Toasts:** Vertically centered icons, text, and close buttons inside `ToastStack` (`items-center`) and replaced glaring bright-white/neon borders with softer, higher-contrast surfaces (`text-[13px] font-medium`) for effortless legibility in both Light and Dark mode.
- **Inline Header Tab-Glide Preserved:** Restored `SegmentedTabs` right beside the heading in *Activity* and *Settings* while keeping the unified `min-h-10` header row across all 5 views so headings never shift vertically.
- **Smoother Light/Dark Mode Wipe:** Slowed the circular theme View Transition to `580ms` with a calmer easing curve for a noticeably smoother switch between Light and Dark mode.

## [0.9.9] - 2026-12-27

### Added & Polished
- **Simplified Export & Import + Optional AES-256 Password Protection:** Renamed *Export TOML* / *Import TOML* to clean **Export** / **Import** (`.synvero` files, still 100% backwards-compatible with `.toml`) and added optional password encryption using PBKDF2-HMAC-SHA256 (200,000 iterations) + AES-256-GCM with an inline decryption prompt when importing protected backups.
- **Consistent Page Headers Across All Tabs:** Unified all 5 views (*Overview*, *Conflicts*, *Activity*, *Statistics*, *Settings*) with an identical `min-h-10` title row and placed view-level `SegmentedTabs` consistently directly below the heading so switching tabs never shifts the header layout.
- **Tighter Notification Stack Hover Spacing:** `ToastStack` now measures actual card heights and expands with a crisp `8px` gap on hover instead of fixed oversized spacing.
- **Unified Sky-Blue Toggle Switches:** Aligned active `Toggle` switches (`bg-sky-600`) with primary buttons and active tab pills for one consistent accent color throughout the app.
- **Wizard Next Button Arrow:** Added a right chevron (`>`) icon to the *Next* button in the *New Sync Job* wizard.

## [0.9.8] - 2026-12-27

### Fixed & Polished
- **True Overlapping Notification Deck & Hover Fan-Out:** Fixed a CSS animation cascade conflict in `ToastStack` where `forwards` overrode card transforms — older notifications now visibly peek out behind the newest card and fan out smoothly on hover.
- **Unified Daemon Button Shape:** Matched the sidebar Daemon indicator corner radius (`rounded-xl`) to the compact quick-action buttons directly below it.
- **Single-Card Update Feedback:** Eliminated the duplicate green toast when launching an in-app upgrade so download, SHA-256 verification, and install status stay cleanly inside the single update card.

## [0.9.7] - 2026-12-27

### Improved & Polished
- **True Overlapping Notification Stack:** Notifications in the bottom-right now stack like physical cards (slightly offset & scaled behind the newest notification) and smoothly fan out on hover so you can read and dismiss any card cleanly.
- **Dedicated `Desktop` Notifications Tab:** Moved *Desktop Notifications* into its own `Desktop` tab right alongside `ntfy`, `Gotify`, `Webhook`, and `Email` in *Settings → Notifications*, replacing the old developer-jargon *Toast Test* label with the unified *Send test* button.
- **In-App & Native Desktop Update Notifications:** Discovering a new Synvero version now appears directly in the in-app notification stack and fires a native Windows Action Center notification (when enabled in *Settings → Notifications*).
- **Smoother Modal Close Button Hovers:** Unified all modal close (`×`) buttons (*Help & About*, *Job Wizard*, *Preview*, *Versions*) with a comfortable `32×32` target and a calmer 250ms hover transition.

## [0.9.6] - 2026-12-27

### Added & Polished
- **Expanded Compact Daemon Tray Menu (DE/EN):** Right-clicking the Windows System Tray icon now offers **Open Synvero**, **Run job now ▸** (dynamic submenu listing all configured jobs), dynamic **Pause / Resume sync**, **Check for updates**, and **Exit**.
- **Native Windows 11 Desktop Notifications from Headless Daemon:** `synvero-daemon.exe` now dispatches native Windows Action Center notifications (`Shell_NotifyIconW` / `NIF_INFO`, 0 MB WebView2 RAM) for completed syncs, errors, conflicts, and available updates — honoring your notification toggles even when the UI is closed.
- **Tasteful UI Micro-Animations:** Added a floating bottom-right **Toast Stack** with **Checkmark Draw** SVG stroke animations, **Number Odometer** rolling KPIs in Overview & Statistics, **Badge Pop** on sidebar conflict counts, and a smooth circular **Dark Mode Wipe** via the View Transitions API (all honoring `prefers-reduced-motion`).

## [0.9.5] - 2026-12-27

### Added & Polished
- **GPL-3.0 License Agreement Page in Windows Setup:** Configured Tauri 2's native `licenseFile` so the Windows NSIS installer displays the GNU GPL-3.0 license agreement during interactive setup (automatically skipped during silent `/S` in-app upgrades) while Portable ZIP and Linux `.tar.gz` bundles continue to include `LICENSE`.
- **Sidebar Vertical Tab Pill Glide & Compact Daemon Footer:** Added a smooth gliding sky-blue pill animation to the left navigation (*Overview*, *Conflicts*, *Activity*, *Statistics*, *Settings*) and redesigned the sidebar footer with a live **Daemon** RAM pill (reporting real `WorkingSetSize` / RSS in MiB) plus compact one-click **Language (`DE`/`EN`)**, **Theme**, and **Help (`?`)** buttons.
- **Language & Appearance Tab Pill Glide:** Switched *Language* and *Appearance* selectors in *Settings → General* to `SegmentedTabs` for consistent gliding pill transitions across the entire UI.
- **Windows Task Manager Process Name:** Updated `synvero-daemon.exe` `FileDescription` to **`Synvero - Background Sync Daemon`**.

## [0.9.4] - 2026-12-27

### Changed & Fixed
- **License Changed to GNU GPL-3.0:** Switched Synvero's project license (`LICENSE`, `Cargo.toml`, `package.json`, `README.md`) from MIT to **GPL-3.0-only**.
- **Help & About Documentation Link & Guides:** Fixed the *Documentation* quick link in *Help & About* to point directly to `README.md` (instead of `ROADMAP.md`) and updated the in-app Quick Guide descriptions to reflect the current daemon-first and lock-filter behavior.

## [0.9.3] - 2026-12-27

### Improved & Fixed
- **Safe Automatic Exclusion of Office, LibreOffice & Browser Lock/Temp Files:** Added `FilterConfig.ignore_temp_lock_files` (enabled by default for both existing and new jobs, toggleable in *Advanced Options*) to reliably ignore unambiguous temporary lock files (`~$*`, `.~lock.*#`, `~WRL*.tmp`) and active browser downloads (`*.crdownload`, `*.part`, `*.opdownload`) without ever touching real user files.
- **Automatic Stale Temp File Cleanup After Crashes / Power Loss:** `LocalEndpoint::scan` now automatically removes orphaned `.synvero.tmp.*` transfer files older than 1 hour while leaving active transfers untouched.
- **Native Synvero Uninstaller Icon & Header:** Configured Tauri 2's native `uninstallerIcon` and `uninstallerHeaderImage` in `tauri.conf.json` so `uninstall.exe` displays the crisp Synvero logo and banner even when launched manually.

## [0.9.2] - 2026-12-26

### Improved & Fixed
- **Live In-App Update Progress Bar:** Downloading an update now streams real-time progress (`synvero://update-progress`) with a live progress bar, downloaded/total MB, percentage, SHA-256 verification state, and install status in both the top update banner and *Settings → General*.
- **Reliable Auto-Relaunch After In-App Upgrade:** Removed `/T` from NSIS `taskkill` so a silent in-app upgrade never terminates its own installer process tree, and switched `NSIS_HOOK_POSTINSTALL` to `ExecShell "open" "$INSTDIR\synvero.exe"` so Synvero relaunches visibly right after installation completes.

## [0.9.1] - 2026-12-26

### Improved & Fixed
- **Daemon-First Autostart & Tray Settings:** When the headless background daemon (`synvero-daemon.exe`, ~5 MB RAM) is active, the redundant WebView2 UI toggles (*Start minimized to System Tray* / *Close window to System Tray*) are hidden in *Settings → General* and *Onboarding* and replaced by a clear status note — only the lightweight daemon starts at login, while the UI opens strictly on demand.
- **Seamless Silent In-App Upgrade Relaunch:** After a silent `/S` NSIS in-app upgrade, the installer now automatically relaunches Synvero so the updated version opens right away.
- **Verified Single-Language Uninstaller Prompt:** Confirms the non-empty German/English uninstall prompt introduced in `v0.9.0` (replacing `v0.8.0`'s uninitialized NSIS `LangString`).

## [0.9.0] - 2026-12-26

### Added
- **In-App Updater with SHA-256 Verification:** Click **Update now** directly in the update banner or Settings to download the latest GitHub release, verify its checksum against `SHA256SUMS.txt`, and run a silent Windows NSIS upgrade (`/S`) — or open the verified Portable archive.
- **Native Daemon System Tray Icon & Windows `.exe` Icon:** `synvero-daemon.exe` now embeds the crisp Synvero logo (visible in Task Manager & Explorer) and owns a lightweight native Win32 System Tray icon (`Open Synvero`, `Pause / Resume Auto-Sync`, `Quit Daemon`) so Synvero stays visible in the notification area even when the UI window is closed (0 MB WebView2 RAM).
- **Direct Daemon Autostart on Login:** OS login autostart is synced automatically on startup and boots directly into `synvero-daemon.exe` (~5 MB RAM) when background daemon mode is enabled.
- **Remote Storage Endpoints (WebDAV & SFTP) + Credential Manager Wizard:** Sync directly to `webdav://`, `webdavs://`, `http(s)://` (Nextcloud/OwnCloud/NAS) and `sftp://user@host[:port]/path` (OpenSSH with strict `known_hosts` verification & `ssh-agent`). The Job Wizard includes a built-in **Local / NAS · WebDAV · SFTP** switcher with a **Test Connection** button and stores WebDAV passwords securely in the Windows Credential Manager (never in `config.toml`).
- **Active Block-Level Delta Sync (`synvero-engine::delta`):** Automatically engages fixed-block (1 MiB) BLAKE3 delta synchronization in the executor when updating existing local/SMB files ≥ 4 MiB, writing only changed blocks and preserving exact baseline sizes.
- **Native Symlink Copy (`CopyLink`) & File Permissions (`preserve_permissions`):** `SymlinkPolicy::CopyLink` now recreates real symbolic links on Windows and Linux instead of copying targets, and `preserve_permissions` propagates Read-Only flags (Windows) and POSIX mode bits (Linux) with a toggle in Advanced Options.
- **Linux Packages & `systemd --user` Unit:** CI now builds and publishes native Linux `.deb` and portable `.tar.gz` archives alongside Windows Installer (`.exe`), Windows Portable (`.zip`), and `SHA256SUMS.txt`.

### Improved & Fixed
- **Uninstaller Branding & Single-Language Prompt:** Configured NSIS `MUI_UNICON` to use the Synvero logo for `uninstall.exe` and switched the data-deletion prompt to a direct `$LANGUAGE == 1031` check (100% single-language German or English).
- **Clean GitHub Language Stats:** Added `.gitattributes` (`scripts/** linguist-vendored`) so GitHub's language bar reflects only Rust and TypeScript.

## [0.8.0] - 2026-12-26

### Added
- **Statistics Dashboard:** New sidebar *Statistics* view showing total transferred data, total runs, success rate, files synced, a 14-day daily transfer volume chart, and per-job volume breakdown.
- **Custom Sync Rules (`SyncMode::Custom`):** Fine-grained per-event action matrix (*Only on source*, *Only on target*, *Source newer*, *Target newer*, *Deleted on source*, *Deleted on target*) configurable directly in the Job Wizard.
- **Symlink Policy & Path Macros:** Choose whether to ignore, follow, or copy symbolic links (`SymlinkPolicy`), and use dynamic macros such as `%USERPROFILE%`, `%DATE%`, `%TIME%`, `%COMPUTERNAME%`, and environment variables in source/target paths.
- **Native Hardware & System Triggers:** Sub-second Windows USB/drive arrival detection (`GetLogicalDrives`), optional **App-Exit Trigger** (e.g. sync automatically when `KeePass.exe` or `thunderbird.exe` closes), and **Pause on Battery** (`GetSystemPowerStatus` / Linux `power_supply`).

### Improved & Fixed
- **Unified Inline Folder & File Explorer:** Removed the separate *File* button; the inline explorer now displays both folders (click to enter) and files (click to select for single-file sync) directly in one clean view.
- **Automatic Job Naming:** Suggests a job name (`Source → Target`) automatically as you pick paths while staying freely editable.
- **Wizard Input Polish:** Standardized all Automation, Safety & Options, and Advanced inputs to comfortable `h-10` / `text-sm` sizing with calm surface tones matching the Dark & Light canvas.
- **Background Daemon Enabled by Default:** `synvero-daemon` now runs by default for new installs; removed the redundant *Start/Stop Daemon* button so the toggle switch alone manages the daemon cleanly.
- **Consistent Light-Mode Tab Pill:** Switched the active Light-Mode tab pill (`SegmentedTabs`) from black to Synvero Sky Blue (`sky-600`) to match buttons and Dark Mode.
- **Single-Language NSIS Uninstall Prompt:** Replaced the bilingual uninstall dialog with proper NSIS `LangString` localization (English & German).

## [0.7.0] - 2026-12-26

### Added
- **Headless Background Daemon (`synvero-daemon`):** Standalone Rust background daemon (`~10–20 MB RAM`) controlled over authenticated local loopback IPC, bundled in both the Windows NSIS installer and Portable ZIP. Enable it in *Settings → General* so closing the Synvero window frees 100% of WebView2 UI memory while real-time & scheduled sync continue running seamlessly.
- **Single-File Synchronization:** Synchronize individual files (e.g., KeePass databases or config files) in addition to full directories, with a dedicated **File** picker button right next to **Browse** in the Job Wizard.
- **Help & About Synvero Modal:** New sidebar modal with version info, 2×2 GitHub Quick Links (*Project*, *Changelog*, *Updates*, *Documentation*), and collapsible Quick Guide accordions in English and German.
- **Staggered File Versioning:** Syncthing-inspired time-bucketed retention (`DeletionPolicy::StaggeredVersioning`) that automatically keeps recent hourly, daily, weekly, and monthly snapshots in `.synvero-versions/`.
- **1-Click Run Undo & Per-File Preview Selection:** Uncheck individual files in the *Sync Preview* drawer to skip them for a run, and click **Undo** in *Activity* to restore archived files from the most recent run.
- **Filter Upgrades & Multi-Target Jobs:** Automatic `.synveroignore` loading from source roots, `!pattern` negation exceptions, one-click filter presets (*Dev Projects*, *Windows Temp*, *Office Locks*), and optional *Additional Targets* to fan out one source to multiple destinations.

### Fixed & Polished
- **Instant Windows 11 Dark Titlebar Matching App Background:** Applies `DWMWA_USE_IMMERSIVE_DARK_MODE` + `DWMWA_CAPTION_COLOR` (`#10151e` Dark / `#eef3f9` Light) before the window is first shown — eliminating the white startup flash and matching the exact Synvero canvas color.
- **Working "Download on GitHub" & External Links:** Replaced WebView2-blocked `<a target="_blank">` links with a safe `open_external_url` Tauri command restricted to official Synvero GitHub URLs.
- **Clearer Folder Picker Label:** Renamed the system folder picker button from *"Dialog"* to **"Browse"** (EN) / **"Durchsuchen"** (DE).

## [0.6.1] - 2026-12-26

### Fixed & Polished
- **Native Dark Windows 11 Titlebar:** Synchronizes the native OS window titlebar (`window.set_theme`) with Synvero's Light / Dark / System preference on startup and on live theme switches.
- **Clean Dark Mode Buttons & Cards:** Removed the bright top-edge inset shine / glow above buttons in Dark Mode for a calmer, more consistent look.
- **Comfortable Sizing & Readability:** Scaled up the Tab Switchers in Settings & Activity (`h-10`, `text-sm`), Expandable Search (`h-10`, `text-sm`), Overview header buttons (`h-10`, `text-sm`), and the entire *New Sync Job* wizard (`max-w-3xl`, larger step pills, inputs, folder chips, mode cards, and no clipped helper text).

## [0.6.0] - 2026-12-25

### Added
- **Calendar Schedules & Standby Resume:** Schedule syncs daily at `HH:MM`, on specific weekdays (`Mon–Sun`), or specific days of the month, plus optional automatic catch-up after wake from sleep/standby.
- **Rename & Move Detection:** Detects renamed or moved files on the target (`ActionKind::RenameOnTarget`) and renames them in place instead of deleting and re-copying.
- **Wake-on-LAN & Pre/Post/Error Hooks:** Automatically wake a sleeping Homelab NAS via UDP magic packet (`AA:BB:CC:DD:EE:FF`) before syncing, and run optional pre-sync, post-sync, or on-error shell commands.
- **Operational Safeguards:** Minimum free disk space check (`min_free_space_mb`) before transfers, *Delete-before-Copy* execution ordering to minimize peak disk usage, per-target serialization locking so concurrent jobs don't thrash the same NAS share, and `[VolumeLabel]\Subpath` drive resolution on Windows.

### Changed & Fixed
- **Subtle Liquid Glass Theme:** Refined Dark & Light palettes with cool graphite depth, translucent frosted glass cards, and subtle specular edge highlights harmonized with the frosted sky-blue & charcoal Synvero logo.
- **Windows Taskbar Icon Fix:** Explicitly sets the live Win32 window icon on startup and notifies the Windows shell (`SHChangeNotify`) on install/upgrade so the taskbar and shortcuts always display the new Synvero logo.
- **UI Alignment & Polish:** Full-width layout across all Settings tabs (including Backup & Import), native structured log viewer in Diagnostics (replacing the dark terminal `<pre>` box), uniform `36px` height for Overview header buttons (`Pause Auto-Sync`, `Refresh`, `New Job`), and exact height parity between Expandable Search and adjacent Segmented Tabs.
- **Smarter Defaults:** *Start on Windows/OS login* and *Start minimized to System Tray* are now enabled by default for new installations.

## [0.5.1] - 2026-12-25

### Added
- **Micro-Interactions Polish (CSS/GPU-only, `prefers-reduced-motion` aware):**
  - **Toggle Squash:** Tactile spring-squish feel on all Windows-11-style toggle switches.
  - **Tab Pill Glide:** Smoothly gliding active indicator pill across Settings tabs, Notification provider tabs, Activity status filters, and Preview action filters.
  - **Hold to Confirm:** Intentional press-and-hold confirmation with live fill progress for destructive actions (deleting sync jobs and approving guarded mass deletions), replacing jarring `window.confirm()` dialogs.
  - **Origin-Aware Job Action Menu:** Decluttered job cards with a crisp `···` popover menu animating from its trigger origin for Versions, Open Folder, Edit, and Hold-to-Confirm Delete.
  - **Button to Progress:** Sync button smoothly morphs into a live progress pill showing completion percentage and hovering to Cancel.
  - **Skeleton Handoff:** Shimmering loading placeholders for the Overview job list and Version Browser that fade cleanly into real data.
  - **Search Expand:** Compact search icon that smoothly expands into a search field in Activity and Preview.

## [0.5.0] - 2026-12-25

### Added
- **New Synvero Brand & Razor-Sharp Windows Icons:** Redesigned frosted sky-blue & matte charcoal sync-arrows logo packaged as a full 10-size Windows `.ico` (`16, 20, 24, 32, 40, 48, 64, 96, 128, 256 px`), high-DPI PNGs, and branded NSIS installer artwork.
- **Live Sync Progress & Cancel:** Real-time progress bar, current file path, throughput (`MB/s`), estimated time remaining (`ETA`), and graceful cancellation during sync execution.
- **GitHub Update Checker:** Automatic (configurable) and manual check against GitHub Releases with an in-app update banner and direct download link.
- **Multi-Provider Notifications:** Added **Windows Desktop Toasts**, **Gotify**, **Webhooks** (Generic JSON, Discord, Slack), and **Email (SMTP)** alongside `ntfy`, with granular per-event toggles and OS Credential Manager storage for tokens/passwords.
- **Embedded Inline Folder Explorer:** Browse drives, user folders, recent NAS paths, and subfolders directly inside the Create Sync Job wizard without opening a modal dialog first (OS dialog remains available).
- **In-App Version Browser:** Inspect archived `.synvero-versions/` files per job and restore any previous version with one click.
- **Selective Config Backup & Import:** Export or import everything (settings + jobs), jobs only, or settings only.
- **Single-Instance Lock & First-Run Onboarding:** Re-launching Synvero brings the running tray window to front; new installations greet users with a concise language/theme/autostart setup modal.
- **Upgraded Windows NSIS Installer:** Automatically closes any running Synvero instance (including System Tray) before upgrades/uninstalls, preserves data on updates, and prompts whether to keep or remove application data on uninstall.

### Changed
- **UI Redesign:** Harmonized Sky-Blue + Slate-Charcoal color palette matching the new logo, Windows-11-style Toggle Switches replacing checkboxes, 4-tab Settings layout (`General`, `Notifications`, `Backup & Import`, `Diagnostics`), cleaner scrollbar handling, Explorer shortcut buttons, Activity search/filters, and layout-stable German/English labels without line-wrap shifts.

## [0.4.0] - 2026-12-25

### Added
- **Two-Way Sync (3-Way Merge):** Full bidirectional synchronization using the SQLite baseline (`SyncMode::TwoWay`) to accurately propagate edits and deletions in both directions while detecting simultaneous changes and delete-vs-modify conflicts.
- **Configurable Conflict Policies:** Choose per job between `Manual` (Conflict Center), `KeepNewest`, `KeepSource`, `KeepTarget`, or `KeepBoth` (`.conflict-<timestamp>` copy preserved on both sides).
- **Conflict Center UI:** Dedicated `Conflicts` view with live sidebar badge count, source vs. target size/timestamp comparison, and one-click *Keep Source*, *Keep Target*, and *Keep Both* resolution actions.
- **SQLite `conflicts` Table:** Persistent tracking of unresolved conflicts per job with automatic cleanup on resolution or job deletion.

## [0.3.0] - 2026-12-25

### Added
- **Real-Time Sync & Automatic NAS Reconnect:** Background runtime manager with `notify` local file watching, configurable debounce, interval scheduling, and a persistent job state machine (`Watching` ⇄ `WaitingForTarget` with `5s → 15s → 30s → 60s` backoff) that automatically catches up once a NAS or USB drive reconnects.
- **System Tray & Background Operation:** Native tray icon with quick actions (*Show Synvero*, *Pause/Resume Background Sync*, *Quit*) and optional close-to-tray behavior so background jobs continue running when the window is closed.
- **Autostart on Login:** Optional start-with-OS support (Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` without admin rights; Linux `~/.config/autostart/synvero.desktop`), including optional start minimized to tray.
- **File Logging & Crash Reports:** Daily rotating log files (`logs/synvero.YYYY-MM-DD.log`) and a global panic hook writing crash reports (`logs/crash-*.log`) with version, OS, and backtrace. Diagnostics panel in Settings to inspect logs and crash reports.
- **Homelab `ntfy` Notifications:** Optional `ntfy` endpoint & topic configuration for sync errors, target-offline alerts, and completed runs.

### Changed
- Consolidated CI to run exclusively on `main` (eliminating duplicate tag runs) and publish GitHub Releases automatically with notes extracted from `CHANGELOG.md`.

## [0.2.0] - 2026-12-25

### Added
- Recycle Bin (`trash`) and retention-based file versioning (`.synvero-versions`, configurable max versions and max age in days) for overwritten and deleted files.
- Parallel file transfer worker pool (`1–16` workers) with shared bandwidth throttling (`KB/s`) and exponential retry backoff for locked files.
- Validated TOML configuration export/import in CLI and Settings UI.
- Virtualized dry-run preview list with path search and action filter chips.

## [0.1.0] - 2026-12-25

### Added
- Modular Rust workspace (`synvero-core`, `synvero-storage`, `synvero-state`, `synvero-engine`, `synvero-cli`, `xtask`, Tauri 2 desktop app).
- Deterministic `Probe → Scan → Plan → Execute` sync pipeline with `Update`, `Mirror`, `AddOnly`, and `Restore` modes.
- `.synvero-target` identity marker verification, atomic temp-file writes, mass-deletion safety guard, glob filters, and optional BLAKE3 content hashing.
- Portable (`portable.mode` → `./data`) and Installed (`%APPDATA%` / `%LOCALAPPDATA%`) Windows modes from a single build.
- React + TypeScript + Tailwind desktop UI with English/German localization and System/Light/Dark themes.
