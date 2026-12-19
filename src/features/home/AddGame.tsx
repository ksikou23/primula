import { useRef, useState } from "react";
import { Menu } from "@base-ui/react/menu";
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

  async function pickFile(kind: "program" | "installer" | "folder") {
    setPicking(true);
    setError(false);
    try {
      const path = await invoke<string | null>("pick_game_file", {
        filterName: t(kind === "program" ? "home.gameFile.filter" : "games.boxInstall.filter"),
        folder: kind === "folder",
      });
      if (path !== null) requestGameFileRegistration([path], kind !== "program");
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
            onClick={() => void pickFile("program")}
          >
            <FilePlus aria-hidden="true" />
            {t("home.gameFile.choose")}
          </Button>
          {sandboxie?.enabled && (
            <Menu.Root>
              <Menu.Trigger
                render={
                  <Button type="button" variant="outline" title={t("games.boxInstall.menuHint")} disabled={picking} />
                }
              >
                <PackagePlus aria-hidden="true" />
                {t("games.boxInstall.menu")}
              </Menu.Trigger>
              <Menu.Portal>
                <Menu.Positioner align="end" sideOffset={4} className="z-50">
                  <Menu.Popup className="min-w-52 rounded-lg border border-border bg-popover p-1 text-sm text-popover-foreground shadow-md outline-none">
                    <Menu.Item
                      className="cursor-default rounded-md px-3 py-2 outline-none data-highlighted:bg-muted"
                      onClick={() => void pickFile("installer")}
                    >
                      {t("games.boxInstall.pickFile")}
                    </Menu.Item>
                    <Menu.Item
                      className="cursor-default rounded-md px-3 py-2 outline-none data-highlighted:bg-muted"
                      onClick={() => void pickFile("folder")}
                    >
                      {t("games.boxInstall.pickFolder")}
                    </Menu.Item>
                  </Menu.Popup>
                </Menu.Positioner>
              </Menu.Portal>
            </Menu.Root>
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
