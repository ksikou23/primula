import { useCallback, useEffect, useRef, useState } from "react";
import { Lock } from "lucide-react";
import { useTranslation } from "react-i18next";
import {
  OPTIONS_REFRESH_MS,
  PasskeyRequestError,
  requestAssertion,
  sendAssertion,
  unlockOptions,
  type UnlockOptions,
} from "./passkeyApi";
import { RegisterPasskey } from "./RegisterPasskey";

/**
 * How long to wait before asking for the passkey without a tap. iPadOS stops its animation of opening the app while the
 * passkey prompt shows, leaving the page scaled up behind it, so the prompt waits for the animation to end.
 */
const AUTO_UNLOCK_DELAY_MS = 700;

type Props = {
  /** Whether to ask for the passkey as soon as the lock screen shows, without waiting for a tap. */
  autoUnlock: boolean;
  /** Whether the PC accepts a passkey registration now. */
  registrationOpen: boolean;
  /** Called once the device is unlocked, or no longer needs to be. */
  onUnlocked: () => void;
  onUnauthorized: () => void;
};

/**
 * Asks for a passkey before the remote can be used. Options are fetched ahead of the tap, because Safari shows passkeys
 * only when they are requested directly from a tap, without waiting for the network first.
 *
 * Safari also allows one request without a tap per page load, so the lock screen asks by itself shortly after the app
 * opens or comes back to the screen. If Safari refuses, the unlock button remains.
 */
export function LockScreen({ autoUnlock, registrationOpen, onUnlocked, onUnauthorized }: Props) {
  const { t } = useTranslation();
  const [unlock, setUnlock] = useState<UnlockOptions | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  /** Whether to ask without a tap once fresh options arrive. */
  const askOnLoad = useRef(autoUnlock && !document.hidden);
  /** When the app last came to the screen, from which the automatic request waits `AUTO_UNLOCK_DELAY_MS`. */
  const shownAt = useRef(performance.now());
  const autoTimer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(autoTimer.current), []);

  const failed = useCallback(
    (reason: unknown, fallback: string) => {
      const code = reason instanceof Error ? reason.message : "";
      if (reason instanceof PasskeyRequestError && code === "unauthorized") onUnauthorized();
      else if (reason instanceof PasskeyRequestError && code === "not_required") onUnlocked();
      else if (reason instanceof DOMException && reason.name === "NotAllowedError")
        setMessage(t("remote.passkeyCancelled"));
      else {
        console.error("Remote passkey request failed:", reason);
        setMessage(t(fallback));
      }
    },
    [onUnauthorized, onUnlocked, t],
  );

  const loadUnlock = useCallback(async () => {
    try {
      setUnlock(await unlockOptions());
    } catch (reason) {
      setUnlock(null);
      failed(reason, "remote.unlockUnavailable");
    }
  }, [failed]);

  useEffect(() => {
    void loadUnlock();
    const timer = window.setInterval(() => void loadUnlock(), OPTIONS_REFRESH_MS);
    // Timers stop in the background, so the options may have expired by the time the app is back.
    const visibility = () => {
      if (document.hidden) return;
      askOnLoad.current = true;
      shownAt.current = performance.now();
      void loadUnlock();
    };
    document.addEventListener("visibilitychange", visibility);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [loadUnlock]);

  function unlockNow(automatic = false) {
    window.clearTimeout(autoTimer.current);
    if (!unlock || busy) return;
    setBusy(true);
    setMessage("");
    const credential = requestAssertion(unlock);
    void (async () => {
      try {
        await sendAssertion(await credential);
        onUnlocked();
      } catch (reason) {
        // Safari refuses a request without a tap the same way as a cancel, so a refused automatic request says nothing.
        if (automatic && reason instanceof DOMException && reason.name === "NotAllowedError") return;
        failed(reason, reason instanceof PasskeyRequestError ? "remote.unlockRejected" : "remote.unlockError");
        // A challenge is answered once, whatever the outcome.
        void loadUnlock();
      } finally {
        setBusy(false);
      }
    })();
  }

  useEffect(() => {
    if (!unlock || !askOnLoad.current || document.hidden) return;
    askOnLoad.current = false;
    if (unlock.credentialIds.length === 0) return;
    const wait = Math.max(0, shownAt.current + AUTO_UNLOCK_DELAY_MS - performance.now());
    autoTimer.current = window.setTimeout(() => {
      if (!document.hidden) unlockNow(true);
    }, wait);
    // Only fresh options start a request; unlockNow changes with every render.
    // eslint-disable-next-line react-hooks/exhaustive-deps -- see above
  }, [unlock]);

  const noPasskeys = unlock?.credentialIds.length === 0;
  return (
    // The whole panel goes where iOS shows its "Use passkey" button, so the thumb is already there: the bottom on a
    // portrait iPhone, the middle on a landscape iPhone or an iPad, and the top with a mouse.
    <section className="remote-lock-screen">
      <Lock className="remote-lock-icon" aria-hidden="true" />
      <h2>{t("remote.lockTitle")}</h2>
      <p>{t(noPasskeys ? "remote.noPasskeys" : "remote.lockDescription")}</p>
      {message && <p role="alert">{message}</p>}
      <div className="remote-lock-buttons">
        {!noPasskeys && (
          <button type="button" disabled={!unlock || busy} onClick={() => unlockNow()}>
            {t("remote.unlock")}
          </button>
        )}
        {registrationOpen && <RegisterPasskey onRegistered={onUnlocked} onUnauthorized={onUnauthorized} />}
      </div>
    </section>
  );
}
