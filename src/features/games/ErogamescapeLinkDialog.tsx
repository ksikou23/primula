import { useEffect, useRef, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { trackErogamescapeOperation } from "@/features/settings/general/erogamescapeUpdate";

type LinkInfo = { searchTitle: string; linkedTitle: string | null; linkedId: number | null };
type Result = { id: number; title: string; label: string | null; brand: string; releaseDate: string };

function SearchResultItem({ result, busy, onChoose }: {
  result: Result;
  busy: boolean;
  onChoose: (id: number) => void;
}) {
  const titleRef = useRef<HTMLSpanElement>(null);
  const brandRef = useRef<HTMLSpanElement>(null);
  const [truncated, setTruncated] = useState({ title: false, brand: false });

  return (
    <Tooltip open={truncated.title || truncated.brand} onOpenChange={(open) => {
      const title = titleRef.current;
      const brand = brandRef.current;
      setTruncated({
        title: open && title !== null && title.scrollHeight > title.clientHeight,
        brand: open && brand !== null && brand.scrollWidth > brand.clientWidth,
      });
    }}>
      <TooltipTrigger render={
        <button type="button" disabled={busy} onClick={() => onChoose(result.id)} className="col-span-3 grid w-full grid-cols-subgrid rounded-lg border border-border p-3 text-left hover:bg-muted disabled:opacity-50">
          <span ref={titleRef} className="col-span-3 line-clamp-2 break-words font-medium">{result.title}</span>
          <span className="col-span-3 grid grid-cols-subgrid text-sm text-muted-foreground">
            {result.brand && <span ref={brandRef} className="col-start-1 min-w-0 truncate @max-[400px]:col-span-3">{result.brand}</span>}
            {(result.releaseDate || result.label) && (
              <>
                <span className="col-start-2 whitespace-nowrap">{result.releaseDate}</span>
                <span className="col-start-3 whitespace-nowrap">{result.label}</span>
              </>
            )}
          </span>
        </button>
      } />
      <TooltipContent positionerClassName="z-[60]">
        <span className="flex min-w-0 flex-col gap-1 break-words">
          {truncated.title && <span>{result.title}</span>}
          {truncated.brand && <span>{result.brand}</span>}
        </span>
      </TooltipContent>
    </Tooltip>
  );
}

export function ErogamescapeLinkDialog({ gameId, onClose, onChanged }: {
  gameId: string;
  onClose: () => void;
  onChanged?: () => void;
}) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<Result[] | null>(null);
  const [visible, setVisible] = useState(100);
  const [busy, setBusy] = useState(true);
  const [linking, setLinking] = useState(false);
  const [error, setError] = useState(false);
  const sequence = useRef(0);

  async function search(value: string) {
    const request = ++sequence.current;
    setBusy(true);
    setError(false);
    setResults(null);
    setVisible(100);
    try {
      const found = await invoke<Result[]>("search_erogamescape", { query: value });
      if (request === sequence.current) setResults(found);
    } catch (reason) {
      console.error("ErogameScape search failed:", reason);
      if (request === sequence.current) setError(true);
    } finally {
      if (request === sequence.current) setBusy(false);
    }
  }

  useEffect(() => {
    let active = true;
    invoke<LinkInfo>("get_erogamescape_link", { gameId }).then((info) => {
      if (!active) return;
      setQuery(info.searchTitle);
      if (info.searchTitle.trim()) void search(info.searchTitle);
      else setBusy(false);
    }).catch((reason: unknown) => {
      console.error("Failed to load ErogameScape link:", reason);
      if (active) { setError(true); setBusy(false); }
    });
    return () => { active = false; sequence.current += 1; };
  }, [gameId]);

  async function choose(id: number) {
    setBusy(true);
    setLinking(true);
    setError(false);
    try {
      await trackErogamescapeOperation(() => invoke("link_erogamescape", { gameId, id }));
      onChanged?.();
      onClose();
    } catch (reason) {
      console.error("Failed to link ErogameScape:", reason);
      setError(true);
      setBusy(false);
      setLinking(false);
    }
  }

  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open && !linking) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-2xl -translate-x-1/2 -translate-y-1/2 flex-col gap-4 rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t("erogamescape.linkTitle")}</Dialog.Title>
          <Dialog.Description className="text-sm text-muted-foreground">{t("erogamescape.linkDescription")}</Dialog.Description>
          <form className="flex gap-2" onSubmit={(event) => { event.preventDefault(); if (query.trim()) void search(query); }}>
            <Input aria-label={t("erogamescape.searchTitle")} value={query} disabled={busy} onChange={(event) => setQuery(event.currentTarget.value)} />
            <Button type="submit" disabled={busy || !query.trim()}>{t("erogamescape.search")}</Button>
          </form>
          {busy && <p role="status" className="text-sm text-muted-foreground">{t("erogamescape.loading")}</p>}
          {error && <p role="alert" className="text-sm text-destructive">{t("erogamescape.operationError")}</p>}
          {results?.length === 0 && <p className="text-sm">{t("erogamescape.noResults")}</p>}
          {results && results.length > 0 && (
            <div className="@container min-h-0 overflow-y-auto">
              <ul className="grid min-w-0 grid-cols-[minmax(0,1fr)_max-content_max-content] gap-x-4 gap-y-2">
                {results.slice(0, visible).map((result) => (
                  <li key={result.id} className="col-span-3 grid grid-cols-subgrid">
                    <SearchResultItem result={result} busy={busy} onChoose={(id) => void choose(id)} />
                  </li>
                ))}
              </ul>
              {visible < results.length && <Button type="button" variant="outline" className="mt-2" onClick={() => setVisible((count) => count + 100)}>{t("erogamescape.showMore")}</Button>}
            </div>
          )}
          <div className="flex justify-end">
            <Button type="button" variant="outline" disabled={linking} onClick={onClose}>{t("common.close")}</Button>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
