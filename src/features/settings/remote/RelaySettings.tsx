import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { RemoteAccess } from "./RemoteAccess";
import { RemoteAuditLog } from "./RemoteAuditLog";
import { remoteErrorKey } from "./remoteError";

/**
 * Manages a relay, the hub that runs without Primula on an always-on Linux PC: this PC pairs with
 * it once with an admin PIN, then manages its devices, PCs, passkeys and log as it does its own.
 */
export function RelaySettings() {
  const { t } = useTranslation();
  // `undefined` while loading, and `null` when this PC manages no relay.
  const [relay, setRelay] = useState<string | null | undefined>(undefined);
  // `null` when the relay is too old to tell its version.
  const [version, setVersion] = useState<string | null | undefined>(undefined);
  const [origin, setOrigin] = useState("");
  const [pin, setPin] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const errorKey = remoteErrorKey(error);
  const mounted = useRef(false);

  useEffect(() => {
    mounted.current = true;
    invoke<string | null>("get_managed_relay")
      .then((current) => {
        if (mounted.current) setRelay(current);
      })
      .catch((reason: unknown) => {
        console.error("Failed to load the managed relay:", reason);
        if (mounted.current) setError(String(reason));
      });
    return () => {
      mounted.current = false;
    };
  }, []);

  useEffect(() => {
    if (!relay) return;
    let current = true;
    setVersion(undefined);
    invoke<string>("get_managed_relay_version")
      .then((value) => {
        if (current) setVersion(value);
      })
      .catch((reason: unknown) => {
        console.error("Failed to load the relay's version:", reason);
        // A relay that cannot be reached is reported by the lists below.
        if (current && String(reason) === "relay_invalid_response") setVersion(null);
      });
    return () => {
      current = false;
    };
  }, [relay]);

  async function run(action: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await action();
    } catch (reason) {
      console.error("Relay operation failed:", reason);
      if (mounted.current) setError(String(reason));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }

  return (
    <div className="space-y-4">
      <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
        <h2 className="text-base font-semibold">{t("relayAdmin.title")}</h2>
        <p className="text-sm text-muted-foreground">{t("relayAdmin.overview")}</p>
        {relay === null && (
          <section className="space-y-2 border-t pt-4">
            <h3 className="text-sm font-semibold">{t("relayAdmin.connect")}</h3>
            <p className="text-sm text-muted-foreground">{t("relayAdmin.connectDescription")}</p>
            <pre className="overflow-x-auto rounded-md bg-muted px-3 py-2 font-mono text-sm">
              sudo primula-relay admin-pin
            </pre>
            <div className="flex flex-wrap items-center gap-2">
              <Input
                id="relay-origin"
                type="url"
                className="min-w-0 flex-1"
                placeholder="https://relay.tailnet.ts.net"
                aria-label={t("relayAdmin.origin")}
                value={origin}
                disabled={busy}
                onChange={(event) => setOrigin(event.currentTarget.value)}
              />
              <Input
                id="relay-pin"
                type="text"
                inputMode="numeric"
                className="w-32"
                placeholder={t("relayAdmin.adminPin")}
                aria-label={t("relayAdmin.adminPin")}
                value={pin}
                disabled={busy}
                onChange={(event) => setPin(event.currentTarget.value)}
              />
              <Button
                type="button"
                disabled={busy || !origin || !pin}
                onClick={() =>
                  void run(async () => {
                    const paired = await invoke<string>("pair_managed_relay", { origin, pin });
                    if (!mounted.current) return;
                    setRelay(paired);
                    setOrigin("");
                    setPin("");
                  })
                }
              >
                {t("relayAdmin.pair")}
              </Button>
            </div>
          </section>
        )}
        {relay && (
          <>
            <div className="flex flex-wrap items-center justify-between gap-2 border-t pt-4">
              <p className="break-all text-sm">
                {t("relayAdmin.origin")}: {relay}
              </p>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={busy}
                onClick={() =>
                  void run(async () => {
                    await invoke("forget_managed_relay");
                    if (mounted.current) setRelay(null);
                  })
                }
              >
                {t("relayAdmin.forget")}
              </Button>
            </div>
            {version !== undefined && (
              <p className="text-sm">
                {t("relayAdmin.version")}: {version ?? t("relayAdmin.versionUnknown")}
              </p>
            )}
            <p className="text-sm text-muted-foreground">{t("relayAdmin.forgetDescription")}</p>
            <RemoteAccess key={relay} relay />
          </>
        )}
        {error && (
          <p role="alert" className="break-all text-sm text-destructive">
            {t("relayAdmin.error")}: {errorKey ? t(errorKey) : error}
          </p>
        )}
      </section>
      {relay && <RemoteAuditLog key={relay} relay />}
    </div>
  );
}
