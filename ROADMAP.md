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

### v0.5.0 & v0.5.1 — Redesign, Notifications, Installer & Micro-Interactions (Current)
- **Brand & Icons:** Frosted sky-blue & matte charcoal sync-arrows logo, full 10-size Windows `.ico` (`16..256px`), and branded NSIS installer artwork.
- **UI & Micro-Interactions Polish:** Sky-Blue + Slate-Charcoal palette, layout-stable English/German UI, 4-tab Settings, Windows-11 Toggle Switches with Toggle Squash, Tab Pill Glide, Hold-to-Confirm destructive actions, Origin-Aware Job Action Menu, Button-to-Progress live morph, Skeleton Handoff, and Expandable Search (`prefers-reduced-motion` aware).
- **Notifications & Update Checker:** GitHub Release update checker + Windows Desktop Toasts, `ntfy`, Gotify, Webhooks (JSON/Discord/Slack), and SMTP Email with OS Credential Manager storage.
- **Everyday Reliability:** Live sync progress (`MB/s`, `ETA`) & cancel, single-instance lock, In-App Version Browser, Inline Folder Explorer in Job Wizard, selective TOML export/import, first-run onboarding, and upgraded NSIS installer (auto-closes running tray app, preserves data on upgrade).

---

## Core Upcoming Features

### v0.6.0 — Flexible Scheduling, Smart Triggers, Rename Detection & Safeguards
- **Calendar Schedules:** Daily at `HH:MM`, specific weekdays (e.g. Mon–Fri), and specific days of the month (e.g. 1st & 15th) — alongside real-time watching and minute intervals.
- **Native Windows Hardware & System Triggers:**
  - Immediate reconnect (< 1 s) on USB drive arrival (`WM_DEVICECHANGE`), standby resume (`PBT_APMRESUMEAUTOMATIC`), and network interface changes.
  - Optional system triggers: **on login**, **workstation lock**, **system idle** (after X minutes), and **App-Exit Trigger** (run automatically when a specified app such as Thunderbird, KeePass, or Lightroom closes).
  - Optional deferral while CPU load is high or on battery power.
- **USB Volume-GUID / Volume-Label Binding:** Track external backup drives by unique Volume-GUID or label so changing drive letters (`E:` → `F:`) never breaks a job.
- **Rename & Move Detection:** Detect renamed/moved files and large directories via File-ID/size/mtime/hash heuristics so targets rename in place instead of delete + re-copy.
- **Pre- & Post-Sync Actions (Hooks):**
  - **Wake-on-LAN (WoL)** magic packet before syncing to a sleeping Homelab NAS (with configurable wait-until-online timeout).
  - Optional pre/post commands or scripts (configurable separately for success vs. error).
- **Operational Safeguards:**
  - **Minimum Free Disk Space Guard (`minDiskFree`) & Delete-before-Copy:** Verify available target space before writing and abort cleanly before a NAS or USB drive hits 0 bytes.
  - **Target Serialization / Locking:** Prevent concurrent jobs from hammering the same NAS share or drive simultaneously.
  - **Windows Long Paths (`> 260 chars`):** Transparent `\\?\` extended-length path handling.

### v0.7.0 — Staggered Versioning, Undo, Multi-Pair/Target & Headless Daemon
- **Staggered File Versioning (Syncthing-inspired):** Automatically thin old versions over time (fine-grained within the first hour/day → daily for 30 days → weekly thereafter) for months of protection with minimal disk footprint.
- **1-Click Run Undo & Per-File Preview Control:** Undo a completed sync run (or individual files) from `.synvero-versions/` + SQLite run history; selectively skip or execute individual items directly in the Preview drawer.
- **Multiple Folder Pairs & Multi-Target Jobs:**
  - Group multiple source/target folder pairs into a single job.
  - Fan out 1 source to 2–3 targets (e.g. `Documents` mirrored to both NAS and USB backup drive in one job).
- **Filter Upgrades:** `.synveroignore` support, negation rules (`!important.pdf`), and reusable filter presets (*Dev Projects*, *Windows Temp*, *Office Lockfiles*).
- **Dedicated Headless Background Daemon (`synvero-daemon`):** Split the background sync engine from the desktop UI over per-user Named Pipes / Unix Sockets for true 0 MB WebView2 RAM when the window is closed (~10–20 MB background footprint).

---

## Later Enhancements (v0.8.0 – v1.0.0+)

- **Custom Sync Rules:** Fine-grained per-event action matrix (*source-only*, *target-only*, *source-newer*, *target-newer*, *deleted*, *conflict*).
- **Symlink & Metadata Controls:** Choose whether to follow, copy as symlink, or ignore symbolic links; optional NTFS attributes/permissions preservation.
- **Path Macros & Environment Variables:** Support `%USERPROFILE%`, `%DATE%`, `%TIME%` in target paths for dated archive directories.
- **Optional Windows Service + VSS (Volume Shadow Copy):** Opt-in Windows Service mode for copying persistently locked files (e.g., Outlook PST, live databases).
- **Remote Storage Endpoints:** `SftpEndpoint` (SSH/key auth) and `WebDavEndpoint` (e.g., Nextcloud) plugged directly into the `synvero-storage::Endpoint` trait without modifying the core planner.
- **Block-Level Delta Sync:** Transfer only changed blocks for very large files (VM images, VeraCrypt containers, large databases).
- **Scale & Linux Desktop Packages:** Benchmarks and incremental scan optimizations for 500k–1M+ files, plus native Linux `.deb` / `AppImage` packages and `systemd` user service integration.
- **Statistics Dashboard:** Transferred volume charts, sync frequency history, and directory size distribution overview.
