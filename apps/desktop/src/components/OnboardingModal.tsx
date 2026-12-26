import type { AppPreferences } from "../lib/ipc.generated";
import { getTranslations } from "../i18n/translations";
import { Toggle } from "./Toggle";

interface Props {
  prefs: AppPreferences;
  onChange: (next: AppPreferences) => Promise<void>;
  onComplete: () => Promise<void>;
}

export function OnboardingModal({ prefs, onChange, onComplete }: Props) {
  const t = getTranslations(prefs.language);

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/60 p-4 backdrop-blur-sm">
      <div className="w-full max-w-md rounded-2xl border border-slate-200 bg-white p-6 shadow-2xl dark:border-slate-800 dark:bg-slate-900">
        <div className="flex flex-col items-center text-center">
          <img
            src="/synvero-logo.png"
            alt="Synvero"
            className="mb-3 h-16 w-16 object-contain drop-shadow-sm"
          />
          <h2 className="text-xl font-semibold tracking-tight">{t.onboardingTitle}</h2>
          <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">{t.onboardingSubtitle}</p>
        </div>

        <div className="mt-6 space-y-4">
          <div className="flex items-center justify-between">
            <span className="text-sm font-medium">{t.language}</span>
            <div className="flex gap-1.5">
              {(["en", "de"] as const).map((lang) => (
                <button
                  key={lang}
                  type="button"
                  onClick={() => void onChange({ ...prefs, language: lang })}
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

          <div className="flex items-center justify-between">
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
                  onClick={() => void onChange({ ...prefs, theme: value })}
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

          <div className="space-y-3 rounded-xl border border-slate-200 bg-slate-50/70 p-3.5 dark:border-slate-800 dark:bg-slate-950/50">
            <Toggle
              checked={prefs.start_on_boot}
              onChange={(v) => void onChange({ ...prefs, start_on_boot: v })}
              label={t.startOnBoot}
            />
            <Toggle
              checked={prefs.use_background_daemon}
              onChange={(v) => void onChange({ ...prefs, use_background_daemon: v })}
              label={t.useBackgroundDaemon}
            />
          </div>
        </div>

        <button
          type="button"
          onClick={() => void onComplete()}
          className="mt-6 w-full rounded-xl bg-sky-600 py-2.5 text-sm font-semibold text-white shadow-xs transition hover:bg-sky-500"
        >
          {t.getStarted}
        </button>
      </div>
    </div>
  );
}
