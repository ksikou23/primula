import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { boxInstallErrorKey, boxNameTitles } from "./boxInstall";

/** Asks for the name of the new box an installer runs in, and starts it there. */
export function BoxInstallStart({
  path,
  title,
  onStarting,
  onStarted,
  onCancel,
}: {
  path: string;
  title: string;
  onStarting: (starting: boolean) => void;
  onStarted: (boxName: string) => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation();
  const [boxName, setBoxName] = useState("");
  const [suggesting, setSuggesting] = useState(true);
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    boxNameTitles(title)
      .then((titles) => invoke<string>("suggest_box_name", { path, titles }))
      .then((name) => {
        // A name entered meanwhile is kept.
        if (active) setBoxName((current) => current || name);
      })
      .catch((reason: unknown) => {
        console.error("Failed to suggest a box name:", reason);
        if (active) setError(boxInstallErrorKey(reason));
      })
      .finally(() => {
        if (active) setSuggesting(false);
      });
    return () => {
      active = false;
    };
  }, [path, title]);

  async function start() {
    const name = boxName.trim();
    setStarting(true);
    onStarting(true);
    setError(null);
    try {
      await invoke("start_box_install", { path, boxName: name });
      onStarting(false);
      onStarted(name);
    } catch (reason) {
      console.error("Failed to start an installer in a box:", reason);
      onStarting(false);
      setStarting(false);
      setError(boxInstallErrorKey(reason));
    }
  }

  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        void start();
      }}
    >
      <label className="space-y-1">
        <span className="text-sm font-medium">{t("games.boxInstall.boxName")}</span>
        <Input
          value={boxName}
          maxLength={32}
          disabled={starting}
          placeholder={suggesting ? t("games.boxInstall.suggesting") : undefined}
          onChange={(event) => setBoxName(event.target.value)}
        />
        <span className="block text-sm text-muted-foreground">{t("games.boxInstall.boxNameHint")}</span>
      </label>
      {starting && (
        <p role="status" className="text-sm text-muted-foreground">
          {t("games.boxInstall.starting")}
        </p>
      )}
      {error !== null && (
        <p role="alert" className="text-sm text-destructive">
          {t(error)}
        </p>
      )}
      <div className="flex justify-end gap-2">
        <Button type="button" variant="outline" disabled={starting} onClick={onCancel}>
          {t("common.cancel")}
        </Button>
        <Button type="submit" disabled={starting || boxName.trim() === ""}>
          {t("games.boxInstall.start")}
        </Button>
      </div>
    </form>
  );
}
