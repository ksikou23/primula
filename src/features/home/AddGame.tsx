import { useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AppWindow, FilePlus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { requestGameFileRegistration } from "../games/gameFileRequests";
import { WindowList } from "../window/WindowList";

/** The heading of the home screen with the ways to add a game. */
export function AddGame() {
  const { t } = useTranslation();
  const windowButton = useRef<HTMLButtonElement>(null);
  const [windowsOpen, setWindowsOpen] = useState(false);
  const [picking, setPicking] = useState(false);
  const [error, setError] = useState(false);

  async function pickFile() {
    setPicking(true);
    setError(false);
    try {
      const path = await invoke<string | null>("pick_game_file", { filterName: t("home.gameFile.filter") });
      if (path !== null) requestGameFileRegistration([path]);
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
            aria-expanded={windowsOpen}
            onClick={() => setWindowsOpen(!windowsOpen)}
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
