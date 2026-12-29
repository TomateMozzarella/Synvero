import { useEffect, useRef, useState } from "react";
import {
  Bell,
  Download,
  ExternalLink,
  Eye,
  EyeOff,
  FileJson,
  FolderOpen,
  Lock,
  RefreshCw,
  Shield,
  Sliders,
  Upload,
} from "lucide-react";
import type {
  AppInfo,
  AppPreferences,
  ConfigExportScope,
  DaemonStatus,
  DiagnosticsSummary,
  UpdateCheckResult,
  WebhookFormat,
} from "../lib/ipc.generated";
import { api, formatBytes, type UpdateProgressEvent } from "../lib/api";
import { getTranslations } from "../i18n/translations";
import { SegmentedTabs } from "./SegmentedTabs";
import { Toggle } from "./Toggle";

interface Props {
  prefs: AppPreferences;
  appInfo: AppInfo | null;
  diagnostics: DiagnosticsSummary | null;
  updateInfo: UpdateCheckResult | null;
  checkingUpdate: boolean;
  installingUpdate: boolean;
  updateProgress: UpdateProgressEvent | null;
  onUpdatePrefs: (next: AppPreferences) => Promise<void>;
  onCheckUpdate: () => Promise<void>;
  onInstallUpdate: () => Promise<void>;
  onReloadAll: () => Promise<void>;
  onBanner: (info: string | null, error: string | null) => void;
}

type SettingsTab = "general" | "notifications" | "backup" | "diagnostics";
type ProviderTab = "desktop" | "ntfy" | "gotify" | "webhook" | "email";

export function SettingsView({
  prefs,
  appInfo,
  diagnostics,
  updateInfo,
  checkingUpdate,
  installingUpdate,
  updateProgress,
  onUpdatePrefs,
  onCheckUpdate,
  onInstallUpdate,
  onReloadAll,
  onBanner,
}: Props) {
  const t = getTranslations(prefs.language);
  const [subTab, setSubTab] = useState<SettingsTab>("general");
  const [providerTab, setProviderTab] = useState<ProviderTab>("desktop");
  const [includeJobs, setIncludeJobs] = useState(true);
  const [includeSettings, setIncludeSettings] = useState(true);
  const [backupPassphrase, setBackupPassphrase] = useState("");
  const [showPassphrase, setShowPassphrase] = useState(false);
  const [pendingEncryptedImport, setPendingEncryptedImport] = useState<{
    fileName: string;
    raw: string;
  } | null>(null);
  const [gotifyTokenInput, setGotifyTokenInput] = useState("");
  const [smtpPassInput, setSmtpPassInput] = useState("");
  const [daemonStatus, setDaemonStatus] = useState<DaemonStatus | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  const resolvedExportScope: ConfigExportScope =
    includeJobs && includeSettings
      ? "all"
      : includeJobs
        ? "jobs_only"
        : "preferences_only";

  const refreshDaemonStatus = async () => {
    try {
      const status = await api.getDaemonStatus();
      setDaemonStatus(status);
    } catch {
      setDaemonStatus(null);
    }
  };

  useEffect(() => {
    void refreshDaemonStatus();
  }, [prefs.use_background_daemon]);

  const handleToggleDaemonPref = async (enabled: boolean) => {
    await onUpdatePrefs({ ...prefs, use_background_daemon: enabled });
    await refreshDaemonStatus();
  };

  const handleSaveSecret = async (key: string, value: string, clear: () => void) => {
    onBanner(null, null);
    try {
      await api.setNotificationSecret(key, value);
      clear();
      await onReloadAll();
      onBanner(t.secretSaved, null);
    } catch (err) {
      onBanner(null, String(err));
    }
  };

  const handleTestProvider = async (provider: string) => {
    onBanner(null, null);
    try {
      await onUpdatePrefs(prefs);
      await api.testNotificationProvider(provider);
      onBanner(t.testSent, null);
    } catch (err) {
      onBanner(null, String(err));
    }
  };

  const handleExport = async () => {
    onBanner(null, null);
    if (!includeJobs && !includeSettings) return;
    const pw = backupPassphrase.trim();
    try {
      const data = await api.exportConfigToml(resolvedExportScope, pw || undefined);
      const stamp = new Date().toISOString().slice(0, 10);
      const blob = new Blob([data], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `synvero-backup-${stamp}.synvero`;
      a.click();
      URL.revokeObjectURL(url);
      if (pw) {
        onBanner(t.exportEncryptedSuccess, null);
      } else {
        onBanner(t.exportSuccess, null);
      }
    } catch (err) {
      onBanner(null, String(err));
    }
  };

  const handleImport = async (e: React.ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    onBanner(null, null);
    try {
      const raw = await file.text();
      const pw = backupPassphrase.trim();
      if (raw.trimStart().startsWith("SYNVERO-BACKUP-V1") && !pw) {
        setPendingEncryptedImport({ fileName: file.name, raw });
        return;
      }
      setPendingEncryptedImport(null);
      await api.importConfigToml(raw, resolvedExportScope, pw || undefined);
      await onReloadAll();
      onBanner(t.importSuccess, null);
    } catch (err) {
      onBanner(null, String(err));
    }
  };

  const handleDecryptImport = async () => {
    if (!pendingEncryptedImport) return;
    onBanner(null, null);
    try {
      await api.importConfigToml(
        pendingEncryptedImport.raw,
        resolvedExportScope,
        backupPassphrase.trim()
      );
      setPendingEncryptedImport(null);
      await onReloadAll();
      onBanner(t.importSuccess, null);
    } catch (err) {
      onBanner(null, String(err));
    }
  };

  const handleExportDiagnostics = () => {
    onBanner(null, null);
    const stamp = new Date().toISOString().slice(0, 10);
    const payload = {
      generated_at: new Date().toISOString(),
      app_info: appInfo,
      daemon_status: daemonStatus,
      crash_reports: diagnostics?.crash_reports ?? [],
      recent_log_lines: (diagnostics?.recent_log_lines ?? []).slice(-100),
    };
    const blob = new Blob([JSON.stringify(payload, null, 2)], {
      type: "application/json;charset=utf-8",
    });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `synvero-diagnostics-${stamp}.json`;
    a.click();
    URL.revokeObjectURL(url);
    onBanner(t.diagnosticsExported, null);
  };

  const tabs: [SettingsTab, string, typeof Sliders][] = [
    ["general", t.tabGeneral, Sliders],
    ["notifications", t.tabNotifications, Bell],
    ["backup", t.tabBackup, Download],
    ["diagnostics", t.tabDiagnostics, Shield],
  ];

  return (
    <div className="flex h-full flex-col gap-5">
      <div className="flex min-h-11 flex-wrap items-center justify-between gap-3">
        <h1 className="text-2xl font-semibold tracking-tight">{t.settingsTitle}</h1>
        <SegmentedTabs
          size="lg"
          value={subTab}
          onChange={setSubTab}
          items={tabs.map(([value, label, icon]) => ({ value, label, icon }))}
        />
      </div>

      {subTab === "general" && (
        <div className="grid w-full grid-cols-1 gap-4 lg:grid-cols-2">
          <div className="glass-card space-y-4 rounded-2xl p-5">
            <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
              {t.appearanceTitle}
            </div>
            <div className="flex items-center justify-between gap-3">
              <span className="text-sm font-medium">{t.language}</span>
              <SegmentedTabs
                value={prefs.language}
                onChange={(lang) => void onUpdatePrefs({ ...prefs, language: lang })}
                items={[
                  { value: "en", label: "English" },
                  { value: "de", label: "Deutsch" },
                ]}
              />
            </div>

            <div className="flex items-center justify-between gap-3">
              <span className="text-sm font-medium">{t.theme}</span>
              <SegmentedTabs
                value={prefs.theme}
                onChange={(theme) => void onUpdatePrefs({ ...prefs, theme })}
                items={[
                  { value: "system", label: t.themeSystem },
                  { value: "light", label: t.themeLight },
                  { value: "dark", label: t.themeDark },
                ]}
              />
            </div>

            <div className="border-t border-slate-200/70 pt-3.5 dark:border-white/[0.07]">
              <Toggle
                checked={prefs.reduce_motion}
                onChange={(v) => void onUpdatePrefs({ ...prefs, reduce_motion: v })}
                label={t.reduceMotion}
                description={t.reduceMotionHint}
              />
            </div>
          </div>

          <div className="glass-card space-y-4 rounded-2xl p-5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                {t.autostartTitle}
              </div>
              <span
                className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-xs font-medium ${
                  daemonStatus?.running
                    ? "bg-emerald-100 text-emerald-700 dark:bg-emerald-950/60 dark:text-emerald-300"
                    : "bg-slate-200/80 text-slate-600 dark:bg-slate-800 dark:text-slate-400"
                }`}
              >
                <span
                  className={`h-1.5 w-1.5 rounded-full ${
                    daemonStatus?.running ? "bg-emerald-500" : "bg-slate-400"
                  }`}
                />
                {daemonStatus?.running
                  ? `${t.daemonRunning}${
                      daemonStatus.memory_bytes
                        ? ` · ${(daemonStatus.memory_bytes / (1024 * 1024)).toFixed(1)} MiB`
                        : ""
                    }`
                  : t.daemonStopped}
              </span>
            </div>

            <Toggle
              checked={prefs.use_background_daemon}
              onChange={(v) => void handleToggleDaemonPref(v)}
              label={t.useBackgroundDaemon}
              description={t.daemonHint}
            />

            <Toggle
              checked={prefs.start_on_boot}
              onChange={(v) => void onUpdatePrefs({ ...prefs, start_on_boot: v })}
              label={t.startOnBoot}
            />

            {!prefs.use_background_daemon && (
              <>
                <Toggle
                  checked={prefs.start_minimized_to_tray}
                  onChange={(v) => void onUpdatePrefs({ ...prefs, start_minimized_to_tray: v })}
                  label={t.startMinimized}
                />
                <Toggle
                  checked={prefs.close_to_tray}
                  onChange={(v) => void onUpdatePrefs({ ...prefs, close_to_tray: v })}
                  label={t.closeToTray}
                />
              </>
            )}
          </div>

          <div className="glass-card space-y-3.5 rounded-2xl p-5 lg:col-span-2">
            <div className="flex items-center justify-between gap-3">
              <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
                {t.updatesTitle}
              </div>
              <button
                type="button"
                disabled={checkingUpdate}
                onClick={() => void onCheckUpdate()}
                className="glass-surface inline-flex h-10 items-center gap-1.5 rounded-xl px-4 text-sm font-medium hover:bg-white/90 disabled:opacity-40 dark:hover:bg-white/[0.1]"
              >
                <RefreshCw className={`h-4 w-4 ${checkingUpdate ? "animate-spin" : ""}`} />
                {t.checkNow}
              </button>
            </div>
            <Toggle
              checked={prefs.check_updates_on_startup}
              onChange={(v) => void onUpdatePrefs({ ...prefs, check_updates_on_startup: v })}
              label={t.checkUpdatesStartup}
              description={t.checkUpdatesHint}
            />
            {updateInfo && (
              <div className="space-y-2.5 rounded-xl bg-slate-100/70 px-3.5 py-2.5 text-xs dark:bg-white/[0.04]">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span>
                    {updateInfo.update_available
                      ? `${t.updateAvailable}: v${updateInfo.latest_version}`
                      : `${t.upToDate} (v${updateInfo.current_version})`}
                  </span>
                  {updateInfo.update_available && (
                    <div className="flex items-center gap-3">
                      <button
                        type="button"
                        disabled={installingUpdate}
                        onClick={() => void onInstallUpdate()}
                        className="inline-flex items-center gap-1.5 rounded-lg bg-sky-600 px-3 py-1.5 font-semibold text-white transition hover:bg-sky-500 disabled:opacity-50"
                      >
                        <Download className="h-3.5 w-3.5" />
                        {installingUpdate ? t.updatingNow : t.updateNow}
                      </button>
                      <button
                        type="button"
                        onClick={() => void api.openExternalUrl(updateInfo.release_url)}
                        className="inline-flex items-center gap-1 font-semibold text-sky-600 hover:underline dark:text-sky-400"
                      >
                        {t.downloadUpdate}
                        <ExternalLink className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  )}
                </div>
                {updateProgress && (
                  <div className="space-y-1">
                    <div className="flex items-center justify-between text-[11px] font-medium text-slate-600 dark:text-slate-300">
                      <span>
                        {updateProgress.phase === "verifying"
                          ? t.updatePhaseVerifying
                          : updateProgress.phase === "installing"
                            ? t.updatePhaseInstalling
                            : `${t.updatePhaseDownloading}${
                                updateProgress.total_bytes
                                  ? ` (${formatBytes(updateProgress.downloaded_bytes)} / ${formatBytes(updateProgress.total_bytes)})`
                                  : updateProgress.downloaded_bytes > 0
                                    ? ` (${formatBytes(updateProgress.downloaded_bytes)})`
                                    : "..."
                              }`}
                      </span>
                      <span>{updateProgress.percent}%</span>
                    </div>
                    <div className="h-2 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800">
                      <div
                        className="h-full rounded-full bg-sky-600 transition-all duration-150 dark:bg-sky-400"
                        style={{ width: `${Math.max(4, updateProgress.percent)}%` }}
                      />
                    </div>
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      )}

      {subTab === "notifications" && (
        <div className="grid w-full grid-cols-1 gap-4 lg:grid-cols-5">
          <div className="glass-card space-y-3 rounded-2xl p-5 lg:col-span-2">
            <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
              {t.notificationEvents}
            </div>
            <Toggle
              checked={prefs.notification_events.on_error}
              onChange={(v) =>
                void onUpdatePrefs({
                  ...prefs,
                  notification_events: { ...prefs.notification_events, on_error: v },
                })
              }
              label={t.evError}
            />
            <Toggle
              checked={prefs.notification_events.on_target_offline}
              onChange={(v) =>
                void onUpdatePrefs({
                  ...prefs,
                  notification_events: { ...prefs.notification_events, on_target_offline: v },
                })
              }
              label={t.evOffline}
            />
            <Toggle
              checked={prefs.notification_events.on_target_reconnected}
              onChange={(v) =>
                void onUpdatePrefs({
                  ...prefs,
                  notification_events: { ...prefs.notification_events, on_target_reconnected: v },
                })
              }
              label={t.evReconnected}
            />
            <Toggle
              checked={prefs.notification_events.on_conflict}
              onChange={(v) =>
                void onUpdatePrefs({
                  ...prefs,
                  notification_events: { ...prefs.notification_events, on_conflict: v },
                })
              }
              label={t.evConflict}
            />
            <Toggle
              checked={prefs.notification_events.on_safety_blocked}
              onChange={(v) =>
                void onUpdatePrefs({
                  ...prefs,
                  notification_events: { ...prefs.notification_events, on_safety_blocked: v },
                })
              }
              label={t.evSafety}
            />
            <Toggle
              checked={prefs.notification_events.on_sync_completed}
              onChange={(v) =>
                void onUpdatePrefs({
                  ...prefs,
                  notification_events: { ...prefs.notification_events, on_sync_completed: v },
                })
              }
              label={t.evCompleted}
            />
            <Toggle
              checked={prefs.notification_events.on_update_available}
              onChange={(v) =>
                void onUpdatePrefs({
                  ...prefs,
                  notification_events: { ...prefs.notification_events, on_update_available: v },
                })
              }
              label={t.evUpdate}
            />
          </div>

          <div className="glass-card space-y-4 rounded-2xl p-5 lg:col-span-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <SegmentedTabs
                variant="subtle"
                value={providerTab}
                onChange={setProviderTab}
                items={[
                  { value: "desktop", label: "Desktop" },
                  { value: "ntfy", label: "ntfy" },
                  { value: "gotify", label: "Gotify" },
                  { value: "webhook", label: "Webhook" },
                  { value: "email", label: "Email" },
                ]}
              />
              <button
                type="button"
                onClick={() => void handleTestProvider(providerTab)}
                className="inline-flex h-10 items-center rounded-xl bg-sky-600 px-4 text-sm font-medium text-white shadow-none transition duration-200 hover:bg-sky-500"
              >
                {t.sendTest}
              </button>
            </div>

            {providerTab === "desktop" && (
              <div className="space-y-3">
                <Toggle
                  checked={prefs.desktop_toasts}
                  onChange={(v) => void onUpdatePrefs({ ...prefs, desktop_toasts: v })}
                  label={t.desktopToasts}
                  description={t.desktopNotifDesc}
                />
              </div>
            )}

            {providerTab === "ntfy" && (
              <div className="space-y-3">
                <Toggle
                  checked={prefs.ntfy.enabled}
                  onChange={(v) =>
                    void onUpdatePrefs({ ...prefs, ntfy: { ...prefs.ntfy, enabled: v } })
                  }
                  label="ntfy"
                />
                <div className="grid grid-cols-2 gap-3">
                  <div>
                    <label className="mb-1 block text-xs text-slate-500">{t.ntfyServer}</label>
                    <input
                      value={prefs.ntfy.server_url}
                      onChange={(e) =>
                        void onUpdatePrefs({
                          ...prefs,
                          ntfy: { ...prefs.ntfy, server_url: e.target.value },
                        })
                      }
                      className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 font-mono text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-500">{t.ntfyTopic}</label>
                    <input
                      value={prefs.ntfy.topic}
                      onChange={(e) =>
                        void onUpdatePrefs({
                          ...prefs,
                          ntfy: { ...prefs.ntfy, topic: e.target.value },
                        })
                      }
                      placeholder="synvero-homelab"
                      className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 font-mono text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                </div>
              </div>
            )}

            {providerTab === "gotify" && (
              <div className="space-y-3">
                <Toggle
                  checked={prefs.gotify.enabled}
                  onChange={(v) =>
                    void onUpdatePrefs({ ...prefs, gotify: { ...prefs.gotify, enabled: v } })
                  }
                  label="Gotify"
                />
                <div className="grid grid-cols-3 gap-3">
                  <div className="col-span-2">
                    <label className="mb-1 block text-xs text-slate-500">{t.gotifyServer}</label>
                    <input
                      value={prefs.gotify.server_url}
                      onChange={(e) =>
                        void onUpdatePrefs({
                          ...prefs,
                          gotify: { ...prefs.gotify, server_url: e.target.value },
                        })
                      }
                      placeholder="https://gotify.homelab.local"
                      className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 font-mono text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-500">{t.gotifyPriority}</label>
                    <input
                      type="number"
                      min={1}
                      max={10}
                      value={prefs.gotify.priority}
                      onChange={(e) =>
                        void onUpdatePrefs({
                          ...prefs,
                          gotify: { ...prefs.gotify, priority: Number(e.target.value) || 5 },
                        })
                      }
                      className="w-full rounded-xl border border-slate-300 bg-white px-3 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                </div>
                <div>
                  <label className="mb-1 block text-xs text-slate-500">
                    {t.gotifyToken}{" "}
                    {prefs.gotify.token_configured && (
                      <span className="text-emerald-600 dark:text-emerald-400">
                        ({t.secretSaved})
                      </span>
                    )}
                  </label>
                  <div className="flex gap-2">
                    <input
                      type="password"
                      value={gotifyTokenInput}
                      onChange={(e) => setGotifyTokenInput(e.target.value)}
                      placeholder="Axxxxxxxx..."
                      className="flex-1 h-10 rounded-xl border border-slate-300 bg-white px-3.5 font-mono text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                    <button
                      type="button"
                      onClick={() =>
                        void handleSaveSecret("gotify_token", gotifyTokenInput, () =>
                          setGotifyTokenInput("")
                        )
                      }
                      className="inline-flex h-10 items-center rounded-xl bg-slate-900 px-4 text-sm font-medium text-white dark:bg-slate-100 dark:text-slate-900"
                    >
                      {t.saveSecret}
                    </button>
                  </div>
                </div>
              </div>
            )}

            {providerTab === "webhook" && (
              <div className="space-y-3">
                <Toggle
                  checked={prefs.webhook.enabled}
                  onChange={(v) =>
                    void onUpdatePrefs({ ...prefs, webhook: { ...prefs.webhook, enabled: v } })
                  }
                  label="Webhook"
                />
                <div>
                  <label className="mb-1 block text-xs text-slate-500">{t.webhookUrl}</label>
                  <input
                    value={prefs.webhook.url}
                    onChange={(e) =>
                      void onUpdatePrefs({
                        ...prefs,
                        webhook: { ...prefs.webhook, url: e.target.value },
                      })
                    }
                    placeholder="https://discord.com/api/webhooks/..."
                    className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 font-mono text-sm dark:border-slate-700 dark:bg-slate-950"
                  />
                </div>
                <div>
                  <label className="mb-1 block text-xs text-slate-500">{t.webhookFormat}</label>
                  <div className="flex gap-2">
                    {(["generic_json", "discord", "slack"] as WebhookFormat[]).map((fmt) => (
                      <button
                        key={fmt}
                        type="button"
                        onClick={() =>
                          void onUpdatePrefs({
                            ...prefs,
                            webhook: { ...prefs.webhook, format: fmt },
                          })
                        }
                        className={`rounded-lg px-3 py-1.5 text-xs font-medium ${
                          prefs.webhook.format === fmt
                            ? "bg-sky-600 text-white"
                            : "bg-slate-100 text-slate-700 dark:bg-slate-800 dark:text-slate-300"
                        }`}
                      >
                        {fmt}
                      </button>
                    ))}
                  </div>
                </div>
              </div>
            )}

            {providerTab === "email" && (
              <div className="space-y-3">
                <Toggle
                  checked={prefs.email.enabled}
                  onChange={(v) =>
                    void onUpdatePrefs({ ...prefs, email: { ...prefs.email, enabled: v } })
                  }
                  label="Email (SMTP)"
                />
                <div className="grid grid-cols-3 gap-2.5">
                  <div className="col-span-2">
                    <label className="mb-1 block text-xs text-slate-500">{t.smtpHost}</label>
                    <input
                      value={prefs.email.smtp_host}
                      onChange={(e) =>
                        void onUpdatePrefs({
                          ...prefs,
                          email: { ...prefs.email, smtp_host: e.target.value },
                        })
                      }
                      placeholder="smtp.example.com"
                      className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 font-mono text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-500">{t.smtpPort}</label>
                    <input
                      type="number"
                      value={prefs.email.smtp_port}
                      onChange={(e) =>
                        void onUpdatePrefs({
                          ...prefs,
                          email: { ...prefs.email, smtp_port: Number(e.target.value) || 587 },
                        })
                      }
                      className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-500">{t.smtpFrom}</label>
                    <input
                      value={prefs.email.from_address}
                      onChange={(e) =>
                        void onUpdatePrefs({
                          ...prefs,
                          email: { ...prefs.email, from_address: e.target.value },
                        })
                      }
                      className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-500">{t.smtpTo}</label>
                    <input
                      value={prefs.email.to_address}
                      onChange={(e) =>
                        void onUpdatePrefs({
                          ...prefs,
                          email: { ...prefs.email, to_address: e.target.value },
                        })
                      }
                      className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-xs text-slate-500">{t.smtpUser}</label>
                    <input
                      value={prefs.email.username}
                      onChange={(e) =>
                        void onUpdatePrefs({
                          ...prefs,
                          email: { ...prefs.email, username: e.target.value },
                        })
                      }
                      className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                </div>
                <div className="flex items-end gap-2">
                  <div className="flex-1">
                    <label className="mb-1 block text-xs text-slate-500">
                      {t.smtpPass}{" "}
                      {prefs.email.password_configured && (
                        <span className="text-emerald-600 dark:text-emerald-400">
                          ({t.secretSaved})
                        </span>
                      )}
                    </label>
                    <input
                      type="password"
                      value={smtpPassInput}
                      onChange={(e) => setSmtpPassInput(e.target.value)}
                      className="w-full h-10 rounded-xl border border-slate-300 bg-white px-3.5 font-mono text-sm dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                  <button
                    type="button"
                    onClick={() =>
                      void handleSaveSecret("smtp_password", smtpPassInput, () =>
                        setSmtpPassInput("")
                      )
                    }
                    className="inline-flex h-10 items-center rounded-xl bg-slate-900 px-4 text-sm font-medium text-white dark:bg-slate-100 dark:text-slate-900"
                  >
                    {t.saveSecret}
                  </button>
                </div>
                <Toggle
                  checked={prefs.email.use_starttls}
                  onChange={(v) =>
                    void onUpdatePrefs({ ...prefs, email: { ...prefs.email, use_starttls: v } })
                  }
                  label={t.smtpTls}
                />
              </div>
            )}
          </div>
        </div>
      )}

      {subTab === "backup" && (
        <div className="glass-card w-full space-y-5 rounded-2xl p-6">
          <div>
            <div className="text-base font-semibold">{t.exportCardTitle}</div>
            <p className="mt-1 text-sm text-slate-500 dark:text-slate-400">
              {t.exportCardDesc}
            </p>
          </div>

          <div className="divide-y divide-slate-200/70 rounded-xl border border-slate-200/80 bg-white/50 dark:divide-white/[0.07] dark:border-white/[0.08] dark:bg-white/[0.02]">
            <div className="px-4 py-3.5">
              <Toggle
                checked={includeJobs}
                onChange={setIncludeJobs}
                label={t.includeJobs}
              />
            </div>
            <div className="px-4 py-3.5">
              <Toggle
                checked={includeSettings}
                onChange={setIncludeSettings}
                label={t.includeSettings}
              />
            </div>
          </div>

          <div className="relative">
            <input
              type={showPassphrase ? "text" : "password"}
              value={backupPassphrase}
              onChange={(e) => setBackupPassphrase(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && pendingEncryptedImport && backupPassphrase.trim()) {
                  void handleDecryptImport();
                }
              }}
              placeholder={t.backupPasswordPlaceholder}
              className="h-10 w-full rounded-xl border border-slate-200/90 bg-white/80 pr-10 pl-3.5 text-sm text-slate-800 outline-none transition focus:border-sky-500 dark:border-white/[0.1] dark:bg-slate-900/70 dark:text-slate-100"
            />
            <button
              type="button"
              onClick={() => setShowPassphrase((v) => !v)}
              className="absolute top-1/2 right-2 flex h-7 w-7 -translate-y-1/2 items-center justify-center rounded-lg text-slate-400 transition-colors duration-200 hover:bg-slate-100 hover:text-slate-700 dark:hover:bg-white/10 dark:hover:text-white"
            >
              {showPassphrase ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
            </button>
          </div>

          {pendingEncryptedImport && (
            <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-sky-300/60 bg-sky-50/70 px-4 py-3 text-xs dark:border-sky-500/30 dark:bg-sky-950/30">
              <div className="flex min-w-0 items-center gap-2 text-sky-900 dark:text-sky-200">
                <Lock className="h-4 w-4 shrink-0 text-sky-600 dark:text-sky-400" />
                <span className="truncate font-medium">
                  {pendingEncryptedImport.fileName}: {t.backupPasswordRequired}
                </span>
              </div>
              <div className="flex items-center gap-2">
                <button
                  type="button"
                  disabled={!backupPassphrase.trim()}
                  onClick={() => void handleDecryptImport()}
                  className="inline-flex h-10 items-center gap-1.5 rounded-xl bg-sky-600 px-4 text-sm font-medium text-white transition hover:bg-sky-500 disabled:opacity-40"
                >
                  <Upload className="h-4 w-4" />
                  {t.backupDecryptImport}
                </button>
                <button
                  type="button"
                  onClick={() => setPendingEncryptedImport(null)}
                  className="inline-flex h-10 items-center rounded-xl px-3.5 text-sm font-medium text-slate-500 transition hover:bg-slate-200/60 dark:text-slate-400 dark:hover:bg-white/10"
                >
                  {t.cancel}
                </button>
              </div>
            </div>
          )}

          <div className="flex flex-wrap items-center gap-2.5 border-t border-slate-200/70 pt-4 dark:border-white/[0.07]">
            <button
              type="button"
              disabled={!includeJobs && !includeSettings}
              onClick={() => void handleExport()}
              className="inline-flex h-10 items-center gap-2 rounded-xl bg-sky-600 px-4 text-sm font-medium text-white shadow-none transition hover:bg-sky-500 disabled:opacity-40"
            >
              <Download className="h-4 w-4" />
              {t.exportConfig}
            </button>
            <button
              type="button"
              onClick={() => fileInputRef.current?.click()}
              className="glass-surface inline-flex h-10 items-center gap-2 rounded-xl px-4 text-sm font-medium hover:bg-white/90 dark:hover:bg-white/[0.1]"
            >
              <Upload className="h-4 w-4" />
              {t.importConfig}
            </button>
            <input
              ref={fileInputRef}
              type="file"
              accept=".synvero,.toml,text/plain"
              className="hidden"
              onChange={(e) => void handleImport(e)}
            />
          </div>
        </div>
      )}

      {subTab === "diagnostics" && (
        <div className="grid w-full grid-cols-1 gap-4">
          {appInfo && (
            <div className="glass-card space-y-4 rounded-2xl p-5 text-xs">
              <div className="flex flex-wrap items-center justify-between gap-4">
                <div className="space-y-1">
                  <div className="text-sm font-semibold">{t.storageInfo}</div>
                  <div>
                    <span className="text-slate-500 dark:text-slate-400">{t.modeLabel}: </span>
                    <span className="font-medium">
                      {appInfo.portable_mode ? t.modePortable : t.modeInstalled}
                    </span>
                  </div>
                  <div className="break-all font-mono text-[11px] text-slate-500 dark:text-slate-400">
                    {appInfo.config_path}
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={() => void api.openInExplorer(appInfo.logs_dir)}
                    className="glass-surface inline-flex h-10 items-center gap-2 rounded-xl px-4 text-sm font-medium hover:bg-white/90 dark:hover:bg-white/[0.1]"
                  >
                    <FolderOpen className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                    {t.openLogsFolder}
                  </button>
                  <button
                    type="button"
                    onClick={handleExportDiagnostics}
                    className="inline-flex h-10 items-center gap-2 rounded-xl bg-sky-600 px-4 text-sm font-medium text-white transition hover:bg-sky-500"
                  >
                    <FileJson className="h-4 w-4" />
                    {t.exportDiagnostics}
                  </button>
                </div>
              </div>

              <div className="grid grid-cols-2 gap-3 border-t border-slate-200/70 pt-4 lg:grid-cols-4 dark:border-white/[0.07]">
                <div className="rounded-xl border border-slate-200/80 bg-white/60 px-4 py-3 dark:border-white/[0.08] dark:bg-white/[0.03]">
                  <div className="text-xs text-slate-500 dark:text-slate-400">
                    {t.diagInstalledVersion}
                  </div>
                  <div className="mt-1 text-sm font-semibold">v{appInfo.version}</div>
                </div>
                <div className="rounded-xl border border-slate-200/80 bg-white/60 px-4 py-3 dark:border-white/[0.08] dark:bg-white/[0.03]">
                  <div className="text-xs text-slate-500 dark:text-slate-400">{t.diagPlatform}</div>
                  <div className="mt-1 text-sm font-semibold">{appInfo.platform}</div>
                </div>
                <div className="rounded-xl border border-slate-200/80 bg-white/60 px-4 py-3 dark:border-white/[0.08] dark:bg-white/[0.03]">
                  <div className="text-xs text-slate-500 dark:text-slate-400">
                    {t.diagDaemonRam}
                  </div>
                  <div className="mt-1 text-sm font-semibold">
                    {daemonStatus?.running && daemonStatus.memory_bytes
                      ? `${(daemonStatus.memory_bytes / (1024 * 1024)).toFixed(1)} MiB`
                      : "—"}
                  </div>
                </div>
                <div className="rounded-xl border border-slate-200/80 bg-white/60 px-4 py-3 dark:border-white/[0.08] dark:bg-white/[0.03]">
                  <div className="text-xs text-slate-500 dark:text-slate-400">
                    {t.diagDaemonUptime}
                  </div>
                  <div className="mt-1 text-sm font-semibold">
                    {daemonStatus?.running
                      ? formatUptime(daemonStatus.uptime_secs, prefs.language)
                      : "—"}
                  </div>
                </div>
              </div>
            </div>
          )}

          {diagnostics && (
            <div className="glass-card space-y-3 rounded-2xl p-5 text-xs">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="space-y-0.5">
                  <div className="text-sm font-semibold">{t.liveLogsTitle}</div>
                  <div>
                    <span className="text-slate-500 dark:text-slate-400">{t.crashReports}: </span>
                    <span className="font-mono">
                      {diagnostics.crash_reports.length > 0
                        ? diagnostics.crash_reports.join(", ")
                        : t.noCrashReports}
                    </span>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={() => void onReloadAll()}
                  className="glass-surface inline-flex h-10 items-center gap-2 rounded-xl px-4 text-sm font-medium hover:bg-white/90 dark:hover:bg-white/[0.1]"
                >
                  <RefreshCw className="h-4 w-4 text-sky-600 dark:text-sky-400" />
                  {t.refresh}
                </button>
              </div>
              <div className="thin-scroll max-h-64 divide-y divide-slate-200/60 overflow-auto rounded-xl border border-slate-200/70 bg-slate-50/70 dark:divide-white/[0.06] dark:border-white/[0.07] dark:bg-white/[0.025]">
                {diagnostics.recent_log_lines.length === 0 ? (
                  <div className="px-4 py-6 text-center text-slate-500 dark:text-slate-400">
                    (no log lines yet)
                  </div>
                ) : (
                  diagnostics.recent_log_lines.map((line, idx) => {
                    const parsed = parseLogLine(line);
                    const badgeClass =
                      parsed.level === "ERROR"
                        ? "bg-rose-500/15 text-rose-700 dark:text-rose-300"
                        : parsed.level === "WARN"
                          ? "bg-amber-500/15 text-amber-800 dark:text-amber-300"
                          : parsed.level === "INFO"
                            ? "bg-sky-500/15 text-sky-700 dark:text-sky-300"
                            : "bg-slate-500/15 text-slate-600 dark:text-slate-300";
                    return (
                      <div
                        key={idx}
                        className="flex items-baseline gap-2.5 px-3.5 py-2 transition-colors hover:bg-slate-900/[0.025] dark:hover:bg-white/[0.03]"
                      >
                        {parsed.timestamp && (
                          <span className="shrink-0 font-mono text-[11px] text-slate-400 dark:text-slate-500">
                            {parsed.timestamp}
                          </span>
                        )}
                        {parsed.level && (
                          <span
                            className={`shrink-0 rounded-md px-1.5 py-0.5 text-[10px] font-semibold uppercase tracking-wide ${badgeClass}`}
                          >
                            {parsed.level}
                          </span>
                        )}
                        {parsed.target && (
                          <span className="hidden shrink-0 font-mono text-[11px] text-slate-500 sm:inline dark:text-slate-400">
                            {parsed.target}
                          </span>
                        )}
                        <span className="min-w-0 flex-1 break-words text-slate-800 dark:text-slate-200">
                          {parsed.message}
                        </span>
                      </div>
                    );
                  })
                )}
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function parseLogLine(line: string): {
  timestamp: string | null;
  level: string | null;
  target: string | null;
  message: string;
} {
  const m = line.match(
    /^(\d{4}-\d{2}-\d{2}T(\d{2}:\d{2}:\d{2})(?:\.\d+)?Z?)\s+(TRACE|DEBUG|INFO|WARN|ERROR)\s+([^:]+):\s*(.*)$/
  );
  if (m) {
    const shortTarget = m[4].split("::").pop() ?? m[4];
    return {
      timestamp: m[2],
      level: m[3],
      target: shortTarget,
      message: m[5],
    };
  }
  return { timestamp: null, level: null, target: null, message: line };
}

function formatUptime(secs: number, lang: "en" | "de"): string {
  if (secs < 60) return "< 1m";
  const totalMins = Math.floor(secs / 60);
  const days = Math.floor(totalMins / (60 * 24));
  const hours = Math.floor((totalMins % (60 * 24)) / 60);
  const mins = totalMins % 60;
  const hLabel = lang === "de" ? "Std" : "h";
  const dLabel = lang === "de" ? "T" : "d";
  if (days > 0) return `${days}${dLabel} ${hours} ${hLabel}`;
  if (hours > 0) return `${hours} ${hLabel} ${mins}m`;
  return `${mins}m`;
}
