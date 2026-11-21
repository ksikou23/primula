import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Label } from "@/components/ui/label";
import { Input } from "@/components/ui/input";
import { getAccentColor, setAccentColor } from "@/theme";
import { useSettingsSnapshot } from "@/settings";

const accentColorOptions = [
  { labelKey: "settings.appearance.subColor.colors.purple", value: "#8563d6" },
  { labelKey: "settings.appearance.subColor.colors.blue", value: "#4f6bed" },
  { labelKey: "settings.appearance.subColor.colors.teal", value: "#168c89" },
  { labelKey: "settings.appearance.subColor.colors.green", value: "#388a5b" },
  { labelKey: "settings.appearance.subColor.colors.amber", value: "#c77b18" },
  { labelKey: "settings.appearance.subColor.colors.rose", value: "#d64f76" },
] as const;

export function SubColorSettings() {
  const { t } = useTranslation();
  const [accentColor, setAccentColorState] = useState(getAccentColor);
  const [hexInput, setHexInput] = useState(getAccentColor);
  const editingHex = useRef(false);
  const { values, saving } = useSettingsSnapshot();

  useEffect(() => {
    if (!saving.accentColor) {
      setAccentColorState(values.accentColor);
      if (!editingHex.current) setHexInput(values.accentColor);
    }
  }, [values.accentColor, saving.accentColor]);

  async function handleAccentColorChange(value: string) {
    if (value === accentColor) return;
    setAccentColorState(value);
    setHexInput(value);
    await setAccentColor(value);
  }

  function handleHexColorChange(value: string) {
    setHexInput(value);

    const normalized = value.startsWith("#") ? value : `#${value}`;
    if (/^#[\da-f]{6}$/i.test(normalized)) {
      void handleAccentColorChange(normalized.toLowerCase());
    }
  }

  return (
    <section className="space-y-5 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="space-y-1">
        <h2 className="text-base font-semibold">
          {t("settings.appearance.subColor.title")}
        </h2>
        <p className="text-sm text-muted-foreground">
          {t("settings.appearance.subColor.description")}
        </p>
      </div>
      <div className="space-y-2">
        <p className="text-sm font-medium">
          {t("settings.appearance.subColor.recommended")}
        </p>
        <div className="flex flex-wrap gap-2">
          {accentColorOptions.map((option) => (
            <button
              key={option.value}
              type="button"
              aria-label={t("settings.appearance.subColor.colorLabel", {
                color: t(option.labelKey),
              })}
              aria-pressed={accentColor.toLowerCase() === option.value}
              onClick={() => void handleAccentColorChange(option.value)}
              className={`flex items-center gap-2 rounded-full border px-3 py-1.5 text-sm transition-colors hover:bg-accent ${
                accentColor.toLowerCase() === option.value
                  ? "border-primary bg-accent"
                  : "border-foreground/30"
              }`}
            >
              <span
                aria-hidden="true"
                className="size-4 rounded-full border border-black/10"
                style={{ backgroundColor: option.value }}
              />
              {t(option.labelKey)}
            </button>
          ))}
        </div>
      </div>
      <div className="space-y-2">
        <h3 className="text-sm font-medium">
          {t("settings.appearance.subColor.chooseOwn")}
        </h3>
        <div className="flex items-center gap-3">
          <Label htmlFor="sub-color-hex">
            {t("settings.appearance.subColor.hex")}
          </Label>
          <Input
            id="sub-color-hex"
            type="text"
            value={hexInput}
            onFocus={() => { editingHex.current = true; }}
            onChange={(event) => handleHexColorChange(event.currentTarget.value)}
            onBlur={() => {
              editingHex.current = false;
              setHexInput(accentColor);
            }}
            className="w-28 font-mono uppercase"
          />
          <input
            id="sub-color"
            type="color"
            aria-label={t("settings.appearance.subColor.chooseColor")}
            value={accentColor}
            onChange={(event) =>
              void handleAccentColorChange(event.currentTarget.value)
            }
            className="size-10 cursor-pointer rounded-md border border-input bg-background p-1"
          />
        </div>
      </div>
    </section>
  );
}
