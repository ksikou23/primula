import { useEffect, useId, useRef, useState } from "react";
import { Switch } from "@base-ui/react/switch";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { SandboxieArchives } from "./SandboxieArchives";
import {
  refreshSandboxieSettings,
  setSandboxieSettings,
  useSettingsSnapshot,
  type SandboxieSettings as Settings,
} from "@/settings";

export function SandboxieSettings() {
  const { t } = useTranslation();
  const { sandboxie } = useSettingsSnapshot();
  const [loadError, setLoadError] = useState(false);
  const [enabled, setEnabled] = useState(sandboxie?.enabled ?? false);
  const [installDir, setInstallDir] = useState(sandboxie?.installDir ?? "");
  const [defaultBox, setDefaultBox] = useState(sandboxie?.defaultBox ?? "");
  const [keepVolume, setKeepVolume] = useState(sandboxie?.keepVolume ?? true);
  const [archiveFolder, setArchiveFolder] = useState(sandboxie?.archiveFolder ?? "");
  const [error, setError] = useState(false);
  const [saveError, setSaveError] = useState(false);
  const enabledId = useId();
  const installId = useId();
  const boxId = useId();
  const keepVolumeId = useId();
  const archiveId = useId();
  const saved = useRef<Settings | null>(sandboxie);
  const pending = useRef<Promise<boolean> | null>(null);

  useEffect(() => {
    if (!sandboxie) void refreshSandboxieSettings().then((ok) => setLoadError(!ok));
  }, [sandboxie]);
  useEffect(() => {
    if (sandboxie) {
      if (!saved.current) {
        setEnabled(sandboxie.enabled);
        setInstallDir(sandboxie.installDir ?? "");
        setDefaultBox(sandboxie.defaultBox);
        setKeepVolume(sandboxie.keepVolume);
        setArchiveFolder(sandboxie.archiveFolder ?? "");
      }
      saved.current = sandboxie;
    }
  }, [sandboxie]);

  function saveChange(change: Partial<Settings>) {
    const operation = (pending.current ?? Promise.resolve(true))
      .then(async (previousSucceeded) => {
        if (!previousSucceeded) return false;
        if (!saved.current) return false;
        const next = { ...saved.current, ...change };
        if (
          next.enabled === saved.current.enabled &&
          next.installDir === saved.current.installDir &&
          next.defaultBox === saved.current.defaultBox &&
          next.keepVolume === saved.current.keepVolume &&
          (next.archiveFolder ?? null) === (saved.current.archiveFolder ?? null)
        )
          return true;
        const ok = await setSandboxieSettings(next);
        if (ok) saved.current = next;
        setSaveError(!ok);
        return ok;
      })
      .catch((reason: unknown) => {
        console.error("Failed to queue Sandboxie settings:", reason);
        setSaveError(true);
        return false;
      });
    pending.current = operation;
    void operation.then(() => {
      if (pending.current === operation) pending.current = null;
    });
    return operation;
  }

  function changeEnabled(value: boolean) {
    if (value && !defaultBox.trim()) {
      setError(true);
      return;
    }
    setEnabled(value);
    void saveChange({ enabled: value }).then((ok) => {
      if (!ok) setEnabled((current) => (current === value ? (saved.current?.enabled ?? false) : current));
    });
  }

  function changeKeepVolume(value: boolean) {
    setKeepVolume(value);
    void saveChange({ keepVolume: value }).then((ok) => {
      if (!ok) setKeepVolume((current) => (current === value ? (saved.current?.keepVolume ?? true) : current));
    });
  }

  function saveInstallDir(value: string) {
    const trimmed = value.trim();
    void saveChange({ installDir: trimmed || null }).then((ok) => {
      if (ok) setInstallDir((current) => (current === value ? trimmed : current));
    });
  }

  function saveArchiveFolder(value: string) {
    const trimmed = value.trim();
    void saveChange({ archiveFolder: trimmed || null }).then((ok) => {
      if (ok) setArchiveFolder((current) => (current === value ? trimmed : current));
    });
  }

  function saveDefaultBox(value: string) {
    const trimmed = value.trim();
    if (!trimmed) {
      setError(true);
      return;
    }
    setError(false);
    void saveChange({ defaultBox: trimmed }).then((ok) => {
      if (ok) setDefaultBox((current) => (current === value ? trimmed : current));
    });
  }

  return (
    <section className="space-y-3 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <div className="flex items-center justify-between gap-4">
        <div>
          <label htmlFor={enabledId} className="text-base font-semibold">
            {t("settings.launch.sandboxie.title")}
          </label>
          <p className="text-sm text-muted-foreground">{t("settings.launch.sandboxie.description")}</p>
        </div>
        <Switch.Root
          id={enabledId}
          checked={enabled}
          disabled={!sandboxie}
          onCheckedChange={changeEnabled}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      {loadError && !sandboxie && (
        <div role="alert" className="text-sm text-destructive">
          {t("settings.launch.sandboxie.loadError")}{" "}
          <Button
            type="button"
            variant="outline"
            onClick={() => void refreshSandboxieSettings().then((ok) => setLoadError(!ok))}
          >
            {t("audio.retry")}
          </Button>
        </div>
      )}
      <div className="space-y-1">
        <label htmlFor={installId} className="text-sm">
          {t("settings.launch.sandboxie.installDir")}
        </label>
        <Input
          id={installId}
          value={installDir}
          disabled={!sandboxie}
          onChange={(event) => setInstallDir(event.currentTarget.value)}
          onBlur={(event) => saveInstallDir(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              event.currentTarget.blur();
            }
          }}
        />
        <p className="text-sm text-muted-foreground">{t("settings.launch.sandboxie.installDirDescription")}</p>
      </div>
      <div className="space-y-1">
        <label htmlFor={boxId} className="text-sm">
          {t("settings.launch.sandboxie.defaultBox")}
        </label>
        <Input
          id={boxId}
          value={defaultBox}
          disabled={!sandboxie}
          aria-invalid={error}
          onChange={(event) => {
            setDefaultBox(event.currentTarget.value);
            setError(false);
          }}
          onBlur={(event) => saveDefaultBox(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              event.currentTarget.blur();
            }
          }}
        />
      </div>
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-1">
          <label htmlFor={keepVolumeId} className="text-sm">
            {t("settings.launch.sandboxie.keepVolume")}
          </label>
          <p className="text-sm text-muted-foreground">{t("settings.launch.sandboxie.keepVolumeDescription")}</p>
        </div>
        <Switch.Root
          id={keepVolumeId}
          checked={keepVolume}
          disabled={!sandboxie}
          onCheckedChange={changeKeepVolume}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <div className="space-y-1">
        <label htmlFor={archiveId} className="text-sm">
          {t("settings.launch.sandboxie.archiveFolder")}
        </label>
        <Input
          id={archiveId}
          value={archiveFolder}
          disabled={!sandboxie}
          placeholder={"\\\\NAS\\Primula"}
          onChange={(event) => setArchiveFolder(event.currentTarget.value)}
          onBlur={(event) => saveArchiveFolder(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              event.currentTarget.blur();
            }
          }}
        />
        <p className="text-sm text-muted-foreground">{t("settings.launch.sandboxie.archiveFolderDescription")}</p>
      </div>
      {sandboxie?.archiveFolder && <SandboxieArchives />}
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t("settings.launch.sandboxie.invalidBox")}
        </p>
      )}
      {saveError && (
        <p role="alert" className="text-sm text-destructive">
          {t("settings.launch.sandboxie.saveError")}
        </p>
      )}
    </section>
  );
}
