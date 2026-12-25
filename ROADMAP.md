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

## v0.5.0 — UX Polish, Live Progress, Update Checker & Everyday Quality-of-Life
- **Live Sync Progress & Cancel:** Real-time progress bar, current file, throughput (MB/s), remaining time (ETA), and graceful cancellation token.
- **GitHub Update Checker:** Opt-in/non-intrusive check against GitHub Releases (`TomateMozzarella/Synvero`) with in-app notification & changelog link when a newer version is available.
- **Single-Instance Lock:** Re-launching `synvero.exe` while already running in the tray focuses the existing window instead of spawning a second instance.
- **In-App Version Browser:** Browse `.synvero-versions/` directly inside Synvero and restore any archived version with one click.
- **Native Windows Toast Notifications:** Local desktop notifications for errors, conflicts, reconnects, and updates alongside `ntfy`.
- **Explorer Shortcuts & Activity Filtering:** One-click "Open log folder / source / target in Explorer" buttons, plus search & status filters in Activity History.
- **First-Run Onboarding Wizard:** Quick initial setup for language (EN/DE), theme (System/Dark/Light), and Autostart/Tray behavior.
- **UI Redesign Pass:** Comprehensive layout and visual polish based on real-world Windows 11 testing feedback.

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
