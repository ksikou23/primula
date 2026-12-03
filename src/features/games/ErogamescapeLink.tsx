import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { erogamescapeGameUrl } from "./erogamescapeResults";
import { useGameData, reloadGameData } from "@/gameData";

export function ErogamescapeLink({ gameId }: { gameId: string }) {
  const { t } = useTranslation();
  const { data, error } = useGameData();
  const game = data?.gamesById.get(gameId);
  const infoError = data ? !game : Boolean(error);
  const infoLoading = !data && !error;
  const [openError, setOpenError] = useState(false);
  const linkedId = game?.linkedId;

  useEffect(() => {
    setOpenError(false);
  }, [linkedId]);

  async function openGamePage(id: number) {
    setOpenError(false);
    try {
      await openUrl(erogamescapeGameUrl(id));
    } catch (reason) {
      console.error("Failed to open ErogameScape game page:", reason);
      setOpenError(true);
    }
  }

  return (
    <div className="space-y-1 text-sm">
      {infoLoading ? (
        <p className="text-muted-foreground">{t("erogamescape.loading")}</p>
      ) : infoError ? (
        <p role="alert" className="text-destructive">
          {t("erogamescape.operationError")}
        </p>
      ) : linkedId != null ? (
        <button
          type="button"
          onClick={() => void openGamePage(linkedId)}
          aria-label={t("erogamescape.openGamePage", { title: game?.title?.trim() || String(linkedId), id: linkedId })}
          className="inline-flex items-center gap-1 text-muted-foreground hover:text-foreground hover:underline focus-visible:outline-2 focus-visible:outline-ring"
        >
          {t("erogamescape.gamePage")} <ExternalLink aria-hidden="true" className="size-3.5" />
        </button>
      ) : (
        <p className="text-muted-foreground">{t("erogamescape.notLinked")}</p>
      )}
      {infoError && (
        <Button type="button" variant="outline" size="sm" onClick={() => void reloadGameData()}>
          {t("audio.retry")}
        </Button>
      )}
      {openError && (
        <p role="alert" className="text-destructive">
          {t("erogamescape.openGamePageError")}
        </p>
      )}
    </div>
  );
}
