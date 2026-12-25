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

## v0.4.0 — Two-Way Sync & Conflict Center (Current)
- 3-way merge planner (`SyncMode::TwoWay`) using the SQLite baseline to propagate changes and deletions safely in both directions
- Configurable per-job conflict policies (`Manual`, `KeepNewest`, `KeepSource`, `KeepTarget`, `KeepBoth`)
- Persistent SQLite `conflicts` table and dedicated Conflict Center UI with one-click resolution (*Keep Source* / *Keep Target* / *Keep Both*)

## v0.5.0 — Redesign, UX Polish, Notifications, Installer & Quality-of-Life
- **Brand & Icons:**
  - Redesigned modern Synvero logo (SVG + high-res PNGs + multi-size BMP/PNG Windows `.ico` for `16..256px` so `.exe`, Taskbar, Tray, and Installer all display the icon crisply).
- **UI & Layout Redesign:**
  - Zero layout shifts when switching English ↔ German (fixed containers, no unintended line wraps).
  - Clean, scrollbar-free main screens (thin Windows-11-style scrollbars only inside large lists like Preview/Logs).
  - Settings organized into clean tabs (**General**, **Notifications**, **Backup & Import**, **Diagnostics**).
  - Modern Windows-11-style **Toggle Switches** replacing checkboxes everywhere.
  - Simpler, more intuitive **Create Sync Job** wizard with visual mode cards, embedded **inline Folder Explorer / Quick-Picker** (drives, user folders, recent NAS paths + optional OS dialog), automatic target-marker setup with plain-language explanation, and collapsible Advanced options.
- **Notifications & Update Checker:**
  - **GitHub Update Checker** against `TomateMozzarella/Synvero` releases with in-app notification & changelog link.
  - Multi-provider notifications: **Windows Toasts**, **ntfy**, **Gotify**, **Webhooks** (Discord/Slack/Home Assistant/Custom), and **Email (SMTP)** (passwords stored securely in OS Credential Manager, never in `config.toml`).
  - Granular notification triggers (errors, target offline/reconnected, conflicts, deletion guard, completed syncs, updates).
- **Live Sync, Reliability & Everyday Tools:**
  - **Live Sync Progress & Cancel:** Progress bar, active file, throughput (MB/s), ETA, and graceful cancel button.
  - **Single-Instance Lock:** Re-launching `synvero.exe` focuses the running tray instance instead of opening a second window.
  - **In-App Version Browser:** Browse `.synvero-versions/` and restore any archived file with one click.
  - **Selective Export & Import:** Export/import all settings + jobs, jobs only, or settings only with preview.
  - **Explorer Shortcuts, Activity Filtering & First-Run Onboarding.**
- **Upgraded Windows NSIS Setup Installer:**
  - Custom Synvero installer branding (icon, header, sidebar).
  - Automatically stops a running `synvero.exe` (including in System Tray) before upgrade/uninstall.
  - Preserves user data on upgrades and lets the user choose whether to keep or delete app data on uninstall.

## v0.6.0 — Smart Rename/Move Detection & Native Windows Hardware Events
- **Rename & Move Detection:** Detect renamed/moved files and large directories via File-ID/size/mtime/hash heuristics so targets rename in place instead of delete + re-copy.
- **Native Windows USB, Standby & Network Events:** Immediate reconnect triggers on `WM_DEVICECHANGE` (USB arrival), `PBT_APMRESUMEAUTOMATIC` (wake from sleep), and IP interface changes.
- **USB Volume-GUID Binding:** Track external backup drives by Volume-GUID / serial number so changing drive letters (`E:` → `F:`) never breaks a job.
- **Custom Sync Rules:** Fine-grained per-event rules (source-only, target-only, modified, deleted, conflict).

## v0.7.0 — Dedicated Headless Background Daemon (`synvero-daemon`)
- Split background runtime into a standalone `synvero-daemon` binary communicating over per-user Windows Named Pipes / Linux Unix Sockets.
- True 0 MB WebView2 RAM when the desktop window is closed (~10–20 MB background footprint).
- Optional Windows Service mode for **VSS (Volume Shadow Copy)** support to copy persistently locked files (e.g., Outlook PST, open databases).

## v0.8.0 – v1.0.0 — Scale, Linux Packages & Remote Endpoints
- Large directory benchmarks (500k–1M+ files) and incremental scanning optimizations.
- Linux desktop packaging (`.deb`, AppImage) and `systemd` user service integration.
- Additional `Endpoint` implementations (`SftpEndpoint`, `WebDavEndpoint`) without changing the core planner.
