import { useEffect } from "react";

/** How long after the width changes the scrolls that come with it are undone. */
const settleMs = 500;

/**
 * Keeps the page at the top when it is rotated while at the top.
 *
 * iOS keeps the content that was at the top of the screen in place when rotating, so the page scrolls by the change
 * in the top safe area, leaving the header partly hidden.
 */
export function useKeepTopOnRotate() {
  useEffect(() => {
    let width = window.innerWidth;
    let atTop = window.scrollY <= 0;
    let settleUntil = 0;
    const update = () => {
      if (window.innerWidth !== width) {
        width = window.innerWidth;
        if (atTop) settleUntil = performance.now() + settleMs;
      }
      if (performance.now() < settleUntil) {
        if (window.scrollY !== 0) window.scrollTo(0, 0);
        return;
      }
      atTop = window.scrollY <= 0;
    };
    window.addEventListener("scroll", update, { passive: true });
    window.addEventListener("resize", update);
    return () => {
      window.removeEventListener("scroll", update);
      window.removeEventListener("resize", update);
    };
  }, []);
}
