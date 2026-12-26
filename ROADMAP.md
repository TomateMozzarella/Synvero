# Synvero Roadmap

Synvero combines the best ideas from **FreeFileSync**, **PureSync**, and **Syncthing** into a fast, resource-friendly Rust + Tauri 2 application focused on reliable local, USB, and Homelab NAS synchronization — without bloat.

---

## Completed Milestones

### v0.1.0 — Foundation & First Safe Sync (Done)
- Modular Cargo workspace (`core`, `storage`, `state`, `engine`, `cli`, `desktop`, `xtask`)
- Portable (`portable.mode`) and Installed Windows path resolution
- SQLite WAL database with baseline table and run history
- Deterministic `Probe → Scan → Plan → Execute` pipeline
- Sync modes: **Update**, **Mirror**, **Add Only**, **Restore**
- Target identity marker (`.synvero-target`), atomic transfers, mass-deletion guard, glob filters, optional `BLAKE3` comparison
- Tauri 2 + React + TypeScript desktop UI (Dashboard, Job Wizard, Dry-Run Preview, Activity History, Settings, DE/EN, Dark/Light/System)
- Automated Windows & Linux CI building NSIS `.exe` installer and Portable `.zip`

### v0.2.0 — Versioning, Concurrency & Polish (Done)
- Recycle Bin (`trash`) & retention-based file versioning (`.synvero-versions`, max versions & max age days) for overwritten/deleted files
- Parallel file transfer worker pool (`1–16` workers) with shared configurable bandwidth throttling
- Per-file locked-file retry with exponential backoff and granular partial-failure reporting
- Validated TOML config import/export (CLI & Settings UI) and preview list with search & action filters

### v0.3.0 — Real-Time Sync, NAS Reconnect, Autostart, Tray & Diagnostics (Done)
- Background `RuntimeManager` with `notify` local file watcher, configurable debounce, and interval scheduling
- Persistent job state machine (`Watching` ⇄ `WaitingForTarget` with `5s → 15s → 30s → 60s` backoff) + automatic catch-up sync after NAS/USB reconnect
- Native System Tray with close-to-tray background operation and pause/resume controls
- Per-user OS autostart (Windows `HKCU\...\Run`, Linux `~/.config/autostart/synvero.desktop`) with optional start minimized
- Daily rotating file logging (`tracing-appender`), panic crash reports (`logs/crash-*.log`), diagnostics viewer, and Homelab `ntfy` notifications
- Main-only CI pipeline with automatic `CHANGELOG.md`-backed GitHub Releases on `[release]` commits

### v0.4.0 — Two-Way Sync & Conflict Center (Done)
- 3-way merge planner (`SyncMode::TwoWay`) using the SQLite baseline to propagate changes and deletions safely in both directions
- Configurable per-job conflict policies (`Manual`, `KeepNewest`, `KeepSource`, `KeepTarget`, `KeepBoth`)
- Persistent SQLite `conflicts` table and dedicated Conflict Center UI with one-click resolution (*Keep Source* / *Keep Target* / *Keep Both*)

### v0.5.0 & v0.5.1 — Redesign, Notifications, Installer & Micro-Interactions (Done)
- **Brand & Icons:** Frosted sky-blue & matte charcoal sync-arrows logo, full 10-size Windows `.ico` (`16..256px`), and branded NSIS installer artwork.
- **UI & Micro-Interactions Polish:** Sky-Blue + Slate-Charcoal palette, layout-stable English/German UI, 4-tab Settings, Windows-11 Toggle Switches with Toggle Squash, Tab Pill Glide, Hold-to-Confirm destructive actions, Origin-Aware Job Action Menu, Button-to-Progress live morph, Skeleton Handoff, and Expandable Search (`prefers-reduced-motion` aware).
- **Notifications & Update Checker:** GitHub Release update checker + Windows Desktop Toasts, `ntfy`, Gotify, Webhooks (JSON/Discord/Slack), and SMTP Email with OS Credential Manager storage.
- **Everyday Reliability:** Live sync progress (`MB/s`, `ETA`) & cancel, single-instance lock, In-App Version Browser, Inline Folder Explorer in Job Wizard, selective TOML export/import, first-run onboarding, and upgraded NSIS installer (auto-closes running tray app, preserves data on upgrade).

### v0.6.0 & v0.6.1 — Scheduling, Rename Detection, WoL Hooks & Liquid Glass Polish (Done)
- **Calendar Schedules & Standby Resume:** Daily at `HH:MM`, weekdays (`Mon–Sun`), days of the month, and standby catch-up triggers.
- **Rename & Move Detection:** In-place target rename (`ActionKind::RenameOnTarget`) instead of delete + re-copy.
- **Wake-on-LAN & Pre/Post/Error Hooks:** Magic-packet WoL before NAS sync plus pre-sync, post-sync, and on-error shell hooks.
- **Operational Safeguards:** Minimum free disk space check (`min_free_space_mb`), Delete-before-Copy ordering, per-target serialization locking, and `[VolumeLabel]\Subpath` drive resolution.
- **UI & Sizing Polish:** Subtle Liquid Glass theme, Windows taskbar icon fix, full-width Settings, native structured log viewer, and comfortable `h-10`/`text-sm` controls.

### v0.7.0 — Headless Daemon, Single-File Sync, Staggered Versioning & 1-Click Undo (Done)
- **Dedicated Headless Background Daemon (`synvero-daemon`):** Standalone Rust background daemon (`~10–20 MB RAM`) controlled over authenticated local loopback IPC, bundled in both the Windows NSIS installer and Portable ZIP for 0 MB WebView2 RAM when the window is closed.
- **Single-File Synchronization:** Synchronize individual files as well as full directories.
- **Staggered File Versioning:** Syncthing-inspired time-bucketed retention (`DeletionPolicy::StaggeredVersioning`) keeping hourly, daily, weekly, and monthly snapshots in `.synvero-versions/`.
- **1-Click Run Undo & Per-File Preview Selection:** Uncheck individual files in the Dry-Run Preview drawer to skip them and restore archived files from the last run with one click in Activity.
- **Filter Upgrades & Multi-Target Jobs:** Automatic `.synveroignore` support, `!pattern` negation exceptions, reusable filter presets (*Dev Projects*, *Windows Temp*, *Office Locks*), and optional *Additional Targets*.
- **Help & About Modal + Windows 11 DWM Titlebar:** Sidebar Help & About modal with safe `open_external_url` GitHub links and instant startup DWM dark/light titlebar matching the exact Synvero background color.

### v0.8.0 — Statistics, Custom Rules, Symlinks, Macros & Hardware Triggers (Done)
- **Statistics Dashboard:** Total transferred volume, success rate, 14-day daily volume chart, and per-job breakdown.
- **Custom Sync Rules (`SyncMode::Custom`):** Fine-grained per-event action matrix (*source-only*, *target-only*, *source-newer*, *target-newer*, *deleted-on-source*, *deleted-on-target*).
- **Symlink Controls & Path Macros:** `SymlinkPolicy` (`Ignore` / `Follow` / `CopyLink`) and `%USERPROFILE%`, `%DATE%`, `%TIME%`, `%COMPUTERNAME%` macro expansion.
- **Native Hardware & System Triggers:** Sub-second Windows drive-arrival detection, App-Exit process trigger, and Pause-on-Battery guard.
- **UX Polish:** Unified inline folder + file picker, automatic job naming, unified `h-10`/`text-sm` Wizard inputs, default-on background daemon controlled by a single toggle, blue Light-Mode tab pills, and single-language NSIS uninstall prompt.

### v0.9.0 — In-App Updater, Daemon Tray & Icon, WebDAV/SFTP, Delta Sync & Linux Packages (Current)
- **In-App Updater (SHA-256 Verified):** One-click *Update now* downloading from GitHub Releases, verifying `SHA256SUMS.txt`, and triggering silent NSIS upgrade (`/S`).
- **Daemon Tray & Branding:** Native Win32 System Tray icon owned by `synvero-daemon.exe` (~5 MB RAM), embedded `icon.ico` via `winresource`, direct daemon login autostart, and Synvero logo on `uninstall.exe`.
- **Remote Storage Endpoints:** Pure-Rust `WebDavEndpoint` (`webdavs://`) and OpenSSH-backed `SftpEndpoint` (`sftp://`) via `open_endpoint`.
- **Block-Level Delta Sync:** Fixed-block BLAKE3 delta engine (`synvero-engine::delta`) for large files.
- **Linux Packages:** Automated `.deb` & `.tar.gz` Linux releases with `packaging/linux/synvero-daemon.service` (`systemd --user`).

---

## Road to v1.0.0 (Stable)

- **Hardening & Stress Testing:** Large directory benchmarks (500k+ files), mid-transfer disconnect recovery, Two-Way conflict edge cases, and Windows long-path (`> 260 chars`) validation.
- **Optional Post-1.0:** Windows Service + VSS (Volume Shadow Copy) for persistently locked Outlook PST / database files.
