import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { setUiSetting, useSettingsSnapshot, type PeerGameOpener } from "@/settings";
import { ActionSection } from "./RemoteSections";

type RemoteAppStatus = { installed: boolean; name: string | null; several: boolean };

const openers: PeerGameOpener[] = ["window", "browser", "app"];

/** Where the games of the registered PCs open, when they are chosen in Primula's game list. */
export function PeerGameOpenerSettings() {
  const { t } = useTranslation();
  const { values, saving } = useSettingsSnapshot();
  const [app, setApp] = useState<RemoteAppStatus | null>(null);

  useEffect(() => {
    let active = true;
    invoke<RemoteAppStatus>("get_remote_app_status")
      .then((status) => {
        if (active) setApp(status);
      })
      .catch((reason: unknown) => console.error("Failed to check the remote app:", reason));
    return () => {
      active = false;
    };
  }, []);

  return (
    <ActionSection title={t("remoteAdmin.peerGameOpener.title")}>
      <p id="peer-game-opener" className="text-muted-foreground">
        {t("remoteAdmin.peerGameOpener.description")}
      </p>
      <RadioGroup
        aria-labelledby="peer-game-opener"
        value={values.peerGameOpener}
        disabled={Boolean(saving.peerGameOpener)}
        onValueChange={(value) => void setUiSetting("peerGameOpener", value as PeerGameOpener)}
      >
        {openers.map((opener) => (
          <div key={opener} className="flex items-start gap-3">
            <RadioGroupItem
              id={`peer-game-opener-${opener}`}
              value={opener}
              disabled={opener === "app" && app !== null && !app.installed && values.peerGameOpener !== "app"}
              className="mt-0.5"
            />
            <div className="space-y-1">
              <label htmlFor={`peer-game-opener-${opener}`}>{t(`remoteAdmin.peerGameOpener.options.${opener}`)}</label>
              <p className="text-muted-foreground">
                {opener !== "app" || !app
                  ? t(`remoteAdmin.peerGameOpener.descriptions.${opener}`)
                  : !app.installed
                    ? t("remoteAdmin.peerGameOpener.appMissing")
                    : app.several
                      ? t("remoteAdmin.peerGameOpener.appSeveral")
                      : t("remoteAdmin.peerGameOpener.appInstalled", { name: app.name ?? "" })}
              </p>
            </div>
          </div>
        ))}
      </RadioGroup>
    </ActionSection>
  );
}
