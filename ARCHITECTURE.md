# Synvero Architecture

Synvero is structured as a modular Cargo workspace so the sync engine, storage backends, persistence layer, CLI, future background daemon, and desktop UI evolve independently without rewrites.

## Crate Map

```text
crates/
├── synvero-core      Pure domain types, path normalization, glob filters, deletion guard, SyncPlanner (0 I/O)
├── synvero-storage   Endpoint trait, LocalEndpoint (Windows \\?\ long paths, target marker, atomic write), MockEndpoint
├── synvero-state     AppPaths (portable.mode vs installed), atomic TOML config store, SQLite WAL state DB
├── synvero-engine    Orchestrates Probe -> Scan -> Plan -> Execute, progress reporting, cancellation, retries
└── synvero-cli       Thin CLI wrapper over synvero-engine for scripting & verification

apps/
└── desktop           Tauri 2 shell + React/TypeScript/Tailwind UI communicating over narrow typed IPC

xtask/                Generates and verifies apps/desktop/src/lib/ipc.generated.ts from Rust types
```

*(Planned for v0.3: `crates/synvero-daemon` running headless over a per-user Windows Named Pipe / Linux Unix Socket so closing the desktop window drops WebView2 memory to zero.)*

## Deterministic 4-Phase Sync Pipeline

1. **Probe** (`Endpoint::probe`): Verifies target reachability, writeability (when needed), and optional `.synvero-target` marker identity. Failures stop immediately with `WaitingForTarget` / `TargetIdentityMismatch`.
2. **Scan** (`Endpoint::scan`): Collects normalized relative file metadata (`size`, `modified_ms`, optional `file_id`, optional `blake3` hash) while applying include/exclude rules and skipping `.synvero.tmp.*` artifacts.
3. **Plan** (`synvero_core::planner::build_plan`): Pure function taking `(job_config, source_snapshot, target_snapshot, baseline_snapshot)` and producing a `SyncPlan` with explicit `PlanAction` items and `SafetyAssessment`.
4. **Execute** (`synvero_engine::executor`): Executes approved actions with atomic temp-file replacement, timestamp preservation, locked-file retry, and per-file SQLite baseline updates for crash resumability.

## Portable vs. Installed Storage

- **Portable mode:** Detected when `portable.mode` exists next to the executable. All config, SQLite DB, and logs live in `<exe_dir>/data/`.
- **Installed mode:** Config in `%APPDATA%\Synvero` (or XDG config dir), SQLite DB & logs in `%LOCALAPPDATA%\Synvero` (or XDG data dir).
