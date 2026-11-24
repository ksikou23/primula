import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { erogamescapeGameUrl, type LinkInfo } from "./erogamescapeResults";
import { useGameTitlesChanged } from "./useGameTitlesChanged";

export function ErogamescapeLink({ gameId, revision, initialLinkedId }: {
  gameId: string;
  revision: number;
  initialLinkedId?: number | null;
}) {
  const { t } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const [info, setInfo] = useState<Pick<LinkInfo, "linkedId" | "linkedTitle"> | null>(
    () => initialLinkedId === undefined ? null : { linkedId: initialLinkedId, linkedTitle: null },
  );
  const [infoError, setInfoError] = useState(false);
  const [infoLoading, setInfoLoading] = useState(initialLinkedId === undefined);
  const [openError, setOpenError] = useState(false);
  const [retry, setRetry] = useState(0);
  const infoSequence = useRef(0);
  const initialPending = useRef(initialLinkedId !== undefined);
  const previousRevision = useRef(revision);
  const previousTitleRevision = useRef(titleChanges.revision);

  useEffect(() => {
    if (!titleChanges.initialized) return;
    let active = true;
    const request = ++infoSequence.current;
    if (previousRevision.current !== revision || previousTitleRevision.current !== titleChanges.revision) {
      initialPending.current = false;
    }
    previousRevision.current = revision;
    previousTitleRevision.current = titleChanges.revision;
    if (!initialPending.current) setInfoLoading(true);
    function fail(reason: unknown) {
      if (!active || request !== infoSequence.current) return;
      console.error("Failed to load ErogameScape link:", reason);
      initialPending.current = false;
      setInfoError(true);
      setInfoLoading(false);
    }
    const timer = window.setTimeout(() => {
      fail(new Error("ErogameScape link request timed out"));
      active = false;
    }, 10_000);
    invoke<LinkInfo>("get_erogamescape_link", { gameId }).then((value) => {
      if (!active || request !== infoSequence.current) return;
      window.clearTimeout(timer);
      initialPending.current = false;
      setInfo(value);
      setInfoError(false);
      setInfoLoading(false);
    }).catch((reason: unknown) => {
      window.clearTimeout(timer);
      fail(reason);
    });
    return () => { active = false; window.clearTimeout(timer); };
  }, [gameId, revision, retry, titleChanges.initialized, titleChanges.revision]);

  const linkedId = info?.linkedId;

  useEffect(() => {
    setOpenError(false);
  }, [linkedId]);

  async function openGamePage(id: number) {
    setOpenError(false);
    try {
      await openUrl(erogamescapeGameUrl(id));
    } catch (reason) {
      console.error("Failed to open ErogameScape game page:", reason);
      setOpenError(true);
    }
  }

  return (
    <div className="space-y-1 text-sm">
      {infoLoading ? <p className="text-muted-foreground">{t("erogamescape.loading")}</p>
        : infoError ? <p role="alert" className="text-destructive">{t("erogamescape.operationError")}</p>
        : linkedId != null ? (
          <button type="button" onClick={() => void openGamePage(linkedId)}
            aria-label={t("erogamescape.openGamePage", { title: info?.linkedTitle?.trim() || String(linkedId), id: linkedId })}
            className="inline-flex items-center gap-1 text-muted-foreground hover:text-foreground hover:underline focus-visible:outline-2 focus-visible:outline-ring">
            {t("erogamescape.gamePage")} <ExternalLink aria-hidden="true" className="size-3.5" />
          </button>
        ) : <p className="text-muted-foreground">{t("erogamescape.notLinked")}</p>}
      {infoError && <Button type="button" variant="outline" size="sm" onClick={() => setRetry((value) => value + 1)}>{t("audio.retry")}</Button>}
      {openError && <p role="alert" className="text-destructive">{t("erogamescape.openGamePageError")}</p>}
    </div>
  );
}
