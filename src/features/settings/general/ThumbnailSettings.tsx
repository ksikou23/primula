import { ArrowDown, ArrowUp } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { setUiSetting, useSettingsSnapshot } from "@/settings";
import { refreshAllThumbnails, useThumbnailRefreshSnapshot } from "../../games/thumbnailRefresh";

export function ThumbnailSettings() {
  const { t } = useTranslation();
  const { values, saving } = useSettingsSnapshot();
  const { refreshing, progress, result: refreshResult } = useThumbnailRefreshSnapshot();
  const priority = values.thumbnailPriority;
  const names = {
    fanza: "FANZA",
    booth: "BOOTH",
    dlsite: "DLsite",
    steam: "Steam",
    vndb: "VNDB",
    exe: t("thumbnail.exe"),
  };

  function move(index: number, direction: number) {
    const next = [...priority];
    const target = index + direction;
    if (target < 0 || target >= next.length) return;
    [next[index], next[target]] = [next[target], next[index]];
    void setUiSetting("thumbnailPriority", next);
  }

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">{t("thumbnail.settingsTitle")}</h2>
      <p className="text-sm text-muted-foreground">{t("thumbnail.priorityDescription")}</p>
      <ol className="space-y-2">
        {priority.map((source, index) => (
          <li key={source} className="flex items-center justify-between gap-4">
            <span>
              {index + 1}. {names[source]}
            </span>
            <div className="flex gap-2">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={Boolean(saving.thumbnailPriority) || index === 0}
                aria-label={t("thumbnail.moveUp", { source: names[source] })}
                onClick={() => move(index, -1)}
              >
                <ArrowUp aria-hidden="true" />
              </Button>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={Boolean(saving.thumbnailPriority) || index === priority.length - 1}
                aria-label={t("thumbnail.moveDown", { source: names[source] })}
                onClick={() => move(index, 1)}
              >
                <ArrowDown aria-hidden="true" />
              </Button>
            </div>
          </li>
        ))}
      </ol>
      <Button type="button" variant="outline" disabled={refreshing} onClick={() => void refreshAllThumbnails()}>
        {refreshing ? t("thumbnail.refreshing") : t("thumbnail.refreshAll")}
      </Button>
      {refreshing && progress && (
        <p role="status" className="text-sm text-muted-foreground">
          {t("thumbnail.refreshProgress", progress)}
        </p>
      )}
      {refreshResult === "complete" && progress && (
        <p
          role={progress.failed ? "alert" : "status"}
          className={progress.failed ? "text-sm text-destructive" : "text-sm text-muted-foreground"}
        >
          {progress.total === 0
            ? t("thumbnail.refreshEmpty")
            : progress.failed
              ? t("thumbnail.refreshPartial", progress)
              : t("thumbnail.refreshComplete", { count: progress.total })}
        </p>
      )}
      {refreshResult === "error" && (
        <p role="alert" className="text-sm text-destructive">
          {t("thumbnail.refreshError")}
        </p>
      )}
    </section>
  );
}
