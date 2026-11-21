import { useTranslation } from "react-i18next";
import { Monitor, Moon, Sun } from "lucide-react";
import { Label } from "@/components/ui/label";
import {
  RadioGroup,
  RadioGroupItem,
} from "@/components/ui/radio-group";
import { setThemeMode, type ThemeMode } from "@/theme";
import { isSettingSaving, useSettingsSnapshot } from "@/settings";

const themeOptions = [
  {
    value: "auto",
    labelKey: "settings.appearance.mainColor.auto",
    descriptionKey: "settings.appearance.mainColor.autoDescription",
    icon: Monitor,
  },
  {
    value: "light",
    labelKey: "settings.appearance.mainColor.light",
    descriptionKey: "settings.appearance.mainColor.lightDescription",
    icon: Sun,
  },
  {
    value: "dark",
    labelKey: "settings.appearance.mainColor.dark",
    descriptionKey: "settings.appearance.mainColor.darkDescription",
    icon: Moon,
  },
] as const;

function isThemeMode(value: string | null): value is ThemeMode {
  return value === "auto" || value === "light" || value === "dark";
}

export function MainColorSettings() {
  const { t } = useTranslation();
  const { values, saving } = useSettingsSnapshot();
  const theme = values.theme;

  async function handleThemeChange(value: string | null) {
    if (!isThemeMode(value) || isSettingSaving("theme") || value === theme) {
      return;
    }

    await setThemeMode(value);
  }

  return (
    <section className="space-y-5 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="space-y-1">
        <h2 className="text-base font-semibold">
          {t("settings.appearance.mainColor.title")}
        </h2>
        <p className="text-sm text-muted-foreground">
          {t("settings.appearance.mainColor.description")}
        </p>
      </div>

      <RadioGroup
        aria-label={t("settings.appearance.mainColor.groupLabel")}
        value={theme}
        onValueChange={(value) => void handleThemeChange(value)}
        disabled={Boolean(saving.theme)}
        className="grid gap-3 sm:grid-cols-3"
      >
        {themeOptions.map((option) => {
          const Icon = option.icon;
          const isSelected = theme === option.value;

          return (
            <div
              key={option.value}
              onClick={() => void handleThemeChange(option.value)}
              className={`flex cursor-pointer items-start gap-3 rounded-lg border p-4 transition-colors hover:bg-accent/50 ${
              isSelected ? "border-primary bg-accent/40" : "border-foreground/30"
              }`}
            >
              <RadioGroupItem
                id={`theme-${option.value}`}
                value={option.value}
                className="mt-1"
              />
              <div className="grid gap-2">
                <Label
                  htmlFor={`theme-${option.value}`}
                  className="cursor-pointer"
                >
                  <Icon className="size-4 text-muted-foreground" />
                  {t(option.labelKey)}
                </Label>
                <p className="text-xs text-muted-foreground">
                  {t(option.descriptionKey)}
                </p>
              </div>
            </div>
          );
        })}
      </RadioGroup>
    </section>
  );
}
