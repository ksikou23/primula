import { useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { Disclosure } from "./RemoteSections";
import { ServeCommand } from "./ServeCommand";

export type RemoteSettingsValue = {
  enabled: boolean;
  origin: string;
  notifyConnections: boolean;
  hubOnly: boolean;
  /** Ends a stream after this long without input from a device; 0 never does. */
  idleStopMinutes: number;
};

const modes = ["stream", "hub"] as const;

const tailscale = {
  name: "Tailscale",
  url: "https://tailscale.com/download",
  description: "remoteAdmin.tailscaleRequirement",
} as const;
const gstreamer = {
  name: "GStreamer",
  url: "https://gstreamer.freedesktop.org/download/",
  description: "remoteAdmin.gstreamerRequirement",
} as const;

function Step({ number, title, children }: { number: number; title: string; children: ReactNode }) {
  return (
    <li className="space-y-3 border-t pt-4">
      <h2 className="flex items-center gap-2 text-base font-semibold">
        <span
          aria-hidden="true"
          className="flex size-6 shrink-0 items-center justify-center rounded-full bg-primary text-sm text-primary-foreground tabular-nums"
        >
          {number}
        </span>
        {title}
      </h2>
      {children}
    </li>
  );
}

/** What to do to start the remote, in order. Its settings can be changed only while it is stopped. */
export function RemoteSetup({
  settings,
  savedPort,
  disabled,
  run,
  onSettingsSaved,
  onPortSaved,
}: {
  /** Absent until loaded, as is the port. */
  settings: RemoteSettingsValue | null;
  savedPort: number | undefined;
  disabled: boolean;
  run: (action: () => Promise<void>) => Promise<void>;
  onSettingsSaved: (saved: Partial<RemoteSettingsValue>) => void;
  onPortSaved: (port: number) => void;
}) {
  const { t } = useTranslation();
  // What was entered and is not saved yet.
  const [originDraft, setOriginDraft] = useState<string | null>(null);
  const [portDraft, setPortDraft] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState(false);
  const hubOnly = settings?.hubOnly ?? false;
  const origin = originDraft ?? settings?.origin ?? "";
  const port = portDraft ?? (savedPort === undefined ? "" : String(savedPort));
  const validPort = /^[0-9]+$/.test(port) && Number(port) >= 1 && Number(port) <= 65535;
  const originChanged = settings !== null && origin !== settings.origin;
  const portChanged = savedPort !== undefined && (!validPort || Number(port) !== savedPort);

  async function openDownloadPage(url: string) {
    setDownloadError(false);
    try {
      await openUrl(url);
    } catch (reason) {
      console.error("Failed to open software download page:", reason);
      setDownloadError(true);
    }
  }

  return (
    <div className="space-y-4">
      <p className="text-muted-foreground">{t("remoteAdmin.overview")}</p>
      <section className="space-y-3 border-t pt-4">
        <h2 id="remote-mode" className="text-base font-semibold">
          {t("remoteAdmin.mode")}
        </h2>
        <RadioGroup
          aria-labelledby="remote-mode"
          value={settings ? (hubOnly ? "hub" : "stream") : null}
          disabled={disabled || !settings}
          onValueChange={(mode) =>
            void run(async () => {
              await invoke("set_remote_hub_only", { hubOnly: mode === "hub" });
              onSettingsSaved({ hubOnly: mode === "hub" });
            })
          }
        >
          {modes.map((mode) => (
            <div key={mode} className="flex items-start gap-3">
              <RadioGroupItem id={`remote-mode-${mode}`} value={mode} className="mt-0.5" />
              <div className="space-y-1">
                <label htmlFor={`remote-mode-${mode}`}>{t(`remoteAdmin.modes.${mode}`)}</label>
                <p className="text-muted-foreground">{t(`remoteAdmin.modeDescriptions.${mode}`)}</p>
              </div>
            </div>
          ))}
        </RadioGroup>
      </section>
      <ol className="space-y-4">
        <Step number={1} title={t("remoteAdmin.steps.software")}>
          <ul className="space-y-2">
            {(hubOnly ? [tailscale] : [tailscale, gstreamer]).map((software) => (
              <li key={software.name}>
                <p className="font-medium">{software.name}</p>
                <p className="text-muted-foreground">{t(software.description)}</p>
                <button
                  type="button"
                  className="inline-flex items-center gap-1 break-all text-left underline"
                  onClick={() => void openDownloadPage(software.url)}
                >
                  {software.url} <ExternalLink aria-hidden="true" size={14} />
                </button>
              </li>
            ))}
          </ul>
          {downloadError && (
            <p role="alert" className="text-destructive">
              {t("remoteAdmin.downloadError")}
            </p>
          )}
        </Step>
        <Step number={2} title={t("remoteAdmin.steps.address")}>
          <p className="text-muted-foreground">{t("remoteAdmin.originDescription")}</p>
          <div className="flex items-center gap-2">
            <Input
              id="remote-origin"
              type="url"
              placeholder="https://device.tailnet.ts.net"
              aria-label={t("remoteAdmin.origin")}
              value={origin}
              disabled={disabled || !settings}
              onChange={(event) => setOriginDraft(event.currentTarget.value)}
            />
            <Button
              type="button"
              variant="outline"
              disabled={disabled || !origin || !originChanged}
              onClick={() =>
                void run(async () => {
                  await invoke("set_remote_origin", { origin });
                  onSettingsSaved({ origin });
                })
              }
            >
              {t("remoteAdmin.saveOrigin")}
            </Button>
          </div>
          <Disclosure summary={t("remoteAdmin.portSetting")}>
            <div className="flex items-center gap-2">
              <Input
                id="remote-port"
                type="text"
                inputMode="numeric"
                className="w-32"
                aria-label={t("remoteAdmin.portSetting")}
                value={port}
                disabled={disabled || savedPort === undefined}
                aria-invalid={savedPort !== undefined && !validPort}
                onChange={(event) => setPortDraft(event.currentTarget.value)}
              />
              <Button
                type="button"
                variant="outline"
                disabled={disabled || !portChanged || !validPort}
                onClick={() =>
                  void run(async () => {
                    await invoke("set_remote_port", { port: Number(port) });
                    onPortSaved(Number(port));
                  })
                }
              >
                {t("remoteAdmin.savePort")}
              </Button>
            </div>
            <p className="text-muted-foreground">{t("remoteAdmin.portDescription")}</p>
          </Disclosure>
          {savedPort !== undefined && !validPort && (
            <p role="alert" className="text-destructive">
              {t("remoteAdmin.invalidPort")}
            </p>
          )}
        </Step>
        <Step number={3} title={t("remoteAdmin.steps.serve")}>
          {settings && savedPort !== undefined && <ServeCommand origin={settings.origin} port={savedPort} />}
          {(originChanged || portChanged) && (
            <p role="status" className="text-muted-foreground">
              {t("remoteAdmin.serveCommandUnsaved")}
            </p>
          )}
        </Step>
        <Step number={4} title={t("remoteAdmin.steps.enable")}>
          <p className="text-muted-foreground">{t("remoteAdmin.autoStartDescription")}</p>
          {portChanged && <p className="text-muted-foreground">{t("remoteAdmin.portUnsaved")}</p>}
          <Button
            type="button"
            disabled={disabled || !settings || savedPort === undefined || portChanged || !origin}
            onClick={() =>
              void run(async () => {
                await invoke("start_remote", { gameId: null, origin });
                onSettingsSaved({ enabled: true, origin });
              })
            }
          >
            {t("remoteAdmin.enable")}
          </Button>
        </Step>
      </ol>
      <div className="border-t pt-4">
        <RemoteNotes hubOnly={hubOnly} />
      </div>
    </div>
  );
}

/** What to know about using the remote. */
export function RemoteNotes({ hubOnly }: { hubOnly: boolean }) {
  const { t } = useTranslation();
  return (
    <section className="space-y-3">
      <h2 className="text-base font-semibold">{t("remoteAdmin.notes")}</h2>
      <ul className="list-disc space-y-1 pl-5 text-muted-foreground">
        <li>{t("remoteAdmin.security")}</li>
        {!hubOnly && (
          <>
            <li>{t("remoteAdmin.lockedPc")}</li>
            <li>{t("remoteAdmin.foregroundNudge")}</li>
          </>
        )}
      </ul>
    </section>
  );
}
