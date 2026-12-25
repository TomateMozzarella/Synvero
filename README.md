# Synvero

**Synvero** is a fast, reliable, resource-friendly file synchronization application for Windows (with Linux portability built in from day one), written in **Rust** with a modern **Tauri 2 + React + TypeScript** desktop interface.

> **Status:** `v0.1.0` foundation — modular Rust sync core, deterministic `Probe → Scan → Plan → Execute` pipeline, SQLite baseline & history store, CLI, Tauri 2 desktop UI, and Windows CI (NSIS `.exe` installer + Portable `.zip`).

## Highlights

- **Safety-first design:**
  - Unreachable NAS shares or unplugged USB drives are never treated as empty folders.
  - Optional target identity verification (`.synvero-target` marker file) prevents syncing to the wrong drive or unmounted path.
  - Atomic file writes (`.synvero.tmp.<id>` → flush → timestamp → rename) prevent half-written files.
  - Configurable mass-deletion guard pauses execution if a sync plan exceeds safe deletion thresholds.
  - Dry-run preview uses the exact same `SyncPlan` that execution runs.
- **Portable & Installed Windows modes from one build:**
  - Place `portable.mode` next to `synvero.exe` → all config, SQLite state, and logs stay in `./data/`.
  - Standard installer (`Synvero_<version>_x64-setup.exe`) → config in `%APPDATA%\Synvero`, state/logs in `%LOCALAPPDATA%\Synvero`.
- **Clean Architecture:**
  - Pure I/O-free sync planner (`synvero-core`) with fast deterministic unit tests.
  - Abstracted storage layer (`synvero-storage`) ready for local drives, SMB/UNC shares, and future SFTP/WebDAV endpoints.
  - SQLite WAL baseline database (`synvero-state`) designed from v0.1 for future two-way sync and rename detection without schema rewrites.

## Development

### Prerequisites

- Rust stable (`1.80+`)
- Node.js (`20+`) and `npm`
- On Linux: `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`

### Common commands

```bash
# Run all Rust tests
cargo test --workspace

# Run Clippy with warnings as errors
cargo clippy --workspace --all-targets -- -D warnings

# Regenerate TypeScript IPC bindings
cargo run --manifest-path xtask/Cargo.toml -- generate-ipc

# Check frontend types & build
npm --prefix apps/desktop ci
npm --prefix apps/desktop run build

# Run CLI
cargo run -p synvero-cli -- --help
```

## Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md) — Crate boundaries, 4-phase pipeline, and invariants
- [ROADMAP.md](ROADMAP.md) — Milestones from v0.1 to v1.0
- [AGENTS.md](AGENTS.md) — Contributor & AI agent guidelines
