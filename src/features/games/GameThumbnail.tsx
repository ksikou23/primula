import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ImageOff } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useSettingsSnapshot } from "@/settings";
import { requestThumbnail, setThumbnailPriority, type ThumbnailImage, type ThumbnailResult } from "./thumbnailRequests";

const MAX_TIMER_MS = 24 * 60 * 60 * 1000;
const ERROR_RETRY_MS = 10 * 60 * 1000;

export function GameThumbnail({ gameId, revision, compact = false }: {
  gameId: string;
  revision: string;
  compact?: boolean;
}) {
  const { t } = useTranslation();
  const { values } = useSettingsSnapshot();
  const priority = values.thumbnailPriority.join(",");
  const element = useRef<HTMLDivElement>(null);
  const [visible, setVisible] = useState(false);
  const [pageVisible, setPageVisible] = useState(() => document.visibilityState === "visible");
  const [image, setImage] = useState<ThumbnailImage | null>(null);
  const [wideImage, setWideImage] = useState(false);
  const [error, setError] = useState(false);

  useEffect(() => {
    if (!element.current) return;
    const observer = new IntersectionObserver(([entry]) => setVisible(entry.isIntersecting));
    observer.observe(element.current);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    function onVisibilityChange() {
      setPageVisible(document.visibilityState === "visible");
    }
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => document.removeEventListener("visibilitychange", onVisibilityChange);
  }, []);

  useEffect(() => {
    setImage(null);
    setError(false);
  }, [gameId]);

  useEffect(() => {
    setThumbnailPriority(gameId, pageVisible ? (visible ? 2 : 1) : 0);
    return () => setThumbnailPriority(gameId, 0);
  }, [gameId, pageVisible, visible]);

  useEffect(() => {
    if (!pageVisible) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let release: (() => void) | undefined;
    async function refresh() {
      const request = requestThumbnail(gameId, priority);
      release = request.release;
      try {
        const result = await request.promise;
        if (!active || !result) return;
        setImage(result.image);
        setError(result.failed && !result.image);
        timer = setTimeout(refresh, Math.min(result.refreshAfterSeconds * 1000, MAX_TIMER_MS));
      } catch (reason) {
        console.error("Failed to load thumbnail:", reason);
        if (active) {
          setError(true);
          timer = setTimeout(refresh, ERROR_RETRY_MS);
        }
      } finally {
        request.release();
        if (release === request.release) release = undefined;
      }
    }
    async function load() {
      try {
        const cached = await invoke<(ThumbnailResult & { needsRefresh: boolean }) | null>(
          "get_cached_game_thumbnail", { gameId },
        );
        if (!active) return;
        if (cached) {
          setImage(cached.image);
          setError(cached.failed && !cached.image);
          if (!cached.needsRefresh) {
            timer = setTimeout(refresh, Math.min(cached.refreshAfterSeconds * 1000, MAX_TIMER_MS));
            return;
          }
        }
      } catch (reason) {
        console.error("Failed to load cached thumbnail:", reason);
      }
      if (active) void refresh();
    }
    void load();
    return () => {
      active = false;
      if (timer !== undefined) clearTimeout(timer);
      if (release) {
        release();
        release = undefined;
      }
    };
  }, [gameId, pageVisible, priority, revision]);

  return (
    <div
      ref={element}
      className={compact
        ? "relative flex h-24 w-16 shrink-0 items-center justify-center overflow-hidden rounded-md bg-muted"
        : "relative flex aspect-2/3 items-center justify-center overflow-hidden rounded-md bg-muted"}
    >
      {image ? (
        <img
          src={image.data}
          alt=""
          onLoad={(event) => {
            const { naturalWidth, naturalHeight } = event.currentTarget;
            setWideImage(naturalWidth >= naturalHeight);
          }}
          className={compact
            ? image.source === "fanza"
              ? "h-full w-full scale-105 object-cover"
              : image.source === "exe"
                ? "max-h-full max-w-full object-contain"
                : `rounded-md object-contain ${wideImage ? "h-auto max-h-full w-full" : "h-full w-auto max-w-full"}`
            : image.source === "fanza"
              ? "h-full w-full scale-105 object-cover"
              : image.source === "exe"
                ? "max-h-32 max-w-32"
                : `rounded-md ${wideImage ? "h-auto w-full" : "h-full w-auto max-w-none"}`}
        />
      ) : (
        <ImageOff aria-hidden="true" className="size-8 text-muted-foreground" />
      )}
      {error && <span className="absolute inset-x-0 bottom-0 bg-background/90 p-2 text-center text-xs text-destructive" role="alert">{t("thumbnail.loadError")}</span>}
    </div>
  );
}
