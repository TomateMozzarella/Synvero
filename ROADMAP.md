# Synvero Roadmap

## v0.1.0 — Foundation & First Safe Sync (Done)
- Modular Cargo workspace (`core`, `storage`, `state`, `engine`, `cli`, `desktop`, `xtask`)
- Portable (`portable.mode`) and Installed Windows path resolution
- SQLite WAL database with baseline table and run history
- Deterministic `Probe → Scan → Plan → Execute` pipeline
- Sync modes: **Update**, **Mirror**, **Add Only**, **Restore**
- Target identity marker (`.synvero-target`), atomic transfers, mass-deletion guard, glob filters, optional `blake3` comparison
- Tauri 2 + React + TypeScript desktop UI (Dashboard, 4-step Job Wizard, Dry-Run Preview, Activity History, Settings, DE/EN, Dark/Light/System)
- Automated Windows & Linux CI building NSIS `.exe` installer and Portable `.zip`

## v0.2.0 — Versioning, Concurrency & Polish (Done)
- Recycle Bin (`trash`) & retention-based file versioning (`.synvero-versions`, max versions & max age days) for overwritten/deleted files
- Parallel file transfer worker pool (`1–16` workers) with shared configurable bandwidth throttling
- Per-file locked-file retry with exponential backoff and granular partial-failure reporting
- Validated TOML config import/export (CLI & Settings UI) and virtualized preview list with search & action filters

## v0.3.0 — Real-Time Sync, NAS Reconnect, Autostart, Tray & Diagnostics (Done)
- Background `RuntimeManager` with `notify` local file watcher, configurable debounce, and interval scheduling
- Persistent job state machine (`Watching` ⇄ `WaitingForTarget` with `5s → 15s → 30s → 60s` backoff) + automatic catch-up sync after NAS/USB reconnect
- Native System Tray with close-to-tray background operation and pause/resume controls
- Per-user OS autostart (Windows `HKCU\...\Run`, Linux `~/.config/autostart/synvero.desktop`) with optional start minimized
- Daily rotating file logging (`tracing-appender`), panic crash reports (`logs/crash-*.log`), diagnostics viewer, and Homelab `ntfy` notifications
- Main-only CI pipeline with automatic `CHANGELOG.md`-backed GitHub Releases on `[release]` commits

## v0.4.0 — Two-Way Sync & Conflict Center (Done)
- 3-way merge planner (`SyncMode::TwoWay`) using the SQLite baseline to propagate changes and deletions safely in both directions
- Configurable per-job conflict policies (`Manual`, `KeepNewest`, `KeepSource`, `KeepTarget`, `KeepBoth`)
- Persistent SQLite `conflicts` table and dedicated Conflict Center UI with one-click resolution (*Keep Source* / *Keep Target* / *Keep Both*)

## v0.5.0 & v0.5.1 — Redesign, Notifications, Installer & Micro-Interactions (Current)
- **Brand & Icons:** Frosted sky-blue & matte charcoal sync-arrows logo, full 10-size Windows `.ico` (`16..256px`), and branded NSIS installer artwork.
- **UI & Micro-Interactions Polish:** Sky-Blue + Slate-Charcoal palette, layout-stable English/German UI, 4-tab Settings, Windows-11 Toggle Switches with Toggle Squash, Tab Pill Glide, Hold-to-Confirm destructive actions, Origin-Aware Job Action Menu, Button-to-Progress live morph, Skeleton Handoff, and Expandable Search (`prefers-reduced-motion` aware).
- **Notifications & Update Checker:** GitHub Release update checker + Windows Desktop Toasts, `ntfy`, Gotify, Webhooks (JSON/Discord/Slack), and SMTP Email with OS Credential Manager storage.
- **Everyday Reliability:** Live sync progress (`MB/s`, `ETA`) & cancel, single-instance lock, In-App Version Browser, Inline Folder Explorer in Job Wizard, selective TOML export/import, first-run onboarding, and upgraded NSIS installer (auto-closes running tray app, preserves data on upgrade).

## v0.6.0 — Flexible Scheduling, System Triggers, Rename Detection & Undo
- **Calendar Schedules & Smart Triggers:**
  - Flexible calendar scheduling: daily at `HH:MM`, specific weekdays (e.g. Mon–Fri), or specific days of the month (e.g. 1st & 15th).
  - System & power triggers: run on **login**, **standby resume** (`PBT_APMRESUMEAUTOMATIC`), **workstation lock**, **system idle** (after X minutes), or **USB drive arrival** (`WM_DEVICECHANGE`) — with optional delay when CPU load is high or on battery power.
  - **App-Exit Trigger:** Automatically start a sync as soon as a specified application closes (e.g. Thunderbird, KeePass, Lightroom) to cleanly sync otherwise locked files.
- **USB Volume-GUID Binding:** Track external backup drives by Volume-GUID / serial number so changing drive letters (`E:` → `F:`) never breaks a job.
- **Rename & Move Detection:** Detect renamed/moved files and large directories via File-ID/size/mtime/hash heuristics so targets rename in place instead of delete + re-copy.
- **1-Click Run Undo & Per-File Preview Selection:** Undo a completed sync run (or individual files) using `.synvero-versions/` + SQLite run history; selectively skip or execute individual files directly inside the Preview drawer.
- **Pre- & Post-Sync Actions (Hooks):** Optional **Wake-on-LAN (WoL)** magic packet before syncing to a sleeping NAS, plus optional pre/post scripts or commands (separate hooks for success vs. error).

## v0.7.0 — Multi-Target Jobs, Custom Rules & Headless Daemon (`synvero-daemon`)
- **Multi-Target Jobs (1 Source → 2–3 Targets):** Mirror/update one source folder simultaneously to a local NAS and an external USB drive within a single job definition.
- **Custom Sync Rules:** Fine-grained per-event rules (source-only, target-only, modified, deleted, conflict).
- **Dedicated Headless Background Daemon (`synvero-daemon`):** Split background runtime into a standalone daemon over per-user Named Pipes / Unix Sockets for true 0 MB WebView2 RAM when the window is closed (~10–20 MB background footprint).
- **Optional Windows Service + VSS (Volume Shadow Copy):** Copy persistently locked files (e.g., Outlook PST, live databases) when running as an opt-in Windows Service.

## v0.8.0 – v1.0.0 — Scale, Linux Packages & Remote Endpoints
- Large directory benchmarks (500k–1M+ files) and incremental scanning optimizations.
- Linux desktop packaging (`.deb`, AppImage) and `systemd` user service integration.
- Additional `Endpoint` implementations (`SftpEndpoint`, `WebDavEndpoint`) without changing the core planner.
