import { Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { GameRunningBadge } from "./GameRunningBadge";
import { GameThumbnail } from "./GameThumbnail";
import { useGameLaunch } from "./useGameLaunch";

export function GameCover({
  gameId,
  title,
  revision,
  running = false,
  onOpen,
}: {
  gameId: string;
  title: string | null;
  revision: string;
  running?: boolean;
  onOpen?: () => void;
}) {
  const { t } = useTranslation();
  const { busy, error, notice, launch } = useGameLaunch(gameId);
  const displayTitle = title ?? t("games.unknownTitle");

  return (
    <>
      <div className="relative">
        {onOpen ? (
          <button
            type="button"
            className="block w-full rounded-md focus-visible:outline-2 focus-visible:outline-ring"
            aria-label={t("games.openDetails", { title: displayTitle })}
            onClick={onOpen}
          >
            <GameThumbnail gameId={gameId} revision={revision} deferUntilVisible />
          </button>
        ) : (
          <GameThumbnail gameId={gameId} revision={revision} deferUntilVisible />
        )}
        {running && <GameRunningBadge />}
        <Button
          type="button"
          variant="outline"
          size="icon"
          className="absolute right-2 bottom-2 dark:bg-background dark:hover:bg-muted"
          disabled={busy}
          onClick={() => void launch()}
          aria-label={t("games.launchOrShow", { title: displayTitle })}
          title={t("games.launchOrShowLabel")}
        >
          <Play aria-hidden="true" />
        </Button>
      </div>
      {notice && (
        <p role="status" className="mt-1 break-words text-sm text-muted-foreground">
          {t(notice)}
        </p>
      )}
      {error && (
        <p role="alert" className="mt-1 break-words text-sm text-destructive">
          {t(error)}
        </p>
      )}
    </>
  );
}
