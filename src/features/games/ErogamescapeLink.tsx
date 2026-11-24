import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";
import { ErogamescapeLinkDialog } from "./ErogamescapeLinkDialog";
import { useGameTitlesChanged } from "./useGameTitlesChanged";

type LinkInfo = { linkedTitle: string | null; linkedId: number | null };

export function ErogamescapeLink({ gameId }: { gameId: string }) {
  const { t } = useTranslation();
  const titleChanges = useGameTitlesChanged();
  const [info, setInfo] = useState<LinkInfo | null>(null);
  const [error, setError] = useState(false);
  const [open, setOpen] = useState(false);
  const [revision, setRevision] = useState(0);

  useEffect(() => {
    if (!titleChanges.initialized) return;
    let active = true;
    invoke<LinkInfo>("get_erogamescape_link", { gameId }).then((value) => {
      if (active) { setInfo(value); setError(false); }
    }).catch((reason: unknown) => {
      console.error("Failed to load ErogameScape link:", reason);
      if (active) setError(true);
    });
    return () => { active = false; };
  }, [gameId, revision, titleChanges.initialized, titleChanges.revision]);

  async function unlink() {
    try {
      await trackErogamescapeOperation(() => invoke("unlink_erogamescape", { gameId }));
      setRevision((value) => value + 1);
    } catch (reason) {
      console.error("Failed to unlink ErogameScape:", reason);
      setError(true);
    }
  }

  return (
    <section className="space-y-2 rounded-xl border border-foreground/30 bg-card p-4">
      <h2 className="font-semibold">ErogameScape</h2>
      {info?.linkedId != null && <p className="text-sm">{info.linkedTitle ?? info.linkedId}</p>}
      {error && <p role="alert" className="text-sm text-destructive">{t("erogamescape.operationError")}</p>}
      <div className="flex gap-2">
        <Button type="button" variant="outline" onClick={() => setOpen(true)}>{t("erogamescape.link")}</Button>
        {info?.linkedId != null && <Button type="button" variant="outline" onClick={() => void unlink()}>{t("erogamescape.unlink")}</Button>}
      </div>
      {open && <ErogamescapeLinkDialog gameId={gameId} onClose={() => setOpen(false)} onChanged={() => setRevision((value) => value + 1)} />}
    </section>
  );
}
