import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { startErogamescapeUpdate, useErogamescapeUpdate } from "./erogamescapeUpdate";

export function ExternalInformationUpdate() {
  const { t } = useTranslation();
  const { update, ready, starting, pending, startError } = useErogamescapeUpdate();

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">{t("externalInformationUpdate.title")}</h2>
      <div className="flex gap-2">
        <Button
          type="button"
          disabled={!ready || starting || pending > 0 || update.status === "running"}
          onClick={startErogamescapeUpdate}
        >
          {t("erogamescape.update")}
        </Button>
      </div>
      <p className="text-sm text-muted-foreground">{t("erogamescape.updateDescription")}</p>
      {pending > 0 && (
        <p role="status" className="text-sm text-muted-foreground">
          {t("erogamescape.pendingOperation")}
        </p>
      )}
      {!startError && update.status !== "idle" && (
        <p
          role={update.status === "failed" ? "alert" : "status"}
          className={update.status === "failed" ? "text-sm text-destructive" : "text-sm text-muted-foreground"}
        >
          {t(
            update.status === "failed" && update.erogamescapeFailed
              ? "erogamescape.erogamescapeUpdateError"
              : update.status === "failed" && update.stage === "vndb"
                ? "erogamescape.vndbUpdateError"
                : `erogamescape.updateStatus.${update.status}`,
          )}
        </p>
      )}
      {update.stage === "vndb" && update.vndbCountsReady && (
        <p className="text-sm text-muted-foreground">
          {t("erogamescape.vndbResult", {
            found: update.vndbFound,
            missing: update.vndbMissing,
            invalid: update.vndbInvalid,
            failed: update.vndbFailed,
            unprocessed: update.vndbUnprocessed,
          })}
        </p>
      )}
      {startError && (
        <p role="alert" className="text-sm text-destructive">
          {t("erogamescape.startError")}
        </p>
      )}
    </section>
  );
}
