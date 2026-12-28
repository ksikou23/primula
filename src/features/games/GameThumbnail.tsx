import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ImageOff } from "lucide-react";
import { useSettingsSnapshot } from "@/settings";
import { thumbnailDisplay } from "./thumbnailDisplay";
import {
  beginThumbnailCacheRead,
  peekThumbnail,
  peekThumbnailLayout,
  rememberCachedThumbnail,
  rememberThumbnail,
  rememberThumbnailLayout,
  requestThumbnail,
  setThumbnailPriority,
  thumbnailCacheDiskReadCurrent,
  thumbnailCacheReadCurrent,
  type ThumbnailImage,
  type ThumbnailResult,
} from "./thumbnailRequests";

const MAX_TIMER_MS = 24 * 60 * 60 * 1000;
const ERROR_RETRY_MS = 10 * 60 * 1000;

export function GameThumbnail({
  gameId,
  revision,
  compact = false,
  deferUntilVisible = false,
}: {
  gameId: string;
  revision: string;
  compact?: boolean;
  deferUntilVisible?: boolean;
}) {
  const { values } = useSettingsSnapshot();
  const priority = values.thumbnailPriority.join(",");
  const element = useRef<HTMLDivElement>(null);
  const [visible, setVisible] = useState(false);
  const [activated, setActivated] = useState(!deferUntilVisible);
  const [pageVisible, setPageVisible] = useState(() => document.visibilityState === "visible");
  const [image, setImage] = useState<ThumbnailImage | null>(() => peekThumbnail(gameId, priority));
  const [imageLayout, setImageLayout] = useState<{ data: string; wide: boolean } | null>(null);
  const layout =
    image === null
      ? undefined
      : imageLayout?.data === image.data
        ? imageLayout.wide
        : peekThumbnailLayout(gameId, priority, image.data);
  const wideImage = layout ?? false;
  const display = thumbnailDisplay(image?.source ?? null, wideImage);

  useEffect(() => {
    if (!deferUntilVisible || activated || !element.current) return;
    const observer = new IntersectionObserver(
      ([entry]) => {
        if (entry.isIntersecting) setActivated(true);
      },
      { rootMargin: "300px" },
    );
    observer.observe(element.current);
    return () => observer.disconnect();
  }, [activated, deferUntilVisible]);

  useEffect(() => {
    if (!activated) return;
    if (!element.current) return;
    const observer = new IntersectionObserver(([entry]) => setVisible(entry.isIntersecting));
    observer.observe(element.current);
    return () => observer.disconnect();
  }, [activated]);

  useEffect(() => {
    function onVisibilityChange() {
      setPageVisible(document.visibilityState === "visible");
    }
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => document.removeEventListener("visibilitychange", onVisibilityChange);
  }, []);

  useEffect(() => {
    setImage(peekThumbnail(gameId, priority));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- a changed priority does not change the image
  }, [gameId]);

  useEffect(() => {
    if (!activated) return;
    setThumbnailPriority(gameId, pageVisible ? (visible ? 2 : 1) : 0);
    return () => setThumbnailPriority(gameId, 0);
  }, [activated, gameId, pageVisible, visible]);

  useEffect(() => {
    if (!activated || !pageVisible) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let release: (() => void) | undefined;
    async function refresh() {
      const read = beginThumbnailCacheRead(gameId);
      const request = requestThumbnail(gameId, priority);
      release = request.release;
      try {
        const result = await request.promise;
        if (!active || !result) return;
        if (!thumbnailCacheReadCurrent(gameId, read)) {
          void load();
          return;
        }
        rememberThumbnail(gameId, priority, read, result);
        setImage(result.image);
        timer = setTimeout(refresh, Math.min(result.refreshAfterSeconds * 1000, MAX_TIMER_MS));
      } catch (reason) {
        console.error("Failed to load thumbnail:", reason);
        if (active) {
          timer = setTimeout(refresh, ERROR_RETRY_MS);
        }
      } finally {
        request.release();
        if (release === request.release) release = undefined;
      }
    }
    async function load() {
      const read = beginThumbnailCacheRead(gameId);
      try {
        const cached = await invoke<(ThumbnailResult & { needsRefresh: boolean }) | null>("get_cached_game_thumbnail", {
          gameId,
        });
        if (!active) return;
        if (!thumbnailCacheDiskReadCurrent(gameId, read)) {
          void load();
          return;
        }
        if (cached) {
          rememberCachedThumbnail(gameId, priority, read, cached);
          setImage(cached.image);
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
  }, [activated, gameId, pageVisible, priority, revision]);

  return (
    <div
      ref={element}
      className={
        compact
          ? "relative flex h-30 w-20 shrink-0 items-center justify-center overflow-hidden rounded-md bg-muted"
          : "relative flex aspect-2/3 items-center justify-center overflow-hidden rounded-md bg-muted"
      }
    >
      {image ? (
        <img
          key={image.data}
          src={image.data}
          alt=""
          onLoad={(event) => {
            const { naturalWidth, naturalHeight } = event.currentTarget;
            const wide = naturalWidth >= naturalHeight;
            rememberThumbnailLayout(gameId, priority, image.data, wide);
            setImageLayout({ data: image.data, wide });
          }}
          onError={() => setImageLayout({ data: image.data, wide: false })}
          className={`${display !== "cover" && display !== "icon" && layout === undefined ? "invisible " : ""}${
            compact
              ? display === "cover"
                ? "h-full w-full scale-105 object-cover"
                : display === "icon"
                  ? "max-h-full max-w-full object-contain"
                  : `rounded-md object-contain ${wideImage ? "h-auto max-h-full w-full" : "h-full w-auto max-w-full"}`
              : display === "cover"
                ? "h-full w-full scale-105 object-cover"
                : display === "icon"
                  ? "max-h-[min(8rem,100%)] max-w-[min(8rem,100%)]"
                  : `rounded-md ${wideImage ? "h-auto w-full" : "h-full w-auto max-w-none"}`
          }`}
        />
      ) : (
        <ImageOff aria-hidden="true" className="size-8 text-muted-foreground" />
      )}
    </div>
  );
}
