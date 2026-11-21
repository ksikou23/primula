import { type ChangeEvent } from "react";
import { useTranslation } from "react-i18next";
import {
  setLanguagePreference,
  type LanguagePreference,
} from "@/i18n";
import { useSettingsSnapshot } from "@/settings";

const languageOptions = [
  { value: "system", labelKey: "settings.general.language.system" },
  { value: "en", labelKey: "settings.general.language.english" },
  { value: "ja", labelKey: "settings.general.language.japanese" },
] as const;

function isLanguagePreference(value: string): value is LanguagePreference {
  return value === "system" || value === "en" || value === "ja";
}

export function LanguageSettings() {
  const { t } = useTranslation();
  const { values, saving } = useSettingsSnapshot();

  async function handleLanguageChange(
    event: ChangeEvent<HTMLSelectElement>
  ) {
    const value = event.currentTarget.value;
    if (!isLanguagePreference(value)) {
      return;
    }

    try {
      await setLanguagePreference(value);
    } catch (error) {
      console.error("Failed to apply language setting:", error);
    }
  }

  return (
    <section className="flex flex-col gap-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm sm:flex-row sm:items-center sm:justify-between">
      <div className="space-y-1">
        <h2 className="text-base font-semibold">
          {t("settings.general.language.title")}
        </h2>
        <p className="text-sm text-muted-foreground">
          {t("settings.general.language.description")}
        </p>
      </div>
      <select
        id="language-setting"
        aria-label={t("settings.general.language.title")}
        value={values.language}
        disabled={Boolean(saving.language)}
        onChange={handleLanguageChange}
        className="h-10 w-full min-w-40 rounded-md border border-input bg-background px-3 text-sm sm:w-auto"
      >
        {languageOptions.map((option) => (
          <option key={option.value} value={option.value}>
            {t(option.labelKey)}
          </option>
        ))}
      </select>
    </section>
  );
}
