import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";

export function SettingsFolderButton() {
  const { t } = useTranslation();
  const [opening, setOpening] = useState(false);
  const [openError, setOpenError] = useState(false);

  async function openSettingsFolder() {
    setOpening(true);
    setOpenError(false);
    try {
      await invoke("open_settings_folder");
    } catch (error) {
      console.error("Failed to open settings folder:", error);
      setOpenError(true);
    } finally {
      setOpening(false);
    }
  }

  return (
    <>
      <Button type="button" variant="outline" disabled={opening} onClick={() => void openSettingsFolder()}>
        {t("settings.general.openSettingsFolder")}
      </Button>
      {openError && (
        <p role="alert" className="mt-2 text-sm text-destructive">
          {t("settings.general.openSettingsFolderError")}
        </p>
      )}
    </>
  );
}
