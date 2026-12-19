import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Circle, CircleCheck, ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";

const SANDBOXIE_DOWNLOAD_URL = "https://sandboxie-plus.com/downloads/";

/** What to set up before snapshots can be used, in place of the games on the archive page. */
export function ArchiveSetup({
  sandboxieEnabled,
  folderSet,
  hasVersions,
  onOpenLaunchSettings,
}: {
  sandboxieEnabled: boolean;
  folderSet: boolean;
  /** Whether versions were saved before, which are only not shown for now. */
  hasVersions: boolean;
  onOpenLaunchSettings: () => void;
}) {
  const { t } = useTranslation();
  const [downloadError, setDownloadError] = useState(false);

  async function openDownloadPage() {
    setDownloadError(false);
    try {
      await openUrl(SANDBOXIE_DOWNLOAD_URL);
    } catch (reason) {
      console.error("Failed to open Sandboxie's download page:", reason);
      setDownloadError(true);
    }
  }

  const steps = [
    { name: "sandboxie", done: sandboxieEnabled },
    { name: "folder", done: folderSet },
  ];
  return (
    <div className="max-w-2xl space-y-4 rounded-lg border border-border bg-card p-6 text-card-foreground">
      <h2 className="text-lg font-semibold">{t("archive.setup.title")}</h2>
      <ul className="space-y-3">
        {steps.map(({ name, done }) => {
          const Icon = done ? CircleCheck : Circle;
          return (
            <li key={name} className="flex gap-3">
              <Icon
                role="img"
                aria-label={t(done ? "archive.setup.done" : "archive.setup.notDone")}
                className={`mt-0.5 size-5 shrink-0 ${done ? "text-primary" : "text-muted-foreground"}`}
              />
              <div>
                <p className="text-sm font-medium">{t(`archive.setup.${name}.title`)}</p>
                {!done && (
                  <p className="text-sm whitespace-pre-line text-muted-foreground">
                    {t(`archive.setup.${name}.description`)}
                  </p>
                )}
                {name === "sandboxie" && !done && (
                  <button
                    type="button"
                    className="inline-flex items-center gap-1 text-left text-sm break-all underline"
                    onClick={() => void openDownloadPage()}
                  >
                    {SANDBOXIE_DOWNLOAD_URL} <ExternalLink aria-hidden="true" size={14} className="shrink-0" />
                  </button>
                )}
              </div>
            </li>
          );
        })}
      </ul>
      {downloadError && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.downloadError")}
        </p>
      )}
      {hasVersions && <p className="text-sm text-muted-foreground">{t("archive.setup.versionsKept")}</p>}
      <Button type="button" onClick={onOpenLaunchSettings}>
        {t("archive.setup.openSettings")}
      </Button>
    </div>
  );
}
