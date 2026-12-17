import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { startErogamescapeUpdate, UPDATE_TARGETS, useErogamescapeUpdate } from "./erogamescapeUpdate";

const OUTCOMES = ["found", "missing", "invalid", "failed", "unprocessed"] as const;

export function ExternalInformationUpdate() {
  const { t } = useTranslation();
  const { update, ready, starting, pending, startError } = useErogamescapeUpdate();
  const results = UPDATE_TARGETS.flatMap((target) => {
    const counts = update.results[target];
    return counts ? [{ target, counts }] : [];
  });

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
          {t(`erogamescape.updateStatus.${update.status}`)}
        </p>
      )}
      {results.length > 0 && (
        <ul className="space-y-1 text-sm text-muted-foreground">
          {results.map(({ target, counts }) => (
            <li key={target} className="flex flex-wrap gap-x-3">
              <span>{t(`erogamescape.updateTarget.${target}`)}</span>
              {OUTCOMES.filter((outcome) => outcome === "found" || counts[outcome] > 0).map((outcome) => (
                <span key={outcome}>{t(`erogamescape.updateResult.${outcome}`, { number: counts[outcome] })}</span>
              ))}
            </li>
          ))}
        </ul>
      )}
      {startError && (
        <p role="alert" className="text-sm text-destructive">
          {t("erogamescape.startError")}
        </p>
      )}
    </section>
  );
}
