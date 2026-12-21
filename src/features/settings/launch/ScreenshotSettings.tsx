import { useEffect, useId, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

type Hotkey = { ctrl: boolean; alt: boolean; shift: boolean; key: string };
type Settings = { folder: string | null; hotkey: Hotkey | null };
type SettingsView = Settings & { defaultFolder: string | null };

const saveErrors: Record<string, string> = {
  hotkey_in_use: "settings.launch.screenshots.hotkeyInUse",
  hotkey_needs_modifier: "settings.launch.screenshots.hotkeyNeedsModifier",
  invalid_hotkey: "settings.launch.screenshots.hotkeyUnsupported",
  invalid_screenshot_folder: "settings.launch.screenshots.invalidFolder",
};

const modifierKeys = new Set([
  "ControlLeft",
  "ControlRight",
  "AltLeft",
  "AltRight",
  "ShiftLeft",
  "ShiftRight",
  "MetaLeft",
  "MetaRight",
]);

function keyLabel(code: string): string {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^Numpad[0-9]$/.test(code)) return `Num ${code.slice(6)}`;
  return code;
}

function hotkeyLabel(hotkey: Hotkey): string {
  return [hotkey.ctrl && "Ctrl", hotkey.alt && "Alt", hotkey.shift && "Shift", keyLabel(hotkey.key)]
    .filter(Boolean)
    .join(" + ");
}

export function ScreenshotSettings() {
  const { t } = useTranslation();
  const folderId = useId();
  const [settings, setSettings] = useState<SettingsView | null>(null);
  const [folder, setFolder] = useState("");
  const [loadError, setLoadError] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [recording, setRecording] = useState(false);

  useEffect(() => {
    let cancelled = false;
    invoke<SettingsView>("get_screenshot_settings").then(
      (loaded) => {
        if (cancelled) return;
        setSettings(loaded);
        setFolder(loaded.folder ?? "");
      },
      (error: unknown) => {
        console.error("Failed to load screenshot settings:", error);
        if (!cancelled) setLoadError(true);
      },
    );
    return () => {
      cancelled = true;
    };
  }, []);

  async function save(next: Settings): Promise<boolean> {
    if (!settings) return false;
    setSaving(true);
    setSaveError(null);
    try {
      await invoke("set_screenshot_settings", { settings: { folder: next.folder, hotkey: next.hotkey } });
      setSettings({ ...settings, ...next });
      return true;
    } catch (error) {
      console.error("Failed to save screenshot settings:", error);
      setSaveError((typeof error === "string" && saveErrors[error]) || "settings.launch.screenshots.saveError");
      return false;
    } finally {
      setSaving(false);
    }
  }

  function saveFolder(value: string) {
    if (!settings) return;
    const next = value.trim() === "" ? null : value.trim();
    if (next === settings.folder) return;
    void save({ folder: next, hotkey: settings.hotkey }).then((ok) => {
      if (!ok) setFolder(settings.folder ?? "");
    });
  }

  function record(event: React.KeyboardEvent<HTMLButtonElement>) {
    if (!settings) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.code === "Escape" && !event.ctrlKey && !event.altKey && !event.shiftKey) {
      setRecording(false);
      return;
    }
    if (modifierKeys.has(event.code)) return;
    setRecording(false);
    void save({
      folder: settings.folder,
      hotkey: { ctrl: event.ctrlKey, alt: event.altKey, shift: event.shiftKey, key: event.code },
    });
  }

  if (loadError) {
    return (
      <section className="rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
        <p role="alert" className="text-sm text-destructive">
          {t("settings.launch.screenshots.loadError")}
        </p>
      </section>
    );
  }

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="space-y-1">
        <h2 className="text-base font-semibold">{t("settings.launch.screenshots.title")}</h2>
        <p className="text-sm text-muted-foreground">{t("settings.launch.screenshots.description")}</p>
      </div>
      <div className="space-y-1">
        <span className="text-sm">{t("settings.launch.screenshots.hotkey")}</span>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            variant="outline"
            disabled={!settings || saving}
            aria-pressed={recording}
            onClick={() => setRecording(true)}
            onBlur={() => setRecording(false)}
            onKeyDown={(event) => {
              if (recording) record(event);
            }}
            // Windows sends no key down for Print Screen.
            onKeyUp={(event) => {
              if (recording && event.code === "PrintScreen") record(event);
            }}
            className="min-w-40 justify-center tabular-nums"
          >
            {recording
              ? t("settings.launch.screenshots.pressKeys")
              : settings?.hotkey
                ? hotkeyLabel(settings.hotkey)
                : t("settings.launch.screenshots.noHotkey")}
          </Button>
          {settings?.hotkey && (
            <Button
              type="button"
              variant="ghost"
              size="sm"
              disabled={saving}
              onClick={() => void save({ folder: settings.folder, hotkey: null })}
            >
              {t("settings.launch.screenshots.clearHotkey")}
            </Button>
          )}
        </div>
        <p className="text-sm text-muted-foreground">{t("settings.launch.screenshots.hotkeyDescription")}</p>
      </div>
      <div className="space-y-1">
        <label htmlFor={folderId} className="text-sm">
          {t("settings.launch.screenshots.folder")}
        </label>
        <Input
          id={folderId}
          value={folder}
          disabled={!settings || saving}
          placeholder={settings?.defaultFolder ?? ""}
          onChange={(event) => setFolder(event.currentTarget.value)}
          onBlur={(event) => saveFolder(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              event.currentTarget.blur();
            }
          }}
        />
        <p className="text-sm text-muted-foreground">{t("settings.launch.screenshots.folderDescription")}</p>
      </div>
      {saveError && (
        <p role="alert" className="text-sm text-destructive">
          {t(saveError)}
        </p>
      )}
    </section>
  );
}
