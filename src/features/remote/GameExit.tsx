import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { remoteTitle } from "./sessionApi";
import { useModalDialog } from "./useModalDialog";

export type GameExitTarget = { targetId: string; title: string | null };

/**
 * Closing or terminating the streamed game: first the PC names the window it would act on, then the user
 * confirms how to exit it. Failures go to setError; a request answered after reconnecting is ignored.
 */
export function useGameExit({
  request,
  generation,
  setError,
  endNotice,
}: {
  request: (path: string, body: object) => Promise<unknown>;
  generation: { readonly current: number };
  setError: (error: string) => void;
  endNotice: string;
}) {
  const { t } = useTranslation();
  const [target, setTarget] = useState<GameExitTarget | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const pending = useRef(false);
  // The stream end notice already tells the outcome, so drop the exit request notice whichever arrives first.
  useEffect(() => {
    if (endNotice && notice) setNotice("");
  }, [endNotice, notice]);

  function reportError(reason: unknown) {
    console.error("Remote game exit failed:", reason);
    const code = reason instanceof Error ? reason.message : "";
    if (code === "unauthorized") return;
    const known = [
      "game_not_running",
      "game_exit_unavailable",
      "game_target_changed",
      "game_window_changed",
      "game_terminate_timeout",
      "unknown_outcome",
    ];
    setError(t(known.includes(code) ? `remote.gameErrors.${code}` : "remote.gameExitError"));
  }

  async function prepare() {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setNotice("");
    setError("");
    const current = generation.current;
    try {
      const value = await request("/api/game/exit/prepare", {});
      if (current !== generation.current) return;
      if (
        !value ||
        typeof value !== "object" ||
        !("targetId" in value) ||
        typeof value.targetId !== "string" ||
        !("title" in value) ||
        (value.title !== null && typeof value.title !== "string")
      ) {
        throw new Error("Invalid game exit target");
      }
      setTarget({ targetId: value.targetId, title: remoteTitle({ ...value, title: value.title }) });
    } catch (reason) {
      if (current === generation.current) reportError(reason);
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }

  async function exit(force: boolean) {
    if (!target || pending.current) return;
    const targetId = target.targetId;
    pending.current = true;
    setBusy(true);
    setTarget(null);
    setNotice("");
    setError("");
    try {
      await request(force ? "/api/game/exit/terminate" : "/api/game/exit/close", { targetId });
      setNotice(t(force ? "remote.gameTerminated" : "remote.gameCloseRequested"));
    } catch (reason) {
      reportError(reason);
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }

  const cancel = useCallback(() => setTarget(null), []);
  return { target, busy, notice, prepare, exit, cancel };
}

export function GameExitDialog({
  target,
  onCancel,
  onExit,
}: {
  target: GameExitTarget;
  onCancel: () => void;
  onExit: (force: boolean) => void;
}) {
  const { t } = useTranslation();
  const dialog = useRef<HTMLDialogElement>(null);
  useModalDialog(dialog, true);
  return (
    <dialog
      ref={dialog}
      className="remote-confirm"
      aria-labelledby="remote-game-exit-title"
      onCancel={(event) => {
        event.preventDefault();
        onCancel();
      }}
    >
      <h2 id="remote-game-exit-title">
        {t("remote.gameExitConfirmation", { title: target.title || t("remote.untitledGame") })}
      </h2>
      <dl>
        <dt>{t("remote.closeGame")}</dt>
        <dd>{t("remote.closeGameHint")}</dd>
        <dt>{t("remote.forceExitGame")}</dt>
        <dd>{t("remote.forceExitGameHint")}</dd>
      </dl>
      <div className="controls">
        <button data-autofocus onClick={onCancel}>
          {t("remote.cancelExitGame")}
        </button>
        <button onClick={() => onExit(false)}>{t("remote.closeGame")}</button>
        <button className="remote-confirm-danger" onClick={() => onExit(true)}>
          {t("remote.forceExitGame")}
        </button>
      </div>
    </dialog>
  );
}
