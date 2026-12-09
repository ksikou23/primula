import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  OPTIONS_REFRESH_MS,
  PasskeyRequestError,
  registrationOptions,
  requestRegistration,
  sendRegistration,
  type RegistrationOptions,
} from "./passkeyApi";

type Props = {
  /** Called once the passkey is registered, which also unlocks the device. */
  onRegistered: () => void;
  onUnauthorized: () => void;
};

/**
 * Registers a passkey while the PC accepts one. Shown whether or not the device is locked, so the owner can register
 * before turning the lock on. Options are fetched ahead of the tap for the same reason as on the lock screen.
 */
export function RegisterPasskey({ onRegistered, onUnauthorized }: Props) {
  const { t } = useTranslation();
  const [options, setOptions] = useState<RegistrationOptions | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");

  const failed = useCallback(
    (reason: unknown) => {
      if (reason instanceof PasskeyRequestError && reason.message === "unauthorized") onUnauthorized();
      else if (reason instanceof DOMException && reason.name === "NotAllowedError")
        setMessage(t("remote.passkeyCancelled"));
      else if (reason instanceof DOMException && reason.name === "InvalidStateError")
        setMessage(t("remote.passkeyAlreadyRegistered"));
      else {
        console.error("Remote passkey registration failed:", reason);
        setMessage(t("remote.registerPasskeyError"));
      }
    },
    [onUnauthorized, t],
  );

  const load = useCallback(async () => {
    try {
      setOptions(await registrationOptions());
    } catch (reason) {
      setOptions(null);
      // The PC closed registration meanwhile; the session check hides the button.
      if (!(reason instanceof PasskeyRequestError && reason.message === "registration_closed")) failed(reason);
    }
  }, [failed]);

  useEffect(() => {
    void load();
    const timer = window.setInterval(() => void load(), OPTIONS_REFRESH_MS);
    return () => window.clearInterval(timer);
  }, [load]);

  function registerNow() {
    if (!options || busy) return;
    setBusy(true);
    setMessage("");
    const credential = requestRegistration(options);
    void (async () => {
      try {
        await sendRegistration(await credential);
        onRegistered();
      } catch (reason) {
        failed(reason);
        void load();
      } finally {
        setBusy(false);
      }
    })();
  }

  return (
    <>
      {message && <p role="alert">{message}</p>}
      <button type="button" disabled={!options || busy} onClick={registerNow}>
        {t("remote.registerPasskey")}
      </button>
    </>
  );
}
