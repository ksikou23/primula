// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { AudioNotifications } from "../../src/features/audio/AudioNotifications";
import { PlaytimeNotifications } from "../../src/features/playtime/PlaytimeNotifications";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), t: (key: string) => key }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: mocks.t }) }));

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.invoke.mockReset();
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

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

it("suppresses a transient information failure and delays a new persistent one", async () => {
  let noticeId: number | null = 1;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_audio_shutdown_status") return { shutdownFailed: false };
    if (command === "get_audio_notices")
      return noticeId === null
        ? []
        : [
            { id: noticeId, kind: "informationFailure", executableName: "" },
            { id: 10, kind: "manualReview", executableName: "game" },
          ];
    throw new Error(`Unexpected command: ${command}`);
  });
  await act(async () => root.render(<AudioNotifications />));
  expect(container.textContent).toContain("audio.manualReview");
  expect(container.textContent).not.toContain("audio.informationFailure");
  noticeId = null;
  await advance(1000);
  await advance(2000);
  expect(container.textContent).not.toContain("audio.informationFailure");
  noticeId = 2;
  await advance(1000);
  await advance(2999);
  expect(container.textContent).not.toContain("audio.informationFailure");
  await advance(1);
  expect(container.textContent).toContain("audio.informationFailure");
});

it("restarts the information-failure delay when its notice changes", async () => {
  let noticeId = 1;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_audio_shutdown_status") return { shutdownFailed: false };
    if (command === "get_audio_notices") return [{ id: noticeId, kind: "informationFailure", executableName: "" }];
    throw new Error(`Unexpected command: ${command}`);
  });
  await act(async () => root.render(<AudioNotifications />));
  await advance(2000);
  noticeId = 2;
  await advance(1000);
  expect(container.textContent).not.toContain("audio.informationFailure");
  await advance(2999);
  expect(container.textContent).not.toContain("audio.informationFailure");
  await advance(1);
  expect(container.textContent).toContain("audio.informationFailure");
});

it.each(["audio", "playtime"])("delays and clears automatic %s polling failures", async (feature) => {
  let failing = true;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_audio_shutdown_status") return { shutdownFailed: false };
    if (command === "get_audio_notices" || command === "get_playtime_status") {
      if (failing) throw new Error("polling failed");
      return command === "get_audio_notices" ? [] : { games: [], notices: [], shutdownFailed: false };
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  await act(async () => root.render(feature === "audio" ? <AudioNotifications /> : <PlaytimeNotifications />));
  await advance(2999);
  expect(container.textContent).not.toContain(`${feature}.statusError`);
  await advance(1);
  expect(container.textContent).toContain(`${feature}.statusError`);
  failing = false;
  await advance(1000);
  expect(container.textContent).not.toContain(`${feature}.statusError`);
});

it("does not display an automatically recovered polling failure", async () => {
  let failing = true;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command !== "get_playtime_status") throw new Error(`Unexpected command: ${command}`);
    if (failing) throw new Error("polling failed");
    return { games: [], notices: [], shutdownFailed: false };
  });
  await act(async () => root.render(<PlaytimeNotifications />));
  failing = false;
  await advance(1000);
  await advance(3000);
  expect(container.textContent).not.toContain("playtime.statusError");
});

it("shows playtime dismissal failures immediately and retains them across polling and other dismissals", async () => {
  let notices = [
    { id: 1, kind: "save_failed" },
    { id: 2, kind: "detection_failed" },
  ];
  mocks.invoke.mockImplementation(async (command: string, args?: { id: number }) => {
    if (command === "get_playtime_status") return { games: [], notices, shutdownFailed: false };
    if (command === "dismiss_playtime_notice" && args) {
      if (args.id === 1) throw new Error("dismiss failed");
      notices = notices.filter((notice) => notice.id !== args.id);
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  await act(async () => root.render(<PlaytimeNotifications />));
  const dismiss = async (kind: string) => {
    const notice = Array.from(container.querySelectorAll('[role="status"]')).find((element) =>
      element.textContent?.includes(`playtime.notice.${kind}`),
    );
    expect(notice).toBeDefined();
    await act(async () => {
      notice!.querySelector("button")!.click();
    });
  };
  await dismiss("save_failed");
  expect(container.textContent).toContain("playtime.actionError");
  await dismiss("detection_failed");
  await advance(1000);
  expect(container.textContent).toContain("playtime.actionError");
});
