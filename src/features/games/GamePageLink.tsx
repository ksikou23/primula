import { useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";

/** Opens a game's page on a site that has information about it. */
export function GamePageLink({
  site,
  id,
  title,
  url,
}: {
  site: string;
  id: number | string;
  title: string;
  url: string;
}) {
  const { t } = useTranslation();
  const [openError, setOpenError] = useState(false);

  async function openGamePage() {
    setOpenError(false);
    try {
      await openUrl(url);
    } catch (reason) {
      console.error(`Failed to open ${site} game page:`, reason);
      setOpenError(true);
    }
  }

  return (
    <div className="space-y-1">
      <button
        type="button"
        onClick={() => void openGamePage()}
        aria-label={t("erogamescape.openGamePage", { site, title, id })}
        className="inline-flex items-center gap-1 text-muted-foreground hover:text-foreground hover:underline focus-visible:outline-2 focus-visible:outline-ring"
      >
        {t("erogamescape.gamePage")} <ExternalLink aria-hidden="true" className="size-3.5" />
      </button>
      {openError && (
        <p role="alert" className="text-destructive">
          {t("erogamescape.openGamePageError", { site })}
        </p>
      )}
    </div>
  );
}
