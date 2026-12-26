import { useState } from "react";
import {
  BookOpen,
  ChevronDown,
  ExternalLink,
  GitBranch,
  History,
  Sparkles,
  X,
} from "lucide-react";
import type { LanguagePreference } from "../lib/ipc.generated";
import { api } from "../lib/api";
import { getTranslations } from "../i18n/translations";

interface Props {
  language: LanguagePreference;
  version: string;
  onClose: () => void;
}

const REPO_URL = "https://github.com/TomateMozzarella/Synvero";

const GUIDE_ITEMS = {
  en: [
    {
      id: "modes",
      title: "Sync Modes & Single-File Sync",
      body: "Choose Update, Mirror, Two-Way, Add Only, or Restore. You can pick either a whole folder or a single file (e.g. a KeePass database or config file) using the File button in the Job Wizard.",
    },
    {
      id: "nas",
      title: "NAS Auto-Reconnect & Target Protection",
      body: "Real-Time jobs automatically retry offline NAS shares or unplugged USB drives (5s → 15s → 30s → 60s) and catch up once reachable. The hidden .synvero-target marker guarantees an unmounted share is never treated as an empty folder.",
    },
    {
      id: "daemon",
      title: "Headless Background Daemon",
      body: "Enable the standalone synvero-daemon in Settings → General to keep real-time and scheduled sync running with ~10–20 MB RAM even when the Synvero window is completely closed.",
    },
    {
      id: "versioning",
      title: "Versioning, Staggered Retention & 1-Click Undo",
      body: "Overwritten and deleted files are safely archived in .synvero-versions/. Staggered Versioning keeps recent hourly/daily/weekly/monthly snapshots automatically. Use the Undo button in Activity to restore files from the most recent run.",
    },
    {
      id: "filters",
      title: "Filters, .synveroignore & Multi-Target",
      body: "Exclude temporary files with glob patterns, override exclusions with !pattern exceptions, or place a .synveroignore file in your source folder. Under Advanced Options you can fan out one source to multiple backup targets.",
    },
  ],
  de: [
    {
      id: "modes",
      title: "Sync-Modi & Einzeldatei-Sync",
      body: "Wähle zwischen Aktualisieren, Spiegeln, Zwei-Wege, Hinzufügen oder Wiederherstellen. Über den Datei-Button im Assistenten lassen sich neben ganzen Ordnern auch einzelne Dateien (z. B. KeePass-Datenbanken) synchronisieren.",
    },
    {
      id: "nas",
      title: "NAS Auto-Reconnect & Ziel-Schutz",
      body: "Echtzeit-Aufträge verbinden sich bei getrenntem NAS oder USB-Laufwerk automatisch neu (5s → 15s → 30s → 60s) und holen verpasste Änderungen nach. Die versteckte .synvero-target-Datei verhindert, dass ein getrenntes Laufwerk als leerer Ordner gilt.",
    },
    {
      id: "daemon",
      title: "Hintergrund-Daemon (synvero-daemon)",
      body: "Aktiviere unter Einstellungen → Allgemein den eigenständigen Hintergrund-Daemon. Beim Schließen des Fensters wird der komplette WebView-RAM freigegeben, während der Sync mit ca. 10–20 MB RAM weiterläuft.",
    },
    {
      id: "versioning",
      title: "Versionierung, Staffelung & 1-Klick-Undo",
      body: "Überschriebene und gelöschte Dateien landen sicher in .synvero-versions/. Die gestaffelte Versionierung behält automatisch stündliche, tägliche, wöchentliche und monatliche Stände. Im Verlauf stellt der Undo-Button den letzten Lauf per Klick wieder her.",
    },
    {
      id: "filters",
      title: "Filter, .synveroignore & Multi-Target",
      body: "Schließe Ordner per Glob-Muster aus, nutze !Muster für Ausnahmen oder lege eine .synveroignore direkt im Quellordner ab. Unter Erweiterte Optionen lassen sich zusätzliche Zielordner in einem Auftrag ergänzen.",
    },
  ],
} as const;

export function HelpAboutModal({ language, version, onClose }: Props) {
  const t = getTranslations(language);
  const [openId, setOpenId] = useState<string | null>("modes");
  const guides = GUIDE_ITEMS[language] ?? GUIDE_ITEMS.en;

  const openLink = (url: string) => {
    void api.openExternalUrl(url).catch(() => {});
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/55 p-4 backdrop-blur-xs">
      <div className="glass-surface flex max-h-[86vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl shadow-2xl">
        <div className="flex items-center justify-between border-b border-slate-200/70 px-6 py-4 dark:border-slate-800/70">
          <div className="flex items-center gap-3">
            <img src="/synvero-logo.png" alt="Synvero" className="h-9 w-9 rounded-xl shadow-xs" />
            <div>
              <h2 className="text-base font-semibold">{t.helpTitle}</h2>
              <p className="text-xs text-slate-500 dark:text-slate-400">
                Synvero v{version} · Rust + Tauri 2
              </p>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg p-1.5 text-slate-500 hover:bg-slate-200/60 dark:hover:bg-slate-800"
          >
            <X className="h-5 w-5" />
          </button>
        </div>

        <div className="thin-scroll flex-1 space-y-5 overflow-y-auto px-6 py-5">
          <div>
            <div className="mb-2.5 text-xs font-semibold tracking-wider text-slate-500 uppercase dark:text-slate-400">
              {t.helpQuickLinks}
            </div>
            <div className="grid grid-cols-2 gap-3">
              {[
                {
                  title: t.helpProject,
                  desc: t.helpProjectDesc,
                  url: REPO_URL,
                  icon: GitBranch,
                },
                {
                  title: t.helpChangelog,
                  desc: t.helpChangelogDesc,
                  url: `${REPO_URL}/blob/main/CHANGELOG.md`,
                  icon: History,
                },
                {
                  title: t.helpUpdates,
                  desc: t.helpUpdatesDesc,
                  url: `${REPO_URL}/releases`,
                  icon: Sparkles,
                },
                {
                  title: t.helpDocs,
                  desc: t.helpDocsDesc,
                  url: `${REPO_URL}/blob/main/ROADMAP.md`,
                  icon: BookOpen,
                },
              ].map((card) => {
                const Icon = card.icon;
                return (
                  <button
                    key={card.title}
                    type="button"
                    onClick={() => openLink(card.url)}
                    className="group flex items-start justify-between gap-3 rounded-xl border border-slate-200/80 bg-white/75 p-3.5 text-left transition hover:border-sky-400/70 hover:bg-sky-50/40 dark:border-slate-800 dark:bg-slate-900/60 dark:hover:border-sky-500/50 dark:hover:bg-sky-950/30"
                  >
                    <div className="flex items-start gap-2.5">
                      <Icon className="mt-0.5 h-4 w-4 shrink-0 text-sky-500" />
                      <div>
                        <div className="text-sm font-semibold">{card.title}</div>
                        <div className="text-xs text-slate-500 dark:text-slate-400">
                          {card.desc}
                        </div>
                      </div>
                    </div>
                    <ExternalLink className="h-3.5 w-3.5 shrink-0 text-slate-400 transition group-hover:text-sky-500" />
                  </button>
                );
              })}
            </div>
          </div>

          <div>
            <div className="mb-2.5 text-xs font-semibold tracking-wider text-slate-500 uppercase dark:text-slate-400">
              {t.helpGuides}
            </div>
            <div className="space-y-2">
              {guides.map((g) => {
                const expanded = openId === g.id;
                return (
                  <div
                    key={g.id}
                    className="rounded-xl border border-slate-200/80 bg-white/75 dark:border-slate-800 dark:bg-slate-900/60"
                  >
                    <button
                      type="button"
                      onClick={() => setOpenId(expanded ? null : g.id)}
                      className="flex w-full items-center justify-between px-4 py-3 text-left text-sm font-medium"
                    >
                      <span>{g.title}</span>
                      <ChevronDown
                        className={`h-4 w-4 text-slate-400 transition-transform ${
                          expanded ? "rotate-180" : ""
                        }`}
                      />
                    </button>
                    {expanded && (
                      <div className="border-t border-slate-200/70 px-4 py-3 text-xs leading-relaxed text-slate-600 dark:border-slate-800 dark:text-slate-300">
                        {g.body}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </div>
        </div>

        <div className="flex justify-end border-t border-slate-200/70 px-6 py-3.5 dark:border-slate-800/70">
          <button
            type="button"
            onClick={onClose}
            className="rounded-xl bg-sky-600 px-4 py-2 text-sm font-medium text-white hover:bg-sky-500"
          >
            {t.close}
          </button>
        </div>
      </div>
    </div>
  );
}
