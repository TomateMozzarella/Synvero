#!/usr/bin/env python3
"""Capture crisp README screenshots and an animated demo GIF directly from the built Synvero UI.

Usage:
    npm --prefix apps/desktop run build
    python3 scripts/capture-docs-media.py
"""

from __future__ import annotations

import functools
import http.server
import io
import os
import socketserver
import threading
import time
from pathlib import Path
from PIL import Image
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
DIST_DIR = ROOT / "apps" / "desktop" / "dist"
MEDIA_DIR = ROOT / "docs" / "media"

MOCK_INIT_SCRIPT = r"""
(() => {
  const now = Date.now();
  let callbacks = new Map();
  let nextCbId = 1;
  let eventListeners = new Map();

  let prefs = {
    language: "en",
    theme: "dark",
    onboarding_completed: true,
    check_updates_on_startup: true,
    start_on_boot: true,
    start_minimized_to_tray: false,
    close_to_tray: true,
    use_background_daemon: true,
    desktop_toasts: true,
    notification_events: {
      on_error: true,
      on_target_offline: true,
      on_target_reconnected: true,
      on_conflict: true,
      on_safety_blocked: true,
      on_sync_completed: false,
      on_update_available: true,
    },
    ntfy: {
      enabled: true,
      server_url: "https://ntfy.homelab.local",
      topic: "synvero-alerts",
      notify_on_error: true,
      notify_on_success: false,
    },
    gotify: {
      enabled: false,
      server_url: "https://gotify.homelab.local",
      priority: 5,
      token_configured: false,
    },
    webhook: {
      enabled: false,
      url: "",
      format: "discord",
    },
    email: {
      enabled: false,
      smtp_host: "smtp.fastmail.com",
      smtp_port: 587,
      username: "",
      from_address: "",
      to_address: "",
      use_starttls: true,
      password_configured: false,
    },
  };

  const baseTransfer = {
    concurrency: 4,
    bandwidth_limit_kbps: null,
    max_retries: 3,
    retry_delay_ms: 500,
  };

  const jobs = [
    {
      job: {
        id: "job-docs",
        name: "Documents → Home NAS",
        source: { path: "C:\\Users\\Alex\\Documents", expected_marker_id: null, require_marker: false },
        target: { path: "\\\\NAS\\Backups\\Documents", expected_marker_id: "nas-docs-01", require_marker: true },
        mode: "update",
        compare_method: "size_and_time",
        filters: { include_globs: [], exclude_globs: ["*.tmp", "~$*"] },
        deletion_guard: { enabled: true, max_delete_count: 50, max_delete_percent: 25 },
        deletion_policy: { policy: "versioning", folder_name: ".synvero-versions", max_versions: 10, max_age_days: 30 },
        transfer: baseTransfer,
        trigger: { kind: "realtime", debounce_secs: 5, fallback_scan_minutes: 30 },
        conflict_policy: "manual",
        timestamp_tolerance_secs: 2,
        enabled: true,
      },
      source_probe: { status: "ready", marker_id: null },
      target_probe: { status: "ready", marker_id: "nas-docs-01" },
      last_run: {
        id: "run-1",
        job_id: "job-docs",
        job_name: "Documents → Home NAS",
        mode: "update",
        started_at_ms: now - 180000,
        finished_at_ms: now - 172000,
        status: "succeeded",
        files_copied: 14,
        files_updated: 6,
        files_deleted: 0,
        bytes_transferred: 48234496,
        error_count: 0,
        message: null,
      },
      runtime: { job_id: "job-docs", phase: { phase: "watching" }, last_event_ms: now - 172000 },
      open_conflicts: 0,
    },
    {
      job: {
        id: "job-projects",
        name: "Projects ↔ Home NAS",
        source: { path: "D:\\Workspace\\Projects", expected_marker_id: null, require_marker: false },
        target: { path: "\\\\NAS\\Sync\\Projects", expected_marker_id: "nas-proj-02", require_marker: true },
        mode: "two_way",
        compare_method: "size_and_time",
        filters: { include_globs: [], exclude_globs: ["node_modules/**", "target/**"] },
        deletion_guard: { enabled: true, max_delete_count: 100, max_delete_percent: 20 },
        deletion_policy: { policy: "versioning", folder_name: ".synvero-versions", max_versions: 15, max_age_days: 60 },
        transfer: baseTransfer,
        trigger: { kind: "realtime", debounce_secs: 3, fallback_scan_minutes: 15 },
        conflict_policy: "manual",
        timestamp_tolerance_secs: 2,
        enabled: true,
      },
      source_probe: { status: "ready", marker_id: null },
      target_probe: { status: "target_unavailable", reason: "Network share unreachable" },
      last_run: {
        id: "run-2",
        job_id: "job-projects",
        job_name: "Projects ↔ Home NAS",
        mode: "two_way",
        started_at_ms: now - 2100000,
        finished_at_ms: now - 2085000,
        status: "succeeded",
        files_copied: 3,
        files_updated: 11,
        files_deleted: 1,
        bytes_transferred: 12451840,
        error_count: 0,
        message: null,
      },
      runtime: {
        job_id: "job-projects",
        phase: { phase: "waiting_for_target", retry_in_secs: 15, attempt: 2, reason: "NAS sleeping" },
        last_event_ms: now - 45000,
      },
      open_conflicts: 1,
    },
    {
      job: {
        id: "job-photos",
        name: "Photos → Backup HDD",
        source: { path: "D:\\Media\\Photos", expected_marker_id: null, require_marker: false },
        target: { path: "E:\\Backups\\Photos", expected_marker_id: "hdd-photos-03", require_marker: true },
        mode: "mirror",
        compare_method: "size_and_time",
        filters: { include_globs: [], exclude_globs: ["Thumbs.db"] },
        deletion_guard: { enabled: true, max_delete_count: 50, max_delete_percent: 15 },
        deletion_policy: { policy: "recycle_bin" },
        transfer: baseTransfer,
        trigger: { kind: "interval", every_minutes: 60 },
        conflict_policy: "keep_newest",
        timestamp_tolerance_secs: 2,
        enabled: true,
      },
      source_probe: { status: "ready", marker_id: null },
      target_probe: { status: "ready", marker_id: "hdd-photos-03" },
      last_run: {
        id: "run-3",
        job_id: "job-photos",
        job_name: "Photos → Backup HDD",
        mode: "mirror",
        started_at_ms: now - 4200000,
        finished_at_ms: now - 4120000,
        status: "succeeded",
        files_copied: 128,
        files_updated: 4,
        files_deleted: 2,
        bytes_transferred: 1932735283,
        error_count: 0,
        message: null,
      },
      runtime: { job_id: "job-photos", phase: { phase: "watching" }, last_event_ms: now - 4120000 },
      open_conflicts: 0,
    },
  ];

  const samplePlan = {
    job_id: "job-docs",
    mode: "update",
    generated_at_ms: now,
    items: [
      { relative_path: "Finance/2026-Q4-Report.xlsx", action: "update_target", source_size: 2457600, target_size: 2102400, source_modified_ms: now - 60000, target_modified_ms: now - 86400000, conflict_kind: null, reason: "Newer on source" },
      { relative_path: "Homelab/docker-compose.yml", action: "copy_to_target", source_size: 18432, target_size: null, source_modified_ms: now - 120000, target_modified_ms: null, conflict_kind: null, reason: "New file on source" },
      { relative_path: "Homelab/nginx-proxy.conf", action: "copy_to_target", source_size: 9216, target_size: null, source_modified_ms: now - 150000, target_modified_ms: null, conflict_kind: null, reason: "New file on source" },
      { relative_path: "Notes/Architecture-Plan.md", action: "update_target", source_size: 46080, target_size: 41984, source_modified_ms: now - 300000, target_modified_ms: now - 172800000, conflict_kind: null, reason: "Modified on source" },
      { relative_path: "Invoices/2026-12-Hosting.pdf", action: "copy_to_target", source_size: 384000, target_size: null, source_modified_ms: now - 480000, target_modified_ms: null, conflict_kind: null, reason: "New file on source" },
      { relative_path: "Archive/Old-Draft.docx", action: "delete_from_target", source_size: null, target_size: 128000, source_modified_ms: null, target_modified_ms: now - 604800000, conflict_kind: null, reason: "Removed on source" },
    ],
    summary: {
      total_actions: 6,
      files_to_copy: 3,
      files_to_update: 2,
      files_to_delete: 1,
      conflicts_detected: 0,
      bytes_to_transfer: 2915328,
      unchanged_files: 1482,
    },
    safety: { blocked: false, reasons: [], delete_count: 1, delete_percent: 0.1 },
  };

  const emit = (eventName, payload) => {
    const list = eventListeners.get(eventName) || [];
    for (const cbId of list) {
      const fn = callbacks.get(cbId);
      if (fn) fn({ event: eventName, id: cbId, payload });
    }
  };

  window.__TAURI_INTERNALS__ = {
    transformCallback: (fn, once) => {
      const id = nextCbId++;
      callbacks.set(id, (data) => {
        if (once) callbacks.delete(id);
        fn(data);
      });
      return id;
    },
    unregisterCallback: (id) => {
      callbacks.delete(id);
    },
    convertFileSrc: (path) => path,
    invoke: async (cmd, args = {}) => {
      if (cmd === "plugin:event|listen") {
        const list = eventListeners.get(args.event) || [];
        list.push(args.handler);
        eventListeners.set(args.event, list);
        return args.handler;
      }
      if (cmd === "plugin:event|unlisten") {
        return null;
      }
      switch (cmd) {
        case "get_app_info":
          return {
            version: "0.8.0",
            portable_mode: false,
            config_path: "C:\\Users\\Alex\\AppData\\Roaming\\Synvero\\config.toml",
            data_dir: "C:\\Users\\Alex\\AppData\\Local\\Synvero",
            logs_dir: "C:\\Users\\Alex\\AppData\\Local\\Synvero\\logs",
          };
        case "get_daemon_status":
          return {
            running: true,
            pid: 4812,
            uptime_secs: 7420,
            paused: false,
            active_jobs: 3,
          };
        case "get_statistics":
          return {
            total_runs: 42,
            succeeded_runs: 40,
            failed_runs: 2,
            total_files_copied: 1280,
            total_files_updated: 640,
            total_files_deleted: 45,
            total_bytes_transferred: 8_420_000_000,
            daily: [
              { date: "2026-12-20", runs: 5, files_synced: 120, bytes_transferred: 620_000_000 },
              { date: "2026-12-21", runs: 6, files_synced: 240, bytes_transferred: 1_150_000_000 },
              { date: "2026-12-22", runs: 4, files_synced: 90, bytes_transferred: 410_000_000 },
              { date: "2026-12-23", runs: 8, files_synced: 410, bytes_transferred: 2_300_000_000 },
              { date: "2026-12-24", runs: 5, files_synced: 180, bytes_transferred: 980_000_000 },
              { date: "2026-12-25", runs: 7, files_synced: 310, bytes_transferred: 1_540_000_000 },
              { date: "2026-12-26", runs: 7, files_synced: 295, bytes_transferred: 1_420_000_000 },
            ],
            by_job: [
              { job_id: "job-docs", job_name: "Documents → Home NAS", total_runs: 22, total_files: 920, total_bytes: 4_820_000_000, error_runs: 0 },
              { job_id: "job-projects", job_name: "Projects ↔ Home NAS", total_runs: 14, total_files: 680, total_bytes: 2_450_000_000, error_runs: 1 },
              { job_id: "job-photos", job_name: "Photos → USB Backup", total_runs: 6, total_files: 365, total_bytes: 1_150_000_000, error_runs: 1 },
            ],
          };
        case "get_preferences":
          return prefs;
        case "update_preferences":
          prefs = { ...prefs, ...args.prefs };
          return prefs;
        case "list_job_overviews":
          return jobs;
        case "list_runs":
          return jobs.map((j) => j.last_run).filter(Boolean);
        case "get_runtime_paused":
          return false;
        case "set_runtime_paused":
          return Boolean(args.paused);
        case "get_diagnostics":
          return {
            logs_dir: "C:\\Users\\Alex\\AppData\\Local\\Synvero\\logs",
            latest_log_file: "synvero.2026-12-26.log",
            crash_reports: [],
            recent_log_lines: [
              "2026-12-26T09:05:01Z INFO synvero_daemon: Listening on 127.0.0.1:49218 (3 active jobs)",
              "2026-12-26T09:05:09Z INFO synvero_engine::executor: Sync completed (20 files, 46.0 MB)",
              "2026-12-26T09:08:14Z WARN synvero_engine::runtime: Target \\\\NAS\\Sync\\Projects offline; retrying in 15s",
            ],
          };
        case "check_for_updates":
          return {
            current_version: "0.8.0",
            latest_version: "0.8.0",
            update_available: false,
            release_url: "https://github.com/TomateMozzarella/Synvero/releases/tag/v0.8.0",
            release_notes: "",
          };
        case "list_conflicts":
          return [
            {
              id: "conf-1",
              job_id: "job-projects",
              job_name: "Projects ↔ Home NAS",
              relative_path: "Synvero/config/settings.toml",
              kind: "both_modified",
              source_size: 4820,
              source_modified_ms: now - 300000,
              target_size: 4610,
              target_modified_ms: now - 420000,
              detected_at_ms: now - 120000,
            },
          ];
        case "preview_job":
          return samplePlan;
        case "execute_job": {
          const steps = [
            { completed: 1, total: 6, file: "Finance/2026-Q4-Report.xlsx", bps: 64 * 1024 * 1024, eta: 2 },
            { completed: 3, total: 6, file: "Homelab/docker-compose.yml", bps: 82 * 1024 * 1024, eta: 1 },
            { completed: 5, total: 6, file: "Invoices/2026-12-Hosting.pdf", bps: 91 * 1024 * 1024, eta: 1 },
            { completed: 6, total: 6, file: "Archive/Old-Draft.docx", bps: 94 * 1024 * 1024, eta: 0 },
          ];
          for (const s of steps) {
            emit("synvero://sync-progress", {
              job_id: args.jobId,
              current_file: s.file,
              completed_files: s.completed,
              total_files: s.total,
              bytes_transferred: s.completed * 500000,
              total_bytes: 3000000,
              bytes_per_sec: s.bps,
              eta_secs: s.eta,
            });
            await new Promise((r) => setTimeout(r, 340));
          }
          return { run: jobs[0].last_run, errors: [] };
        }
        case "cancel_job":
          return true;
        case "get_quick_folders":
          return [
            { label: "Documents", path: "C:\\Users\\Alex\\Documents", kind: "user" },
            { label: "Pictures", path: "C:\\Users\\Alex\\Pictures", kind: "user" },
            { label: "Desktop", path: "C:\\Users\\Alex\\Desktop", kind: "user" },
            { label: "Drive C:", path: "C:\\", kind: "drive" },
            { label: "Drive D:", path: "D:\\", kind: "drive" },
            { label: "Drive E: (Backup)", path: "E:\\", kind: "drive" },
            { label: "\\\\NAS\\Backups", path: "\\\\NAS\\Backups", kind: "recent" },
          ];
        case "list_subdirectories":
          return [
            { name: "Finance", path: args.path + "\\Finance" },
            { name: "Homelab", path: args.path + "\\Homelab" },
            { name: "Invoices", path: args.path + "\\Invoices" },
            { name: "Notes", path: args.path + "\\Notes" },
            { name: "Projects", path: args.path + "\\Projects" },
          ];
        case "list_archived_versions":
          return [
            {
              relative_path: "Finance/2026-Q4-Report.xlsx",
              archived_relative_path: ".synvero-versions/Finance/2026-Q4-Report.20261224-183012.xlsx",
              size: 2102400,
              archived_at_ms: now - 86400000,
            },
          ];
        default:
          return null;
      }
    },
  };
})();
"""


def start_static_server(directory: Path):
    class QuietHandler(http.server.SimpleHTTPRequestHandler):
        def log_message(self, format, *args):
            pass

    handler = functools.partial(QuietHandler, directory=str(directory))
    httpd = socketserver.TCPServer(("127.0.0.1", 0), handler)
    port = httpd.server_address[1]
    thread = threading.Thread(target=httpd.serve_forever, daemon=True)
    thread.start()
    return httpd, port


def capture_frame(page) -> Image.Image:
    raw = page.screenshot(type="png")
    return Image.open(io.BytesIO(raw)).convert("RGB")


def main() -> None:
    if not DIST_DIR.exists():
        raise SystemExit(f"Build frontend first: {DIST_DIR} not found")

    MEDIA_DIR.mkdir(parents=True, exist_ok=True)
    httpd, port = start_static_server(DIST_DIR)
    url = f"http://127.0.0.1:{port}/"

    try:
        with sync_playwright() as p:
            browser = p.chromium.launch(
                executable_path="/usr/bin/google-chrome",
                headless=True,
                args=["--no-sandbox", "--disable-dev-shm-usage", "--disable-gpu-compositing"],
            )

            # 1. High-DPI static screenshots (2x Retina)
            ctx = browser.new_context(
                viewport={"width": 1200, "height": 760},
                device_scale_factor=2,
                color_scheme="dark",
            )
            page = ctx.new_page()
            page.add_init_script(MOCK_INIT_SCRIPT)
            page.goto(url, wait_until="networkidle")
            page.wait_for_timeout(450)

            # Dashboard Dark
            page.screenshot(path=str(MEDIA_DIR / "dashboard-dark.png"))
            print("Saved dashboard-dark.png")

            # Preview Drawer
            page.get_by_role("button", name="Preview").first.click()
            page.wait_for_timeout(350)
            page.screenshot(path=str(MEDIA_DIR / "preview-drawer.png"))
            print("Saved preview-drawer.png")
            page.keyboard.press("Escape")
            page.get_by_role("button", name="Close").click()
            page.wait_for_timeout(200)

            # Job Wizard with Inline Folder Explorer
            page.get_by_role("button", name="New Job", exact=True).click()
            page.wait_for_timeout(350)
            page.screenshot(path=str(MEDIA_DIR / "job-wizard.png"))
            print("Saved job-wizard.png")
            page.get_by_role("button", name="Cancel", exact=True).click()
            page.wait_for_timeout(200)

            # Settings -> Notifications (Tab Pill Glide + Toggle Switches)
            page.get_by_role("button", name="Settings", exact=True).click()
            page.wait_for_timeout(250)
            page.get_by_role("button", name="Notifications", exact=True).click()
            page.wait_for_timeout(350)
            page.screenshot(path=str(MEDIA_DIR / "settings-notifications.png"))
            print("Saved settings-notifications.png")

            # Switch to Light Mode for dashboard-light.png
            page.get_by_role("button", name="General", exact=True).click()
            page.wait_for_timeout(200)
            page.get_by_role("button", name="Light", exact=True).click()
            page.wait_for_timeout(200)
            page.get_by_role("button", name="Overview", exact=True).click()
            page.wait_for_timeout(350)
            page.screenshot(path=str(MEDIA_DIR / "dashboard-light.png"))
            print("Saved dashboard-light.png")

            ctx.close()

            # 2. Smooth animated demo GIF (1040x660 @ 1x for crisp, lightweight GitHub playback)
            gif_ctx = browser.new_context(
                viewport={"width": 1040, "height": 660},
                device_scale_factor=1,
                color_scheme="dark",
            )
            gpage = gif_ctx.new_page()
            gpage.add_init_script(MOCK_INIT_SCRIPT)
            gpage.goto(url, wait_until="networkidle")
            gpage.wait_for_timeout(400)

            frames: list[Image.Image] = []
            durations: list[int] = []

            def snap(delay_ms: int, count: int = 1, step_ms: int = 90):
                for i in range(count):
                    frames.append(capture_frame(gpage))
                    durations.append(delay_ms if count == 1 else step_ms)
                    if i + 1 < count:
                        gpage.wait_for_timeout(step_ms)

            # Scene 1: Overview landing
            snap(1100)

            # Scene 2: Open origin-aware Job Action Menu
            gpage.locator("button[aria-expanded]").first.click()
            gpage.wait_for_timeout(220)
            snap(1000)
            gpage.keyboard.press("Escape")
            gpage.wait_for_timeout(150)

            # Scene 3: Click Sync -> Button-to-Progress live morph
            gpage.get_by_role("button", name="Sync", exact=True).first.click()
            for _ in range(11):
                gpage.wait_for_timeout(130)
                snap(140)
            gpage.wait_for_timeout(300)
            snap(700)

            # Scene 4: Open Preview Drawer & glide filter pills
            gpage.get_by_role("button", name="Preview", exact=True).first.click()
            gpage.wait_for_timeout(260)
            snap(950)
            gpage.get_by_role("button", name="New", exact=True).click()
            gpage.wait_for_timeout(260)
            snap(800)
            gpage.get_by_role("button", name="Close", exact=True).click()
            gpage.wait_for_timeout(200)

            # Scene 5: Activity tab -> Expandable Search + Tab Pill Glide
            gpage.get_by_role("button", name="Activity", exact=True).click()
            gpage.wait_for_timeout(250)
            snap(750)
            gpage.get_by_role("button", name="Succeeded", exact=True).click()
            gpage.wait_for_timeout(260)
            snap(750)

            # Scene 6: Settings -> Notifications Tab Pill Glide + Toggle Squash
            gpage.get_by_role("button", name="Settings", exact=True).click()
            gpage.wait_for_timeout(250)
            snap(700)
            gpage.get_by_role("button", name="Notifications", exact=True).click()
            gpage.wait_for_timeout(300)
            snap(950)
            gpage.get_by_role("button", name="Gotify", exact=True).click()
            gpage.wait_for_timeout(280)
            snap(950)

            # Quantize to 256-color adaptive palette for clean, compact GIF
            palette_frames = [
                f.quantize(colors=256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.FLOYDSTEINBERG)
                for f in frames
            ]
            gif_path = MEDIA_DIR / "synvero-demo.gif"
            palette_frames[0].save(
                gif_path,
                save_all=True,
                append_images=palette_frames[1:],
                duration=durations,
                loop=0,
                optimize=True,
            )
            size_kb = gif_path.stat().st_size / 1024
            print(f"Saved synvero-demo.gif ({len(frames)} frames, {size_kb:.1f} KB)")

            gif_ctx.close()
            browser.close()
    finally:
        httpd.shutdown()


if __name__ == "__main__":
    main()
