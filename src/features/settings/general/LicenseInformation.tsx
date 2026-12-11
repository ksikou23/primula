import { useEffect, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import licenseText from "../../../../LICENSE?raw";
import { Button } from "@/components/ui/button";

const copyright = "Copyright (C) 2026 ksikou23";
const sourceCodeUrl = "https://github.com/ksikou23/primula";
const vndbUrl = "https://vndb.org/";
const databaseLicenseUrl = "https://opendatacommons.org/licenses/odbl/1.0/";

async function loadThirdPartyNotices() {
  const response = await fetch("/third-party-notices.txt");
  if (!response.ok || !response.headers.get("content-type")?.startsWith("text/plain")) {
    throw new Error(`Unexpected response: ${response.status} ${response.headers.get("content-type")}`);
  }
  return response.text();
}

function LicenseTextDialog({
  title,
  load,
  onClose,
}: {
  title: string;
  load: () => Promise<string>;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState(false);
  const [retry, setRetry] = useState(0);

  useEffect(() => {
    let active = true;
    setText(null);
    setError(false);
    load()
      .then((loaded) => {
        if (active) setText(loaded);
      })
      .catch((reason: unknown) => {
        console.error("Failed to load license text:", reason);
        if (active) setError(true);
      });
    return () => {
      active = false;
    };
  }, [load, retry]);

  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-3xl -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{title}</Dialog.Title>
          {text === null && !error && (
            <p role="status" className="text-sm text-muted-foreground">
              {t("settings.general.license.loading")}
            </p>
          )}
          {error && (
            <>
              <p role="alert" className="text-sm text-destructive">
                {t("settings.general.license.loadError")}
              </p>
              <Button
                type="button"
                variant="outline"
                className="self-start"
                onClick={() => setRetry((value) => value + 1)}
              >
                {t("audio.retry")}
              </Button>
            </>
          )}
          {text !== null && (
            <pre className="min-h-0 overflow-auto whitespace-pre-wrap break-words rounded-md border border-border bg-background p-3 font-mono text-xs">
              {text}
            </pre>
          )}
          <div className="flex justify-end">
            <Button type="button" variant="outline" onClick={onClose}>
              {t("common.close")}
            </Button>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

const loadLicense = () => Promise.resolve(licenseText);

export function LicenseInformation() {
  const { t } = useTranslation();
  const [dialog, setDialog] = useState<"license" | "thirdParty" | null>(null);
  const [openError, setOpenError] = useState(false);

  async function openPage(url: string) {
    setOpenError(false);
    try {
      await openUrl(url);
    } catch (reason) {
      console.error("Failed to open license page:", reason);
      setOpenError(true);
    }
  }

  return (
    <div className="space-y-2 text-sm">
      <p className="font-medium">{copyright}</p>
      <p className="text-muted-foreground">{t("settings.general.license.notice")}</p>
      <div className="flex flex-wrap gap-2">
        <Button type="button" variant="outline" onClick={() => setDialog("license")}>
          {t("settings.general.license.viewLicense")}
        </Button>
        <Button type="button" variant="outline" onClick={() => setDialog("thirdParty")}>
          {t("settings.general.license.viewThirdParty")}
        </Button>
        <Button type="button" variant="outline" onClick={() => void openPage(sourceCodeUrl)}>
          {t("settings.general.license.sourceCode")} <ExternalLink aria-hidden="true" />
        </Button>
      </div>
      <p className="text-muted-foreground">{t("settings.general.license.vndbNotice")}</p>
      <div className="flex flex-wrap gap-2">
        <Button type="button" variant="outline" onClick={() => void openPage(vndbUrl)}>
          VNDB <ExternalLink aria-hidden="true" />
        </Button>
        <Button type="button" variant="outline" onClick={() => void openPage(databaseLicenseUrl)}>
          {t("settings.general.license.databaseLicense")} <ExternalLink aria-hidden="true" />
        </Button>
      </div>
      {openError && (
        <p role="alert" className="text-destructive">
          {t("settings.general.license.openPageError")}
        </p>
      )}
      {dialog === "license" && (
        <LicenseTextDialog
          title={t("settings.general.license.viewLicense")}
          load={loadLicense}
          onClose={() => setDialog(null)}
        />
      )}
      {dialog === "thirdParty" && (
        <LicenseTextDialog
          title={t("settings.general.license.viewThirdParty")}
          load={loadThirdPartyNotices}
          onClose={() => setDialog(null)}
        />
      )}
    </div>
  );
}
