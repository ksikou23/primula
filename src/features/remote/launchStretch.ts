import { appleMobileHomeScreenApp } from "./browserSupport";

/** How long the page stays hidden at most, in case the window never takes the shape of the page. */
const limitMs = 1000;

/**
 * Hides the page while iOS stretches it at launch.
 *
 * A Home Screen app started in landscape on iPad is laid out at the landscape size, but for a moment its window is
 * still portrait-shaped and the page is shown stretched to fill the screen, so it appears zoomed in. Only the outer
 * size of the window shows this; no resize event comes when it ends.
 */
export function hideWhileLaunchStretched(element: HTMLElement) {
  const stretched = () => window.outerWidth > window.outerHeight !== window.innerWidth > window.innerHeight;
  if (!appleMobileHomeScreenApp() || !stretched()) return;
  element.style.visibility = "hidden";
  const start = performance.now();
  const check = () => {
    if (stretched() && performance.now() - start < limitMs) requestAnimationFrame(check);
    else element.style.visibility = "";
  };
  requestAnimationFrame(check);
}
