import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

type WindowWithPath = { exePath: string | null };
type IconEntry = { url: string | null };

export function useWindowIcons(
  windows: WindowWithPath[] | null,
  displayedWindows: WindowWithPath[] | null
) {
  const icons = useRef(new Map<string, IconEntry>());
  const [, setRevision] = useState(0);

  useEffect(() => {
    if (windows === null) {
      return;
    }

    const activePaths = new Set(windows.flatMap((item) => item.exePath ? [item.exePath] : []));
    for (const [path, entry] of icons.current) {
      if (!activePaths.has(path)) {
        if (entry.url) {
          URL.revokeObjectURL(entry.url);
        }
        icons.current.delete(path);
      }
    }

    for (const { exePath } of displayedWindows ?? []) {
      if (!exePath || icons.current.has(exePath)) {
        continue;
      }
      const entry: IconEntry = { url: null };
      icons.current.set(exePath, entry);
      invoke<number[] | null>("window_executable_icon", { exePath })
        .then((bytes) => {
          if (icons.current.get(exePath) !== entry || bytes === null) {
            return;
          }
          entry.url = URL.createObjectURL(
            new Blob([new Uint8Array(bytes)], { type: "image/x-icon" })
          );
          setRevision((revision) => revision + 1);
        })
        .catch((error: unknown) => {
          if (icons.current.get(exePath) === entry) {
            console.error("Failed to retrieve executable icon:", exePath, error);
          }
        });
    }
  }, [windows, displayedWindows]);

  useEffect(() => {
    const cache = icons.current;
    return () => {
      for (const entry of cache.values()) {
        if (entry.url) {
          URL.revokeObjectURL(entry.url);
        }
      }
      cache.clear();
    };
  }, []);

  return (path: string | null) => path ? icons.current.get(path)?.url ?? null : null;
}
