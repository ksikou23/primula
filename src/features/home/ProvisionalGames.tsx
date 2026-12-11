import { useEffect, useRef, useState } from "react";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { watchBackendChanges } from "@/lib/backendChanges";
import { useSettingsSnapshot } from "@/settings";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { ErogamescapeLinkDialog } from "../games/ErogamescapeLinkDialog";
import { gameRegistrationEvents } from "../games/gameRegistrationEvents";
import { formatPlaytime } from "../playtime/playtime";

type ProvisionalGame = {
  gameId: string;
  title: string;
  executablePath: string;
  engine: string | null;
  /** Where the title that is in ErogameScape's game list was found. */
  titleMatch: "window" | "installation" | null;
  totalSeconds: number;
};

const errorKeys = ["duplicate", "invalid_title", "not_found"];

const backdropClass = "fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs";
const popupClass =
  "fixed top-1/2 left-1/2 z-50 flex w-[calc(100%-2rem)] max-w-lg -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg";

/** Games found while running, which the user registers or rejects here. Shows nothing without any. */
export function ProvisionalGames() {
  const { t } = useTranslation();
  const { values, playtime } = useSettingsSnapshot();
  const [games, setGames] = useState<ProvisionalGame[]>([]);
  const [confirming, setConfirming] = useState<ProvisionalGame | null>(null);
  const [title, setTitle] = useState("");
  /** Set once Sandboxie could not be detected, so that registering again accepts that. */
  const [unverified, setUnverified] = useState(false);
  const [dismissing, setDismissing] = useState<ProvisionalGame | null>(null);
  const [error, setError] = useState<string | null>(null);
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
    setConfirming(null);
    setDismissing(null);
    setUnverified(false);
    setError(null);
  }

  async function run(operation: () => Promise<void>) {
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
        setUnverified(true);
      } else if (typeof reason === "string" && errorKeys.includes(reason)) {
        setError(reason);
      } else {
        console.error("Failed to change a provisional game:", reason);
        setError("default");
      }
    } finally {
      busyRef.current = false;
      setBusy(false);
    }
  }

  function register(game: ProvisionalGame, allowUnverified: boolean) {
    return run(async () => {
      // The dialog shows every failure, so the home screen needs no notice for it.
      const gameId = await trackErogamescapeOperation(
        () => invoke<string>("confirm_provisional_game", { gameId: game.gameId, title, allowUnverified }),
        { reportFailure: false },
      );
      gameRegistrationEvents.dispatchEvent(new Event("change"));
      if (values.erogamescapeOnRegistration) setLinkGameId(gameId);
    });
  }

  const errorMessage = error !== null && (
    <p role="alert" className="text-sm text-destructive">
      {t(`home.provisional.errors.${error}`)}
    </p>
  );

  return (
    <>
      {linkGameId && <ErogamescapeLinkDialog gameId={linkGameId} onClose={() => setLinkGameId(null)} />}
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
                    onClick={() => {
                      setTitle(game.title);
                      setConfirming(game);
                    }}
                  >
                    {t("home.provisional.register")}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    aria-label={t("home.provisional.dismissLabel", { title: game.title })}
                    onClick={() => setDismissing(game)}
                  >
                    {t("home.provisional.dismiss")}
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        </section>
      )}
      <Dialog.Root
        open={confirming !== null}
        onOpenChange={(open) => {
          if (!open) close();
        }}
      >
        <Dialog.Portal>
          <Dialog.Backdrop className={backdropClass} />
          <Dialog.Popup className={popupClass}>
            <Dialog.Title className="text-lg font-semibold">
              {t(unverified ? "home.sandboxieDetectionTitle" : "home.provisional.registerTitle")}
            </Dialog.Title>
            {confirming && (
              <form
                className="flex flex-col gap-4"
                onSubmit={(event) => {
                  event.preventDefault();
                  void register(confirming, unverified);
                }}
              >
                {unverified ? (
                  <p className="text-sm text-muted-foreground">{t("home.sandboxieDetectionDescription")}</p>
                ) : (
                  <>
                    <div className="space-y-1">
                      <p className="text-sm font-medium">{t("home.gameFile.executable")}</p>
                      <p className="text-sm break-all text-muted-foreground">{confirming.executablePath}</p>
                    </div>
                    <label className="space-y-1">
                      <span className="text-sm font-medium">{t("home.gameFile.gameTitle")}</span>
                      <Input
                        autoFocus
                        value={title}
                        disabled={busy}
                        onChange={(event) => setTitle(event.target.value)}
                      />
                    </label>
                  </>
                )}
                {errorMessage}
                <div className="flex justify-end gap-2">
                  <Button type="button" variant="outline" disabled={busy} onClick={close}>
                    {t("common.cancel")}
                  </Button>
                  <Button
                    type="submit"
                    variant={unverified ? "destructive" : "default"}
                    disabled={busy || title.trim() === ""}
                  >
                    {t(unverified ? "home.sandboxieRegisterNormal" : "home.provisional.register")}
                  </Button>
                </div>
              </form>
            )}
          </Dialog.Popup>
        </Dialog.Portal>
      </Dialog.Root>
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
                  void run(() => invoke("dismiss_provisional_game", { gameId: dismissing.gameId }));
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
