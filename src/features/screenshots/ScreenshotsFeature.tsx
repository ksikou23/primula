import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Info } from "lucide-react";
import { useTranslation } from "react-i18next";
import { BackButton } from "@/components/BackButton";
import { Button } from "@/components/ui/button";
import { useGameData } from "@/gameData";
import { watchBackendChanges } from "@/lib/backendChanges";
import type { InitialGameDetails } from "../games/GameDetailFeature";
import { GameThumbnail } from "../games/GameThumbnail";
import { ScreenshotGallery } from "./ScreenshotGallery";
import { cachedThumbnail, loadThumbnail, type Screenshot } from "./screenshots";

type ScreenshotGame = { gameId: string; count: number; latest: Screenshot };

/** The games with screenshots, the most recently taken first, and then one game's screenshots. */
export function ScreenshotsFeature({
  screenshotGame,
  onSelectScreenshotGame,
  onOpenGame,
}: {
  screenshotGame: string | null;
  onSelectScreenshotGame: (gameId: string | null) => void;
  onOpenGame: (gameId: string, initialGame?: InitialGameDetails) => void;
}) {
  const { t, i18n } = useTranslation();
  const { data } = useGameData();
  const [games, setGames] = useState<ScreenshotGame[] | null>(null);
  const [loadError, setLoadError] = useState(false);

  useEffect(() => {
    let cancelled = false;
    async function load() {
      try {
        const next = await invoke<ScreenshotGame[]>("list_screenshot_games");
        if (!cancelled) {
          setGames(next);
          setLoadError(false);
        }
        return true;
      } catch (error) {
        console.error("Failed to list the games with screenshots:", error);
        if (!cancelled) setLoadError(true);
        return false;
      }
    }
    const stop = watchBackendChanges("screenshots-changed", load, { reloadOnFocus: true, retryMs: 5000 });
    return () => {
      cancelled = true;
      stop();
    };
  }, []);

  const language = i18n.resolvedLanguage ?? i18n.language;
  // A game only appears once its title is known, which the game list brings.
  const listed = (games ?? []).flatMap((game) => {
    const details = data?.gamesById.get(game.gameId);
    return details ? [{ ...game, details, title: details.title ?? t("games.unknownTitle") }] : [];
  });
  const selected = screenshotGame === null ? null : data?.gamesById.get(screenshotGame);

  return (
    <section className="mx-auto w-full max-w-[1856px] space-y-6">
      <div className="space-y-1">
        <h1 className="text-2xl font-semibold tracking-tight">{t("navigation.screenshots")}</h1>
        {screenshotGame === null && <p className="text-sm text-muted-foreground">{t("screenshots.pageDescription")}</p>}
      </div>
      {screenshotGame !== null ? (
        <div className="space-y-4">
          <div className="flex flex-wrap gap-2">
            <BackButton label={t("screenshots.backToList")} onBack={() => onSelectScreenshotGame(null)} />
            {selected && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() =>
                  onOpenGame(selected.gameId, {
                    title: selected.title,
                    executablePath: selected.executablePath,
                    linkedId: selected.linkedId,
                  })
                }
              >
                <Info aria-hidden="true" />
                {t("screenshots.openDetails")}
              </Button>
            )}
          </div>
          {selected && <p className="text-lg font-semibold">{selected.title ?? t("games.unknownTitle")}</p>}
          <ScreenshotGallery gameId={screenshotGame} showAllAtFirst />
        </div>
      ) : loadError && !games ? (
        <p role="alert" className="text-sm text-destructive">
          {t("screenshots.gamesLoadError")}
        </p>
      ) : games && listed.length === 0 ? (
        <p className="text-sm text-muted-foreground">{t("screenshots.noGames")}</p>
      ) : (
        <ul className="grid grid-cols-2 gap-4 sm:grid-cols-3 xl:grid-cols-4 2xl:grid-cols-5">
          {listed.map((game) => (
            <li key={game.gameId}>
              <button
                type="button"
                onClick={() => onSelectScreenshotGame(game.gameId)}
                className="group block w-full rounded-md text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
              >
                <span className="relative block">
                  <LatestScreenshot gameId={game.gameId} screenshot={game.latest} />
                  {/* The game's own image over a corner, as a screenshot alone may not tell which game it is. */}
                  <span className="absolute bottom-2 left-2 block w-[24%] min-w-12 overflow-hidden rounded-md shadow-md ring-2 ring-background">
                    <GameThumbnail gameId={game.gameId} revision="0" deferUntilVisible />
                  </span>
                </span>
                <span className="mt-2 block truncate font-medium group-hover:underline">{game.title}</span>
                <span className="block text-xs text-muted-foreground tabular-nums">
                  {t("screenshots.count", { count: game.count })}
                  {" · "}
                  {new Date(game.latest.modifiedAt).toLocaleString(language, {
                    dateStyle: "medium",
                    timeStyle: "short",
                  })}
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function LatestScreenshot({ gameId, screenshot }: { gameId: string; screenshot: Screenshot }) {
  const [url, setUrl] = useState(() => cachedThumbnail(screenshot));

  useEffect(() => {
    const cached = cachedThumbnail(screenshot);
    setUrl(cached);
    if (cached) return;
    let cancelled = false;
    loadThumbnail(gameId, screenshot).then(
      (next) => {
        if (!cancelled) setUrl(next);
      },
      (error: unknown) => console.error("Failed to load a screenshot thumbnail:", error),
    );
    return () => {
      cancelled = true;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the path and time identify the screenshot
  }, [gameId, screenshot.path, screenshot.modifiedAt]);

  return (
    <span className="block aspect-video w-full overflow-hidden rounded-md border border-border bg-muted">
      {url && <img src={url} alt="" className="size-full object-cover" draggable={false} />}
    </span>
  );
}
