import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AppWindow, FilePlus, PackagePlus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useSettingsSnapshot } from "@/settings";
import { requestGameFileRegistration } from "../games/gameFileRequests";
import { WindowList } from "../window/WindowList";

/** The heading of the home screen with the ways to add a game. */
export function AddGame() {
  const { t } = useTranslation();
  const { sandboxie } = useSettingsSnapshot();
  const windowButton = useRef<HTMLButtonElement>(null);
  const [windowsOpen, setWindowsOpen] = useState(false);
  const [picking, setPicking] = useState(false);
  const [error, setError] = useState(false);

  async function pickFile(install = false) {
    setPicking(true);
    setError(false);
    try {
      const path = await invoke<string | null>("pick_game_file", {
        filterName: t(install ? "games.boxInstall.filter" : "home.gameFile.filter"),
      });
      if (path !== null) requestGameFileRegistration([path], install);
    } catch (reason) {
      console.error("Failed to choose a game file:", reason);
      setError(true);
    } finally {
      setPicking(false);
    }
  }

  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
        <h1 className="text-2xl font-semibold tracking-tight">{t("home.title")}</h1>
        <div className="flex flex-wrap gap-2">
          <Button
            ref={windowButton}
            type="button"
            variant="outline"
            title={t("home.addFromWindowDescription")}
            aria-haspopup="dialog"
            onClick={() => setWindowsOpen(true)}
          >
            <AppWindow aria-hidden="true" />
            {t("home.addFromWindow")}
          </Button>
          <Button
            type="button"
            variant="outline"
            title={t("home.gameFile.description")}
            disabled={picking}
            onClick={() => void pickFile()}
          >
            <FilePlus aria-hidden="true" />
            {t("home.gameFile.choose")}
          </Button>
          {sandboxie?.enabled && (
            <Button
              type="button"
              variant="outline"
              title={t("games.boxInstall.installHint")}
              disabled={picking}
              onClick={() => void pickFile(true)}
            >
              <PackagePlus aria-hidden="true" />
              {t("games.boxInstall.install")}
            </Button>
          )}
        </div>
      </div>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t("home.gameFile.errors.dialog_error")}
        </p>
      )}
      {windowsOpen && (
        <WindowList
          onClose={() => {
            setWindowsOpen(false);
            windowButton.current?.focus();
          }}
        />
      )}
    </>
  );
}
