// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ScreenshotButton } from "../../src/features/remote/ScreenshotButton";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.useFakeTimers();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function button() {
  return container.querySelector("button")!;
}

async function render(request: (path: string, body: object) => Promise<unknown>, onError = vi.fn()) {
  await act(async () => root.render(<ScreenshotButton request={request} disabled={false} onError={onError} />));
  return onError;
}

it("asks the PC for a screenshot and shows that it was saved for a moment", async () => {
  const request = vi.fn().mockResolvedValue({});
  const onError = await render(request);
  await act(async () => button().click());
  expect(request).toHaveBeenCalledWith("/api/game/screenshot", {});
  expect(button().textContent).toBe("screenshots.takeremote.screenshotSaved");
  expect(button().classList.contains("remote-screenshot-saved")).toBe(true);
  expect(onError).toHaveBeenLastCalledWith("");
  await act(async () => vi.advanceTimersByTime(2000));
  expect(button().textContent).toBe("screenshots.take");
});

it("tells why the PC could not take the screenshot", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const request = vi.fn().mockRejectedValue(new Error("window_minimized"));
  const onError = await render(request);
  await act(async () => button().click());
  expect(onError).toHaveBeenLastCalledWith("screenshots.errors.windowMinimized");
  expect(button().textContent).toBe("screenshots.take");
  expect(button().disabled).toBe(false);

  request.mockRejectedValue(new Error("HTTP 404"));
  await act(async () => button().click());
  expect(onError).toHaveBeenLastCalledWith("screenshots.errors.failed");
});

it("says nothing when the device is no longer allowed, as the app leaves the stream", async () => {
  const request = vi.fn().mockRejectedValue(new Error("unauthorized"));
  const onError = await render(request);
  await act(async () => button().click());
  expect(onError).toHaveBeenLastCalledWith("");
});
