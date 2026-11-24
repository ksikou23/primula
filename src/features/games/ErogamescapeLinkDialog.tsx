import { useEffect, useRef, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";

type LinkInfo = { searchTitle: string; linkedTitle: string | null; linkedId: number | null };
type Result = { id: number; title: string; label: string | null; brand: string; releaseDate: string };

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
      await invoke("link_erogamescape", { gameId, id });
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
            <div className="min-h-0 overflow-y-auto">
              <ul className="space-y-2">
                {results.slice(0, visible).map((result) => (
                  <li key={result.id}>
                    <button type="button" disabled={busy} onClick={() => void choose(result.id)} className="w-full rounded-lg border border-border p-3 text-left hover:bg-muted disabled:opacity-50">
                      <span className="block font-medium">{result.title}{result.label && ` ${result.label}`}</span>
                      <span className="text-sm text-muted-foreground">{result.brand} {result.releaseDate}</span>
                    </button>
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
