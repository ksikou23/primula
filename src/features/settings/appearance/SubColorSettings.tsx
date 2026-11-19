import { useState } from "react";
import { Label } from "@/components/ui/label";
import { Input } from "@/components/ui/input";
import { getAccentColor, setAccentColor } from "@/theme";

const accentColorOptions = [
  { label: "Purple", value: "#8563d6" },
  { label: "Blue", value: "#4f6bed" },
  { label: "Teal", value: "#168c89" },
  { label: "Green", value: "#388a5b" },
  { label: "Amber", value: "#c77b18" },
  { label: "Rose", value: "#d64f76" },
] as const;

export function SubColorSettings() {
  const [accentColor, setAccentColorState] = useState(getAccentColor);
  const [hexInput, setHexInput] = useState(getAccentColor);

  function handleAccentColorChange(value: string) {
    setAccentColorState(value);
    setHexInput(value);
    setAccentColor(value);
  }

  function handleHexColorChange(value: string) {
    setHexInput(value);

    const normalized = value.startsWith("#") ? value : `#${value}`;
    if (/^#[\da-f]{6}$/i.test(normalized)) {
      handleAccentColorChange(normalized.toLowerCase());
    }
  }

  return (
    <section className="space-y-5 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="space-y-1">
        <h2 className="text-base font-semibold">Sub color</h2>
        <p className="text-sm text-muted-foreground">
          Choose the accent color used for highlights.
        </p>
      </div>
      <div className="space-y-2">
        <p className="text-sm font-medium">Recommended colors</p>
        <div className="flex flex-wrap gap-2">
          {accentColorOptions.map((option) => (
            <button
              key={option.value}
              type="button"
              aria-label={`${option.label} sub color`}
              aria-pressed={accentColor.toLowerCase() === option.value}
              onClick={() => handleAccentColorChange(option.value)}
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
              {option.label}
            </button>
          ))}
        </div>
      </div>
      <div className="space-y-2">
        <h3 className="text-sm font-medium">Choose your own color</h3>
        <div className="flex items-center gap-3">
          <Label htmlFor="sub-color-hex">HEX</Label>
          <Input
            id="sub-color-hex"
            type="text"
            value={hexInput}
            onChange={(event) => handleHexColorChange(event.currentTarget.value)}
            onBlur={() => setHexInput(accentColor)}
            className="w-28 font-mono uppercase"
          />
          <input
            id="sub-color"
            type="color"
            aria-label="Choose sub color"
            value={accentColor}
            onChange={(event) =>
              handleAccentColorChange(event.currentTarget.value)
            }
            className="size-10 cursor-pointer rounded-md border border-input bg-background p-1"
          />
        </div>
      </div>
    </section>
  );
}
