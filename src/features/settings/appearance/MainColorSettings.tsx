import { useState } from "react";
import { Monitor, Moon, Sun } from "lucide-react";
import { Label } from "@/components/ui/label";
import {
  RadioGroup,
  RadioGroupItem,
} from "@/components/ui/radio-group";
import { getThemeMode, setThemeMode, type ThemeMode } from "@/theme";

const themeOptions = [
  {
    value: "auto",
    label: "Auto",
    description: "Follow your system preference",
    icon: Monitor,
  },
  {
    value: "light",
    label: "Light",
    description: "Always use light mode",
    icon: Sun,
  },
  {
    value: "dark",
    label: "Dark",
    description: "Always use dark mode",
    icon: Moon,
  },
] as const;

function isThemeMode(value: string | null): value is ThemeMode {
  return value === "auto" || value === "light" || value === "dark";
}

export function MainColorSettings() {
  const [theme, setTheme] = useState(getThemeMode);

  function handleThemeChange(value: string | null) {
    if (!isThemeMode(value)) {
      return;
    }

    setTheme(value);
    setThemeMode(value);
  }

  return (
    <section className="space-y-5 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="space-y-1">
        <h2 className="text-base font-semibold">Main color</h2>
        <p className="text-sm text-muted-foreground">
          Choose the color theme for the app.
        </p>
      </div>

      <RadioGroup
        aria-label="Color theme"
        value={theme}
        onValueChange={handleThemeChange}
        className="grid gap-3 sm:grid-cols-3"
      >
        {themeOptions.map((option) => {
          const Icon = option.icon;
          const isSelected = theme === option.value;

          return (
            <div
              key={option.value}
              onClick={() => handleThemeChange(option.value)}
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
                  {option.label}
                </Label>
                <p className="text-xs text-muted-foreground">
                  {option.description}
                </p>
              </div>
            </div>
          );
        })}
      </RadioGroup>
    </section>
  );
}
