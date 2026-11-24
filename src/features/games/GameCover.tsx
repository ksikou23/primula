import { Play } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { GameThumbnail } from "./GameThumbnail";
import { useGameLaunch } from "./useGameLaunch";

export function GameCover({ gameId, title, revision, running = false, onOpen }: {
  gameId: string;
  title: string | null;
  revision: string;
  running?: boolean;
  onOpen?: () => void;
}) {
  const { t } = useTranslation();
  const { busy, error, launch } = useGameLaunch(gameId);
  const displayTitle = title ?? t("games.unknownTitle");

  return (
    <>
      <div className="relative">
        {onOpen ? (
          <button type="button" className="block w-full rounded-md focus-visible:outline-2 focus-visible:outline-ring"
            aria-label={t("games.openDetails", { title: displayTitle })} onClick={onOpen}>
            <GameThumbnail gameId={gameId} revision={revision} />
          </button>
        ) : <GameThumbnail gameId={gameId} revision={revision} />}
        {running && (
          <span className="pointer-events-none absolute top-2 left-2 flex items-center gap-1 rounded-md bg-black/80 px-2 py-1 text-xs font-medium text-white">
            <span aria-hidden="true" className="text-green-400">●</span>
            {t("games.running")}
          </span>
        )}
        <Button type="button" variant="outline" size="icon" className="absolute right-2 bottom-2"
          disabled={busy} onClick={() => void launch()} aria-label={t("games.launchOrShow", { title: displayTitle })}
          title={t("games.launchOrShowLabel")}>
          <Play aria-hidden="true" />
        </Button>
      </div>
      {error && <p role="alert" className="mt-1 break-words text-sm text-destructive">{t(error)}</p>}
    </>
  );
}
