# Synvero: Contributor & Agent Instructions

## Architecture Rules

- **Keep `synvero-core` pure (zero filesystem or network I/O).** All planning, filtering, path normalization, and safety checks must remain deterministic and testable in-memory.
- **All storage access goes through `synvero-storage::Endpoint`.** Never scatter raw `std::fs` sync operations into the UI, CLI, or planner.
- **UI is a thin IPC client.** React/TypeScript (`apps/desktop`) renders state and invokes narrow typed Tauri commands. Never duplicate sync logic in TypeScript.
- **Regenerate IPC bindings after changing shared IPC types:**
  ```bash
  cargo run --manifest-path xtask/Cargo.toml -- generate-ipc
  ```
  CI verifies `--check` so Rust and TypeScript contracts cannot drift.

## Safety Invariants (Never Violate)

1. **Offline target ≠ empty folder.** If `Endpoint::probe()` fails or the expected target marker does not match, abort planning/execution immediately with a clear `TargetUnavailable` / `TargetIdentityMismatch` error. Never emit deletions for an unreachable target.
2. **Atomic writes only.** Always write to a temporary file (`.synvero.tmp.<uuid>`), sync/flush, apply timestamps, and atomically rename into place.
3. **Respect the deletion guard.** Plans exceeding configured deletion limits must be blocked until explicitly confirmed.
4. **Preserve user data.** Config saves must be atomic (temp file + rename). SQLite schema changes must use forward migrations.
5. **Portable vs. Installed parity.** All data path resolution must go through `synvero_state::AppPaths`.

## Quality & Verification

- Keep changes minimal, focused, and accompanied by unit or integration tests.
- Maintain English and German UI translations (`apps/desktop/src/i18n/`) and readable System/Dark/Light themes.
- **Keep `README.md`, `ROADMAP.md`, `CHANGELOG.md`, and visual media (`docs/media/`) up to date** whenever user-facing features or the desktop UI change. Regenerate screenshots and the demo GIF after UI changes with:
  ```bash
  npm --prefix apps/desktop run build
  python3 scripts/capture-docs-media.py
  ```
- Before finishing a change, run:
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo run --manifest-path xtask/Cargo.toml -- generate-ipc --check`
  - `npm --prefix apps/desktop run build`
