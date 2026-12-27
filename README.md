<div align="center">

<img src="apps/desktop/public/synvero-logo.png" alt="Synvero Logo" width="96" height="96" />

# Synvero

**Fast, reliable, resource-friendly file synchronization for Windows (with Linux portability built in).**
Built with **Rust**, **Tauri 2**, **React**, and **SQLite** — designed for Homelab NAS shares, external USB backup drives, and everyday local folders.

[![Latest Release](https://img.shields.io/github/v/release/TomateMozzarella/Synvero?style=flat-square&color=0284c7)](https://github.com/TomateMozzarella/Synvero/releases/latest)
[![CI & Windows Packages](https://github.com/TomateMozzarella/Synvero/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/TomateMozzarella/Synvero/actions/workflows/ci.yml)
[![Platform](https://img.shields.io/badge/platform-Windows%2011%20%7C%20Linux-1e293b?style=flat-square)](https://github.com/TomateMozzarella/Synvero/releases/latest)
[![License: GPL-3.0](https://img.shields.io/badge/license-GPL--3.0-10b981?style=flat-square)](LICENSE)

[**Download Latest Release (EXE & Portable ZIP)**](https://github.com/TomateMozzarella/Synvero/releases/latest) · [**Roadmap**](ROADMAP.md) · [**Changelog**](CHANGELOG.md) · [**Architecture**](ARCHITECTURE.md)

<br />

<img src="docs/media/synvero-demo.gif" alt="Synvero Live UI Demo" width="900" />

</div>

---

## Why Synvero?

Many classic sync tools silently disable real-time sync the moment a NAS goes to sleep, or risk deleting local files when an external USB drive is unplugged. **Synvero** is engineered from the ground up around two principles:

1. **Unreachable targets are never treated as empty folders.** If a NAS share or USB drive disappears, Synvero pauses safely, enters a stepped reconnect loop (`5s → 15s → 30s → 60s`), and automatically catches up the moment the target returns.
2. **Modern, calm, lightweight desktop UX.** Powered by a pure Rust sync core and SQLite WAL state — no bloat, instant dry-run previews, English & German UI, and native System Tray background operation.

---

## Screenshots

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/media/dashboard-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/media/dashboard-light.png" />
    <img alt="Synvero Overview Dashboard" src="docs/media/dashboard-dark.png" width="900" />
  </picture>
  <p><em>Overview Dashboard — automatically adapts to GitHub's Light &amp; Dark theme (just like Synvero's System / Dark / Light modes).</em></p>
</div>

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/media/preview-drawer.png" alt="Dry-Run Sync Preview Drawer" />
      <br />
      <strong>Dry-Run Preview</strong> — inspect every copy, update, and deletion before touching disk
    </td>
    <td width="50%" align="center">
      <img src="docs/media/job-wizard.png" alt="Create Sync Job Wizard with Inline Folder Explorer" />
      <br />
      <strong>Inline Folder Explorer</strong> — browse drives, user folders, and NAS shares right in the wizard
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/media/settings-notifications.png" alt="Multi-Provider Notifications Settings" />
      <br />
      <strong>Multi-Provider Alerts</strong> — Windows Toasts, ntfy, Gotify, Webhooks &amp; SMTP Email
    </td>
    <td width="50%" align="center">
      <img src="docs/media/dashboard-light.png" alt="Synvero Light Mode" />
      <br />
      <strong>Clean Light &amp; Dark Themes</strong> — Windows 11 inspired layout with English &amp; German UI
    </td>
  </tr>
</table>

---

## Features

| Category | Capabilities |
| :--- | :--- |
| **5 Sync Modes + Single-File** | **Update**, **Mirror**, **Two-Way** (3-way merge via SQLite baseline), **Add Only**, and **Restore** — for full folders or **individual files**, plus **Multi-Target** fan-out. |
| **Headless Daemon & NAS Reconnect** | Optional standalone **`synvero-daemon`** (`~10–20 MB RAM`, 0 MB WebView2 when closed), event-driven file watcher (`notify`), calendar schedules, standby catch-up, and stepped NAS/USB reconnect (`5s → 15s → 30s → 60s`). |
| **Safety-First Guardrails** | Target drive identity protection (`.synvero-target`), atomic writes, mass-deletion guard, `.synveroignore` + `!pattern` negation filters + presets, rename/move detection, min free disk space check, and optional `BLAKE3` hashing. |
| **Preview Control & 1-Click Undo** | Per-file checkboxes in the Dry-Run Preview drawer to skip specific items, **1-click Undo** in Activity, and a dedicated **Conflict Center** for Two-Way sync. |
| **Versioning & Recovery** | OS Recycle Bin, retention-based versioning, or **Staggered Versioning** (hourly/daily/weekly/monthly snapshots) in `.synvero-versions/` with an **In-App Version Browser**. |
| **Performance & Automation** | Parallel worker pool (`1–16`), bandwidth throttling (`KB/s`), locked-file retries, Wake-on-LAN, pre/post/on-error hooks, live progress (`MB/s` + `ETA`), and graceful cancel. |
| **Notifications & Updates** | Native **Windows Toasts**, **ntfy**, **Gotify**, **Webhooks** (Generic JSON, Discord, Slack), and **SMTP Email** (OS Credential Manager), plus automatic GitHub Release update checks. |
| **Desktop Polish** | Windows 11 DWM-matched Dark/Light titlebar, System Tray, single-instance lock, OS autostart, TOML export/import, Help & About modal, and daily rotating logs & crash reports. |

---

## Download & Installation

Pre-built Windows packages are published automatically on every release:

1. Open the [**GitHub Releases**](https://github.com/TomateMozzarella/Synvero/releases/latest) page.
2. Choose your preferred package:
   - **Windows Installer (`Synvero_<version>_x64-setup.exe`)** — Standard installation with Start Menu/Desktop shortcuts, automatic stop of running tray instances on upgrade, and optional data preservation on uninstall. Config lives in `%APPDATA%\Synvero`; SQLite database & logs live in `%LOCALAPPDATA%\Synvero`.
   - **Portable Archive (`Synvero-<version>-windows-x64-portable.zip`)** — Extract anywhere and run `synvero.exe`. Ships with `portable.mode` so all config, SQLite state, and logs stay cleanly inside `./data/`.

> **Note:** Synvero is open source and currently unsigned. On first launch, Windows SmartScreen may ask for confirmation (*More info → Run anyway*).

---

## Architecture

Synvero is structured as a modular Cargo workspace so the UI, CLI, and storage backends stay strictly decoupled from the sync engine:

```text
apps/desktop/          Tauri 2 + React + TypeScript + Tailwind CSS v4 desktop UI
crates/
  synvero-core/        Pure I/O-free 4-phase planner (Probe → Scan → Plan → Execute), filters & safety guard
  synvero-storage/     Storage Endpoint trait (Local/SMB, atomic writes, versioning, Recycle Bin)
  synvero-state/       Atomic TOML config, SQLite WAL baseline/runs/conflicts DB, portable paths, logs
  synvero-engine/      Parallel executor, throttler, real-time runtime manager, notifications, updater
  synvero-cli/         Headless CLI for scripting and automation
xtask/                 Rust → TypeScript IPC contract generator (`generate-ipc --check`)
```

---

## Development

### Prerequisites

- **Rust** stable (`1.80+`)
- **Node.js** (`20+`) and `npm`
- **Linux only:** `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`

### Common Commands

```bash
# Run all Rust unit & integration tests
cargo test --workspace

# Run Clippy with warnings treated as errors
cargo clippy --workspace --all-targets -- -D warnings

# Verify / regenerate TypeScript IPC bindings
cargo run --manifest-path xtask/Cargo.toml -- generate-ipc --check

# Type-check & build the desktop frontend
npm --prefix apps/desktop ci
npm --prefix apps/desktop run build

# Refresh README screenshots & demo GIF from the built UI
python3 scripts/capture-docs-media.py

# Run the CLI
cargo run -p synvero-cli -- --help
```

---

## Documentation

- [ROADMAP.md](ROADMAP.md) — Completed milestones & upcoming releases
- [CHANGELOG.md](CHANGELOG.md) — Version history and release notes
- [ARCHITECTURE.md](ARCHITECTURE.md) — Crate boundaries, 4-phase pipeline, and safety invariants
- [AGENTS.md](AGENTS.md) — Contributor & AI agent guidelines
