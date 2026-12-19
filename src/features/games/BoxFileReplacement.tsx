import { useEffect, useRef, useState } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useSettingsSnapshot } from "@/settings";
import { boxInstallErrorKey } from "./boxInstall";
import { takeFileDrops } from "./gameFileRequests";
import { BoxSnapshotProgress, boxSnapshotErrorKey, formatSize } from "./boxSnapshotProgress";

type Details = { size: number; modified: number | null };
/** A file outside the box and where it may go in it. */
type Place = {
  source: string;
  destination: string;
  name: string;
  folder: string;
  /** The file that is replaced, or null for one that is added. */
  current: Details | null;
  new: Details;
  same: boolean;
  likely: boolean;
};
type Found = { places: Place[]; missing: string[] };

const errorKey = (reason: unknown) => boxSnapshotErrorKey(reason, boxInstallErrorKey(reason));
const sameDestination = (a: Place, b: Place) => a.destination.toLowerCase() === b.destination.toLowerCase();

/** Replaces files in a game's box, such as its save data, with files of the same names. */
export function BoxFileReplacement({ gameId, onClose }: { gameId: string; onClose: () => void }) {
  const { t, i18n } = useTranslation();
  const { sandboxie } = useSettingsSnapshot();
  const [found, setFound] = useState<Found | null>(null);
  const [chosen, setChosen] = useState<readonly Place[]>([]);
  const [busy, setBusy] = useState<"choosing" | "searching" | "replacing" | null>(null);
  const [replaced, setReplaced] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [dragging, setDragging] = useState(false);
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const dateFormat = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" });
  const canSave = Boolean(sandboxie?.archiveFolder);
  const label = t("games.boxReplace.versionLabel");

  async function pick(folder: boolean) {
    setBusy("choosing");
    setError(null);
    try {
      const paths = await invoke<string[]>("pick_files", { folder });
      if (paths.length > 0) await find(paths);
    } catch (reason) {
      console.error("Failed to choose files to replace in a box:", reason);
      setError(errorKey(reason));
    } finally {
      setBusy(null);
    }
  }

  async function find(paths: readonly string[]) {
    setBusy("searching");
    setError(null);
    try {
      const result = await invoke<Found>("find_files_to_replace", { gameId, paths });
      setFound(result);
      setChosen(result.places.filter((place) => place.likely));
    } catch (reason) {
      console.error("Failed to look for files to replace in a box:", reason);
      setError(errorKey(reason));
    } finally {
      setBusy(null);
    }
  }

  const droppable = canSave && busy === null && replaced === null;
  const drop = useRef({ droppable, find });
  useEffect(() => {
    drop.current = { droppable, find };
  });
  useEffect(
    () =>
      takeFileDrops({
        onDragging: (over) => setDragging(over && drop.current.droppable),
        onDrop: (paths) => {
          if (drop.current.droppable) void drop.current.find(paths);
        },
      }),
    [],
  );

  async function replace() {
    setBusy("replacing");
    setError(null);
    try {
      const files = chosen.map(({ source, destination }) => ({ source, destination }));
      await invoke("replace_box_files", { gameId, label, files });
      setReplaced(files.length);
    } catch (reason) {
      console.error("Failed to replace files in a box:", reason);
      setError(errorKey(reason));
    } finally {
      setBusy(null);
    }
  }

  function toggle(place: Place, checked: boolean) {
    // Only one file can go to a place.
    setChosen((current) => [
      ...current.filter((item) => (checked ? !sameDestination(item, place) : item !== place)),
      ...(checked ? [place] : []),
    ]);
  }

  const describe = (details: Details) =>
    [
      formatSize(details.size, locale),
      ...(details.modified === null ? [] : [dateFormat.format(new Date(details.modified))]),
    ].join(" · ");

  return (
    <Dialog.Root
      open
      disablePointerDismissal
      onOpenChange={(open) => {
        if (!open && busy === null) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        <Dialog.Popup className="fixed top-1/2 left-1/2 z-50 flex max-h-[85vh] w-[calc(100%-2rem)] max-w-2xl -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg">
          <Dialog.Title className="text-lg font-semibold">{t("games.boxReplace.title")}</Dialog.Title>
          {replaced !== null ? (
            <p role="status" className="text-sm whitespace-pre-line">
              {t("games.boxReplace.done", { count: replaced, label })}
            </p>
          ) : (
            <>
              <Dialog.Description className="text-sm whitespace-pre-line text-muted-foreground">
                {t(canSave ? "games.boxReplace.description" : "games.boxSnapshots.errors.archive_folder_not_set")}
              </Dialog.Description>
              <div
                className={`flex flex-wrap items-center gap-2 rounded-md border border-dashed p-3 ${dragging ? "border-primary bg-primary/10" : "border-border"}`}
              >
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={!canSave || busy !== null}
                  onClick={() => void pick(false)}
                >
                  {t("games.boxReplace.pickFiles")}
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={!canSave || busy !== null}
                  onClick={() => void pick(true)}
                >
                  {t("games.boxReplace.pickFolder")}
                </Button>
                <span className="text-sm text-muted-foreground">{t("games.boxReplace.dropHint")}</span>
              </div>
              {busy === "searching" && (
                <p role="status" className="text-sm">
                  {t("games.boxReplace.searching")}
                </p>
              )}
              {found && busy !== "searching" && (
                <>
                  {found.places.length === 0 ? (
                    <p className="text-sm whitespace-pre-line">{t("games.boxReplace.nothingFound")}</p>
                  ) : (
                    <ul className="max-h-80 divide-y divide-border overflow-y-auto rounded-md border border-border">
                      {found.places.map((place) => (
                        <li key={`${place.source}|${place.destination}`}>
                          <label className="flex items-start gap-3 p-2 text-sm">
                            <input
                              type="checkbox"
                              className="mt-0.5 size-4 shrink-0 accent-primary"
                              checked={chosen.includes(place)}
                              disabled={place.same || busy !== null}
                              onChange={(event) => toggle(place, event.currentTarget.checked)}
                            />
                            <span className="min-w-0 flex-1 space-y-0.5">
                              <span className="block font-medium break-all">{place.name}</span>
                              <span className="block break-all text-muted-foreground">{place.folder}</span>
                              <span className="block">
                                {place.same
                                  ? t("games.boxReplace.same")
                                  : place.current
                                    ? `${describe(place.current)} → ${describe(place.new)}`
                                    : `${t("games.boxReplace.added")} ${describe(place.new)}`}
                              </span>
                              <span className="block text-xs break-all text-muted-foreground">
                                {t("games.boxReplace.source", { path: place.source })}
                              </span>
                            </span>
                          </label>
                        </li>
                      ))}
                    </ul>
                  )}
                  {found.missing.length > 0 && found.places.length > 0 && (
                    <details className="text-sm">
                      <summary>{t("games.boxReplace.missing", { count: found.missing.length })}</summary>
                      <ul className="mt-1 max-h-40 overflow-y-auto pl-4 text-muted-foreground">
                        {found.missing.map((path) => (
                          <li key={path} className="break-all">
                            {path}
                          </li>
                        ))}
                      </ul>
                    </details>
                  )}
                </>
              )}
              {busy === "replacing" && <BoxSnapshotProgress boxName={null} message={t("games.boxReplace.replacing")} />}
            </>
          )}
          {error !== null && (
            <p role="alert" className="text-sm text-destructive">
              {t(error)}
            </p>
          )}
          <div className="flex justify-end gap-2">
            <Button type="button" variant="outline" disabled={busy !== null} onClick={onClose}>
              {t(replaced === null ? "common.cancel" : "common.close")}
            </Button>
            {replaced === null && found !== null && found.places.length > 0 && (
              <Button type="button" disabled={busy !== null || chosen.length === 0} onClick={() => void replace()}>
                {t("games.boxReplace.replace", { count: chosen.length })}
              </Button>
            )}
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
