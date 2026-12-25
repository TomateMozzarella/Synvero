import { useRef, useState } from "react";
import {
  Bell,
  Download,
  ExternalLink,
  FolderOpen,
  RefreshCw,
  Shield,
  Sliders,
  Upload,
} from "lucide-react";
import type {
  AppInfo,
  AppPreferences,
  ConfigExportScope,
  DiagnosticsSummary,
  UpdateCheckResult,
  WebhookFormat,
} from "../lib/ipc.generated";
import { api } from "../lib/api";
import { getTranslations } from "../i18n/translations";
import { Toggle } from "./Toggle";

interface Props {
  prefs: AppPreferences;
  appInfo: AppInfo | null;
  diagnostics: DiagnosticsSummary | null;
  updateInfo: UpdateCheckResult | null;
  checkingUpdate: boolean;
  onUpdatePrefs: (next: AppPreferences) => Promise<void>;
  onCheckUpdate: () => Promise<void>;
  onReloadAll: () => Promise<void>;
  onBanner: (info: string | null, error: string | null) => void;
}

type SettingsTab = "general" | "notifications" | "backup" | "diagnostics";
type ProviderTab = "ntfy" | "gotify" | "webhook" | "email";

export function SettingsView({
  prefs,
  appInfo,
  diagnostics,
  updateInfo,
  checkingUpdate,
  onUpdatePrefs,
  onCheckUpdate,
  onReloadAll,
  onBanner,
}: Props) {
  const t = getTranslations(prefs.language);
  const [subTab, setSubTab] = useState<SettingsTab>("general");
  const [providerTab, setProviderTab] = useState<ProviderTab>("ntfy");
  const [exportScope, setExportScope] = useState<ConfigExportScope>("all");
  const [gotifyTokenInput, setGotifyTokenInput] = useState("");
  const [smtpPassInput, setSmtpPassInput] = useState("");
  const fileInputRef = useRef<HTMLInputElement | null>(null);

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
    try {
      const toml = await api.exportConfigToml(exportScope);
      const blob = new Blob([toml], { type: "text/plain;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `synvero-${exportScope}.toml`;
      a.click();
      URL.revokeObjectURL(url);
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
      await api.importConfigToml(raw, exportScope);
      await onReloadAll();
      onBanner(t.importSuccess, null);
    } catch (err) {
      onBanner(null, String(err));
    }
  };

  const tabs: [SettingsTab, string, typeof Sliders][] = [
    ["general", t.tabGeneral, Sliders],
    ["notifications", t.tabNotifications, Bell],
    ["backup", t.tabBackup, Download],
    ["diagnostics", t.tabDiagnostics, Shield],
  ];

  return (
    <div className="flex h-full flex-col gap-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="text-2xl font-semibold tracking-tight">{t.settingsTitle}</h1>
        <div className="inline-flex rounded-xl border border-slate-200 bg-white p-1 dark:border-slate-800 dark:bg-slate-900">
          {tabs.map(([key, label, Icon]) => (
            <button
              key={key}
              type="button"
              onClick={() => setSubTab(key)}
              className={`inline-flex items-center gap-1.5 whitespace-nowrap rounded-lg px-3.5 py-1.5 text-xs font-medium transition ${
                subTab === key
                  ? "bg-slate-900 text-white dark:bg-sky-600"
                  : "text-slate-600 hover:text-slate-900 dark:text-slate-300 dark:hover:text-white"
              }`}
            >
              <Icon className="h-3.5 w-3.5" />
              {label}
            </button>
          ))}
        </div>
      </div>

      {subTab === "general" && (
        <div className="grid max-w-4xl grid-cols-1 gap-4 lg:grid-cols-2">
          <div className="space-y-4 rounded-2xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
            <div className="flex items-center justify-between gap-2">
              <span className="text-sm font-medium">{t.language}</span>
              <div className="flex gap-1.5">
                {(["en", "de"] as const).map((lang) => (
                  <button
                    key={lang}
                    type="button"
                    onClick={() => void onUpdatePrefs({ ...prefs, language: lang })}
                    className={`rounded-lg px-3 py-1.5 text-xs font-medium transition ${
                      prefs.language === lang
                        ? "bg-sky-600 text-white"
                        : "bg-slate-100 text-slate-700 dark:bg-slate-800 dark:text-slate-300"
                    }`}
                  >
                    {lang === "en" ? "English" : "Deutsch"}
                  </button>
                ))}
              </div>
            </div>

            <div className="flex items-center justify-between gap-2">
              <span className="text-sm font-medium">{t.theme}</span>
              <div className="flex gap-1.5">
                {(
                  [
                    ["system", t.themeSystem],
                    ["light", t.themeLight],
                    ["dark", t.themeDark],
                  ] as const
                ).map(([value, label]) => (
                  <button
                    key={value}
                    type="button"
                    onClick={() => void onUpdatePrefs({ ...prefs, theme: value })}
                    className={`rounded-lg px-3 py-1.5 text-xs font-medium transition ${
                      prefs.theme === value
                        ? "bg-sky-600 text-white"
                        : "bg-slate-100 text-slate-700 dark:bg-slate-800 dark:text-slate-300"
                    }`}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
          </div>

          <div className="space-y-3.5 rounded-2xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900">
            <div className="text-xs font-semibold uppercase tracking-wide text-slate-500">
              {t.autostartTitle}
            </div>
            <Toggle
              checked={prefs.start_on_boot}
              onChange={(v) => void onUpdatePrefs({ ...prefs, start_on_boot: v })}
              label={t.startOnBoot}
            />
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
          </div>

          <div className="space-y-3.5 rounded-2xl border border-slate-200 bg-white p-5 lg:col-span-2 dark:border-slate-800 dark:bg-slate-900">
            <div className="flex items-center justify-between">
              <div className="text-xs font-semibold uppercase tracking-wide text-slate-500">
                {t.updatesTitle}
              </div>
              <button
                type="button"
                disabled={checkingUpdate}
                onClick={() => void onCheckUpdate()}
                className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 px-3 py-1.5 text-xs font-medium hover:bg-slate-50 disabled:opacity-40 dark:border-slate-700 dark:hover:bg-slate-800"
              >
                <RefreshCw className={`h-3.5 w-3.5 ${checkingUpdate ? "animate-spin" : ""}`} />
                {t.checkNow}
              </button>
            </div>
            <Toggle
              checked={prefs.check_updates_on_startup}
              onChange={(v) => void onUpdatePrefs({ ...prefs, check_updates_on_startup: v })}
              label={t.checkUpdatesStartup}
            />
            {updateInfo && (
              <div className="flex items-center justify-between rounded-xl bg-slate-50 px-3.5 py-2.5 text-xs dark:bg-slate-950/60">
                <span>
                  {updateInfo.update_available
                    ? `${t.updateAvailable}: v${updateInfo.latest_version}`
                    : `${t.upToDate} (v${updateInfo.current_version})`}
                </span>
                {updateInfo.update_available && (
                  <a
                    href={updateInfo.release_url}
                    target="_blank"
                    rel="noreferrer"
                    className="inline-flex items-center gap-1 font-semibold text-sky-600 hover:underline dark:text-sky-400"
                  >
                    {t.downloadUpdate}
                    <ExternalLink className="h-3.5 w-3.5" />
                  </a>
                )}
              </div>
            )}
          </div>
        </div>
      )}

      {subTab === "notifications" && (
        <div className="grid max-w-4xl grid-cols-1 gap-4 lg:grid-cols-5">
          <div className="space-y-3 rounded-2xl border border-slate-200 bg-white p-5 lg:col-span-2 dark:border-slate-800 dark:bg-slate-900">
            <div className="flex items-center justify-between">
              <div className="text-xs font-semibold uppercase tracking-wide text-slate-500">
                {t.notificationEvents}
              </div>
              <button
                type="button"
                onClick={() => void handleTestProvider("desktop")}
                className="rounded-lg border border-slate-200 px-2.5 py-1 text-[11px] font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
              >
                Toast Test
              </button>
            </div>
            <Toggle
              checked={prefs.desktop_toasts}
              onChange={(v) => void onUpdatePrefs({ ...prefs, desktop_toasts: v })}
              label={t.desktopToasts}
            />
            <div className="border-t border-slate-100 pt-2.5 dark:border-slate-800" />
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

          <div className="space-y-4 rounded-2xl border border-slate-200 bg-white p-5 lg:col-span-3 dark:border-slate-800 dark:bg-slate-900">
            <div className="flex items-center justify-between gap-2">
              <div className="inline-flex rounded-xl bg-slate-100 p-1 dark:bg-slate-800">
                {(["ntfy", "gotify", "webhook", "email"] as const).map((p) => (
                  <button
                    key={p}
                    type="button"
                    onClick={() => setProviderTab(p)}
                    className={`rounded-lg px-3 py-1 text-xs font-medium capitalize transition ${
                      providerTab === p
                        ? "bg-white text-slate-900 shadow-2xs dark:bg-slate-900 dark:text-white"
                        : "text-slate-600 dark:text-slate-400"
                    }`}
                  >
                    {p}
                  </button>
                ))}
              </div>
              <button
                type="button"
                onClick={() => void handleTestProvider(providerTab)}
                className="rounded-lg bg-sky-600 px-3 py-1.5 text-xs font-medium text-white hover:bg-sky-500"
              >
                {t.sendTest}
              </button>
            </div>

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
                      className="w-full rounded-xl border border-slate-300 bg-white px-3 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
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
                      className="w-full rounded-xl border border-slate-300 bg-white px-3 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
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
                      className="w-full rounded-xl border border-slate-300 bg-white px-3 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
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
                      className="flex-1 rounded-xl border border-slate-300 bg-white px-3 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
                    />
                    <button
                      type="button"
                      onClick={() =>
                        void handleSaveSecret("gotify_token", gotifyTokenInput, () =>
                          setGotifyTokenInput("")
                        )
                      }
                      className="rounded-xl bg-slate-900 px-3 py-1.5 text-xs font-medium text-white dark:bg-slate-100 dark:text-slate-900"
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
                    className="w-full rounded-xl border border-slate-300 bg-white px-3 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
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
                      className="w-full rounded-xl border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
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
                      className="w-full rounded-xl border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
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
                      className="w-full rounded-xl border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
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
                      className="w-full rounded-xl border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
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
                      className="w-full rounded-xl border border-slate-300 bg-white px-2.5 py-1.5 text-xs dark:border-slate-700 dark:bg-slate-950"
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
                      className="w-full rounded-xl border border-slate-300 bg-white px-2.5 py-1.5 font-mono text-xs dark:border-slate-700 dark:bg-slate-950"
                    />
                  </div>
                  <button
                    type="button"
                    onClick={() =>
                      void handleSaveSecret("smtp_password", smtpPassInput, () =>
                        setSmtpPassInput("")
                      )
                    }
                    className="rounded-xl bg-slate-900 px-3 py-1.5 text-xs font-medium text-white dark:bg-slate-100 dark:text-slate-900"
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
        <div className="max-w-2xl space-y-4 rounded-2xl border border-slate-200 bg-white p-6 dark:border-slate-800 dark:bg-slate-900">
          <div className="text-sm font-semibold">{t.configBackupTitle}</div>
          <div className="flex flex-wrap gap-2">
            {(
              [
                ["all", t.scopeAll],
                ["jobs_only", t.scopeJobs],
                ["preferences_only", t.scopePrefs],
              ] as [ConfigExportScope, string][]
            ).map(([scope, label]) => (
              <button
                key={scope}
                type="button"
                onClick={() => setExportScope(scope)}
                className={`rounded-xl border px-3.5 py-2 text-xs font-medium transition ${
                  exportScope === scope
                    ? "border-sky-500 bg-sky-50 text-sky-700 dark:bg-sky-950/50 dark:text-sky-300"
                    : "border-slate-200 text-slate-600 dark:border-slate-800 dark:text-slate-300"
                }`}
              >
                {label}
              </button>
            ))}
          </div>
          <div className="flex flex-wrap gap-2.5 pt-2">
            <button
              type="button"
              onClick={() => void handleExport()}
              className="inline-flex items-center gap-1.5 rounded-xl bg-sky-600 px-4 py-2 text-xs font-medium text-white hover:bg-sky-500"
            >
              <Download className="h-3.5 w-3.5" />
              {t.exportConfig}
            </button>
            <button
              type="button"
              onClick={() => fileInputRef.current?.click()}
              className="inline-flex items-center gap-1.5 rounded-xl border border-slate-200 px-4 py-2 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
            >
              <Upload className="h-3.5 w-3.5" />
              {t.importConfig}
            </button>
            <input
              ref={fileInputRef}
              type="file"
              accept=".toml,text/plain"
              className="hidden"
              onChange={(e) => void handleImport(e)}
            />
          </div>
        </div>
      )}

      {subTab === "diagnostics" && (
        <div className="grid max-w-4xl grid-cols-1 gap-4">
          {appInfo && (
            <div className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-slate-200 bg-white p-5 text-xs dark:border-slate-800 dark:bg-slate-900">
              <div className="space-y-1">
                <div className="text-sm font-semibold">{t.storageInfo}</div>
                <div>
                  <span className="text-slate-500">{t.modeLabel}: </span>
                  <span className="font-medium">
                    {appInfo.portable_mode ? t.modePortable : t.modeInstalled}
                  </span>
                </div>
                <div className="break-all font-mono text-[11px] text-slate-500">
                  {appInfo.config_path}
                </div>
              </div>
              <button
                type="button"
                onClick={() => void api.openInExplorer(appInfo.logs_dir)}
                className="inline-flex items-center gap-1.5 rounded-xl border border-slate-200 px-3.5 py-2 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
              >
                <FolderOpen className="h-3.5 w-3.5 text-sky-500" />
                {t.openLogsFolder}
              </button>
            </div>
          )}

          {diagnostics && (
            <div className="space-y-3 rounded-2xl border border-slate-200 bg-white p-5 text-xs dark:border-slate-800 dark:bg-slate-900">
              <div className="flex items-center justify-between">
                <div>
                  <span className="text-slate-500">{t.crashReports}: </span>
                  <span className="font-mono">
                    {diagnostics.crash_reports.length > 0
                      ? diagnostics.crash_reports.join(", ")
                      : t.noCrashReports}
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => void onReloadAll()}
                  className="rounded-lg border border-slate-200 px-2.5 py-1 text-xs hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
                >
                  {t.refresh}
                </button>
              </div>
              <pre className="thin-scroll max-h-56 overflow-auto rounded-xl bg-slate-950 p-3.5 font-mono text-[11px] text-slate-200">
                {diagnostics.recent_log_lines.length > 0
                  ? diagnostics.recent_log_lines.join("\n")
                  : "(no log lines yet)"}
              </pre>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
