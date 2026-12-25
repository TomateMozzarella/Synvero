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

## v0.5.0 – v1.0.0 — Scale, Linux & Remote Endpoints
- Large directory benchmarks (500k–1M+ files) and incremental scanning optimizations
- Linux `systemd` user daemon, AppImage / `.deb` packaging
- Additional `Endpoint` implementations (`SftpEndpoint`, `WebDavEndpoint`)
