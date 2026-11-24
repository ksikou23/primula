import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ErogamescapeLinkDialog } from "./ErogamescapeLinkDialog";
import { ErogamescapeUnlink } from "./ErogamescapeUnlink";
import type { LinkInfo } from "./erogamescapeResults";
import { useGameTitlesChanged } from "./useGameTitlesChanged";

export function ErogamescapeLink({ gameId }: { gameId: string }) {
  const { t } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const [info, setInfo] = useState<LinkInfo | null>(null);
  const [error, setError] = useState(false);
  const [infoError, setInfoError] = useState(false);
  const [infoLoading, setInfoLoading] = useState(true);
  const [unlinking, setUnlinking] = useState(false);
  const [open, setOpen] = useState(false);
  const [revision, setRevision] = useState(0);
  const infoSequence = useRef(0);

  useEffect(() => {
    if (!titleChanges.initialized || unlinking) return;
    let active = true;
    const request = ++infoSequence.current;
    setInfoLoading(true);
    function fail(reason: unknown) {
      if (!active || request !== infoSequence.current) return;
      console.error("Failed to load ErogameScape link:", reason);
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
      setInfo(value);
      setInfoError(false);
      setInfoLoading(false);
    }).catch((reason: unknown) => {
      window.clearTimeout(timer);
      fail(reason);
    });
    return () => { active = false; window.clearTimeout(timer); };
  }, [gameId, revision, titleChanges.initialized, titleChanges.revision, unlinking]);

  return (
    <section className="space-y-2 rounded-xl border border-foreground/30 bg-card p-4">
      <h2 className="font-semibold">ErogameScape</h2>
      {info?.linkedId != null && <p className="text-sm">{info.linkedTitle ?? info.linkedId}</p>}
      {(error || infoError) && <p role="alert" className="text-sm text-destructive">{t("erogamescape.operationError")}</p>}
      {infoError && <Button type="button" variant="outline" disabled={infoLoading || unlinking} onClick={() => { setError(false); setRevision((value) => value + 1); }}>{t("audio.retry")}</Button>}
      <div className="flex flex-wrap gap-2">
        <Button type="button" variant="outline" disabled={unlinking} onClick={() => { setError(false); setOpen(true); }}>{t("erogamescape.link")}</Button>
        {info?.linkedId != null && <ErogamescapeUnlink gameId={gameId} linkedId={info.linkedId} title={info.linkedTitle?.trim() || String(info.linkedId)}
          disabled={unlinking || infoLoading || infoError}
          onStart={() => {
            infoSequence.current += 1;
            setUnlinking(true);
            setError(false);
          }}
          onSettled={(next, failed) => {
            if (next) {
              setInfo(next);
              setInfoError(false);
            } else {
              setInfoError(true);
            }
            setInfoLoading(false);
            setError(failed);
            setUnlinking(false);
          }} />}
      </div>
      {open && <ErogamescapeLinkDialog gameId={gameId} onClose={() => setOpen(false)} onChanged={() => setRevision((value) => value + 1)} />}
    </section>
  );
}
