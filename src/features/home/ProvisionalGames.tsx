import { useEffect, useRef, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { watchBackendChanges } from "@/lib/backendChanges";
import { useSettingsSnapshot } from "@/settings";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { GameLinkDialog } from "../games/GameLinkDialog";
import { askFirstVersion } from "../games/firstVersion";
import { gameRegistrationEvents } from "../games/gameRegistrationEvents";
import { formatPlaytime } from "../playtime/playtime";

type ProvisionalGame = {
  gameId: string;
  title: string;
  executablePath: string;
  engine: string | null;
  /** Where the title that is in the game list searched was found. */
  titleMatch: "window" | "installation" | null;
  totalSeconds: number;
};

const errorKeys = ["duplicate", "not_found"];

const backdropClass = "fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs";
const popupClass =
  "fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg";

/** Games found while running, which the user registers or rejects here. Shows nothing without any. */
export function ProvisionalGames() {
  const { t } = useTranslation();
  const { values, playtime } = useSettingsSnapshot();
  const [games, setGames] = useState<ProvisionalGame[]>([]);
  /** The game Sandboxie could not be detected for, which is registered only once the user accepts that. */
  const [unverified, setUnverified] = useState<ProvisionalGame | null>(null);
  const [dismissing, setDismissing] = useState<ProvisionalGame | null>(null);
  const [error, setError] = useState<{ gameId: string; key: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const [linkGameId, setLinkGameId] = useState<string | null>(null);

  useEffect(
    () =>
      watchBackendChanges(
        ["provisional-games-changed", "playtime-saved"],
        async () => {
          try {
            setGames(await invoke<ProvisionalGame[]>("list_provisional_games"));
            return true;
          } catch (reason) {
            console.error("Failed to load provisional games:", reason);
            return false;
          }
        },
        { retryMs: 5000 },
      ),
    [],
  );

  function close() {
    if (busyRef.current) return;
    setDismissing(null);
    setUnverified(null);
    setError(null);
  }

  async function run(game: ProvisionalGame, operation: () => Promise<void>) {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setError(null);
    try {
      await operation();
      busyRef.current = false;
      close();
    } catch (reason) {
      if (reason === "sandboxie_detection_error") {
        setUnverified(game);
        return;
      }
      setUnverified(null);
      if (typeof reason === "string" && errorKeys.includes(reason)) {
        setError({ gameId: game.gameId, key: reason });
      } else {
        console.error("Failed to change a provisional game:", reason);
        setError({ gameId: game.gameId, key: "default" });
      }
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  function register(game: ProvisionalGame, allowUnverified: boolean) {
    return run(game, async () => {
      // The list shows every failure, so the home screen needs no notice for it.
      const gameId = await trackErogamescapeOperation(
        () => invoke<string>("confirm_provisional_game", { gameId: game.gameId, title: game.title, allowUnverified }),
        { reportFailure: false },
      );
      gameRegistrationEvents.dispatchEvent(new Event("change"));
      await askFirstVersion(gameId);
      if (values.erogamescapeOnRegistration) setLinkGameId(gameId);
    });
  }

  const errorMessage = error !== null && (
    <p role="alert" className="text-sm text-destructive">
      {t(`home.provisional.errors.${error.key}`)}
    </p>
  );

  return (
    <>
      {linkGameId && <GameLinkDialog gameId={linkGameId} onClose={() => setLinkGameId(null)} />}
      {games.length > 0 && (
        <section className="space-y-4">
          <h2 className="text-lg font-semibold">{t("home.provisional.title")}</h2>
          <p className="text-sm text-muted-foreground">{t("home.provisional.description")}</p>
          <ul className="space-y-2">
            {games.map((game) => (
              <li
                key={game.gameId}
                className="space-y-3 rounded-lg border border-border bg-card p-4 text-card-foreground"
              >
                <div className="space-y-1">
                  <p className="font-medium break-words">{game.title}</p>
                  <p className="text-xs break-all text-muted-foreground">{game.executablePath}</p>
                  <p className="text-sm text-muted-foreground">
                    {[
                      game.engine !== null && t("home.provisional.engine", { engine: game.engine }),
                      game.titleMatch !== null && t(`home.provisional.titleMatch.${game.titleMatch}`),
                    ]
                      .filter(Boolean)
                      .join(" / ")}
                  </p>
                  <p className="text-sm text-muted-foreground">
                    {t("home.provisional.playtime", { time: formatPlaytime(game.totalSeconds, playtime, t) })}
                  </p>
                </div>
                <div className="flex flex-wrap gap-2">
                  <Button
                    size="sm"
                    aria-label={t("home.provisional.registerLabel", { title: game.title })}
                    disabled={busy}
                    onClick={() => void register(game, false)}
                  >
                    {t("home.provisional.register")}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    aria-label={t("home.provisional.dismissLabel", { title: game.title })}
                    disabled={busy}
                    onClick={() => {
                      setError(null);
                      setDismissing(game);
                    }}
                  >
                    {t("home.provisional.dismiss")}
                  </Button>
                </div>
                {dismissing === null && error?.gameId === game.gameId && errorMessage}
              </li>
            ))}
          </ul>
        </section>
      )}
      <AlertDialog.Root
        open={unverified !== null}
        onOpenChange={(open) => {
          if (!open) close();
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className={backdropClass} />
          <AlertDialog.Popup className={popupClass}>
            <AlertDialog.Title className="text-lg font-semibold">{t("home.sandboxieDetectionTitle")}</AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t("home.sandboxieDetectionDescription")}
            </AlertDialog.Description>
            <div className="flex justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" disabled={busy} />}>
                {t("common.cancel")}
              </AlertDialog.Close>
              <Button
                type="button"
                variant="destructive"
                disabled={busy}
                onClick={() => {
                  if (unverified) void register(unverified, true);
                }}
              >
                {t("home.sandboxieRegisterNormal")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
      <AlertDialog.Root
        open={dismissing !== null}
        onOpenChange={(open) => {
          if (!open) close();
        }}
      >
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className={backdropClass} />
          <AlertDialog.Popup className={popupClass}>
            <AlertDialog.Title className="text-lg font-semibold">
              {t("home.provisional.dismissTitle")}
            </AlertDialog.Title>
            <AlertDialog.Description className="text-sm text-muted-foreground">
              {t("home.provisional.dismissDescription", { title: dismissing?.title })}
            </AlertDialog.Description>
            {errorMessage}
            <div className="flex justify-end gap-2">
              <AlertDialog.Close render={<Button type="button" variant="outline" disabled={busy} />}>
                {t("common.cancel")}
              </AlertDialog.Close>
              <Button
                type="button"
                variant="destructive"
                disabled={busy}
                onClick={() => {
                  if (!dismissing) return;
                  void run(dismissing, () => invoke("dismiss_provisional_game", { gameId: dismissing.gameId }));
                }}
              >
                {t("home.provisional.dismiss")}
              </Button>
            </div>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </>
  );
}
