import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ChevronRight, ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { CopyableCommand } from "./CopyableCommand";
import { ManagedRelay } from "./ManagedRelay";
import { remoteErrorKey } from "./remoteError";

/** The packages, with how to install them. Primula's own releases are in the same list. */
const RELAY_DOWNLOAD_URL = "https://github.com/ksikou23/primula/releases?q=primula-relay";

/**
 * Manages a relay, the hub that runs without Primula on an always-on Linux PC: this PC pairs with
 * it once with an admin PIN, then manages its devices, PCs, passkeys and log as it does its own.
 */
export function RelaySettings() {
  const { t } = useTranslation();
  // `undefined` while loading, and `null` when this PC manages no relay.
  const [relay, setRelay] = useState<string | null | undefined>(undefined);
  const [origin, setOrigin] = useState("");
  const [pin, setPin] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [downloadError, setDownloadError] = useState(false);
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

  async function openDownloadPage() {
    setDownloadError(false);
    try {
      await openUrl(RELAY_DOWNLOAD_URL);
    } catch (reason) {
      console.error("Failed to open the relay's download page:", reason);
      if (mounted.current) setDownloadError(true);
    }
  }

  return (
    <div className="space-y-4">
      {relay === null && (
        <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
          <div className="space-y-2 text-sm text-muted-foreground">
            <p>{t("relayAdmin.overview")}</p>
            <ul className="list-disc space-y-1 pl-5">
              <li>{t("relayAdmin.benefits.alwaysOn")}</li>
              <li>{t("relayAdmin.benefits.registerOnce")}</li>
              <li>{t("relayAdmin.benefits.lightweight")}</li>
            </ul>
            <p>{t("relayAdmin.singlePc")}</p>
          </div>
          <section className="space-y-2 border-t pt-4">
            <h2 className="text-base font-semibold">{t("relayAdmin.install")}</h2>
            <p className="text-sm text-muted-foreground">{t("relayAdmin.installDescription")}</p>
            <button
              type="button"
              className="inline-flex items-center gap-1 text-left text-sm break-all underline"
              onClick={() => void openDownloadPage()}
            >
              {RELAY_DOWNLOAD_URL} <ExternalLink aria-hidden="true" size={14} className="shrink-0" />
            </button>
            {downloadError && (
              <p role="alert" className="text-sm text-destructive">
                {t("remoteAdmin.downloadError")}
              </p>
            )}
            <p className="text-sm text-muted-foreground">{t("relayAdmin.setupDescription")}</p>
            <CopyableCommand command="sudo primula-relay setup" />
          </section>
          <section className="space-y-2 border-t pt-4">
            <h2 className="text-base font-semibold">{t("relayAdmin.connect")}</h2>
            <p className="text-sm text-muted-foreground">{t("relayAdmin.connectDescription")}</p>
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
                maxLength={6}
                autoComplete="off"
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
            <details className="group/pin text-sm">
              <summary className="flex w-fit cursor-pointer list-none items-center gap-1 rounded-md text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50">
                <ChevronRight
                  aria-hidden="true"
                  className="size-4 shrink-0 transition-transform group-open/pin:rotate-90"
                />
                {t("relayAdmin.noPin")}
              </summary>
              <div className="space-y-2 pt-2">
                <p className="text-muted-foreground">{t("relayAdmin.noPinDescription")}</p>
                <CopyableCommand command="sudo primula-relay admin-pin" />
              </div>
            </details>
          </section>
        </section>
      )}
      {relay && (
        <ManagedRelay
          key={relay}
          origin={relay}
          forgetting={busy}
          onForget={() =>
            void run(async () => {
              await invoke("forget_managed_relay");
              if (mounted.current) setRelay(null);
            })
          }
        />
      )}
      {error && (
        <p role="alert" className="break-all text-sm text-destructive">
          {t("relayAdmin.error")}: {errorKey ? t(errorKey) : error}
        </p>
      )}
    </div>
  );
}
