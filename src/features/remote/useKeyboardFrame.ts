import { useEffect, useState } from "react";

export type KeyboardFrame = { top: number; left: number; width: number; height: number };

/**
 * The visible area while the software keyboard covers the page during text input, or null otherwise.
 *
 * iOS Safari does not reliably scroll the field above the software keyboard, especially in landscape,
 * so the video and panel are pinned to this area instead.
 */
export function useKeyboardFrame(open: boolean): KeyboardFrame | null {
  const [keyboardFrame, setKeyboardFrame] = useState<KeyboardFrame | null>(null);
  useEffect(() => {
    const viewport = window.visualViewport;
    if (!open || !viewport) return;
    let timer: number | undefined;
    const update = () => {
      const covered = document.documentElement.clientHeight - viewport.height;
      const next =
        viewport.scale <= 1.05 && covered > 80
          ? { top: viewport.offsetTop, left: viewport.offsetLeft, width: viewport.width, height: viewport.height }
          : null;
      setKeyboardFrame((current) =>
        current &&
        next &&
        current.top === next.top &&
        current.left === next.left &&
        current.width === next.width &&
        current.height === next.height
          ? current
          : next,
      );
    };
    const changed = () => {
      update();
      window.clearTimeout(timer);
      timer = window.setTimeout(update, 300);
    };
    update();
    viewport.addEventListener("resize", changed);
    viewport.addEventListener("scroll", changed);
    return () => {
      window.clearTimeout(timer);
      viewport.removeEventListener("resize", changed);
      viewport.removeEventListener("scroll", changed);
      setKeyboardFrame(null);
    };
  }, [open]);
  return keyboardFrame;
}
