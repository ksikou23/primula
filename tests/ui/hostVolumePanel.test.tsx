// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  CaptureVolumeNotice,
  HostVolumePanel,
  VolumeNotices,
  captureVolumeChanged,
  parseVolumeState,
  volumeNotice,
} from "../../src/features/remote/HostVolumePanel";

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

function slider() {
  return container.querySelector<HTMLInputElement>('input[type="range"]')!;
}

function setSlider(value: number) {
  const input = slider();
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  setter.call(input, String(value));
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

function button(label: string) {
  return Array.from(container.querySelectorAll("button")).find(
    (element) => element.getAttribute("aria-label") === label || element.textContent === label,
  )!;
}

const full = { percent: 100, muted: false };
const off = { enabled: false, deviceConfigured: true, active: false, error: null };

it("validates volume responses", () => {
  expect(parseVolumeState({ volume: null, capture: null, captureName: null, isolation: off })).toEqual({
    volume: null,
    capture: null,
    captureName: null,
    isolation: off,
  });
  expect(
    parseVolumeState({
      volume: { percent: 40, muted: true },
      capture: full,
      captureName: "primula-remote.exe",
      isolation: off,
    }),
  ).toEqual({
    volume: { percent: 40, muted: true },
    capture: full,
    captureName: "primula-remote.exe",
    isolation: off,
  });
  expect(() => parseVolumeState({ volume: null, capture: null, captureName: null })).toThrow();
  expect(() =>
    parseVolumeState({ volume: null, capture: null, captureName: null, isolation: { ...off, error: 1 } }),
  ).toThrow();
  expect(() => parseVolumeState({ volume: null, capture: null, captureName: 1, isolation: off })).toThrow();
  expect(() => parseVolumeState({ volume: { percent: "40", muted: true }, capture: null })).toThrow();
  expect(() => parseVolumeState({ volume: null })).toThrow();
});

it("treats only a lowered or muted capture volume as changed", () => {
  expect(captureVolumeChanged(null)).toBe(false);
  expect(captureVolumeChanged(full)).toBe(false);
  expect(captureVolumeChanged({ percent: 99, muted: false })).toBe(true);
  expect(captureVolumeChanged({ percent: 100, muted: true })).toBe(true);
});

it("resets the capture volume from the notice", async () => {
  const onReset = vi.fn();
  const onClose = vi.fn();
  const request = vi.fn(async () => ({
    volume: null,
    capture: full,
    captureName: "primula-remote.exe",
    isolation: off,
  }));
  await act(async () =>
    root.render(
      <CaptureVolumeNotice
        notice={{ capture: { percent: 30, muted: true }, name: "primula-remote.exe" }}
        request={request}
        onReset={onReset}
        onClose={onClose}
      />,
    ),
  );
  expect(container.textContent).toContain("remote.hostVolume.captureMuted");
  await act(async () => button("remote.hostVolume.resetCapture").click());
  expect(request).toHaveBeenCalledWith("/api/game/volume/capture/reset", {});
  expect(onReset).toHaveBeenCalledWith({
    volume: null,
    capture: full,
    captureName: "primula-remote.exe",
    isolation: off,
  });
  await act(async () => button("remote.hostVolume.dismissCapture").click());
  expect(onClose).toHaveBeenCalled();
});

it("loads the PC volume and throttles slider changes while dragging", async () => {
  const request = vi.fn(async (path: string, body: { percent?: number | null; muted?: boolean | null }) => {
    if (path === "/api/game/volume")
      return { volume: { percent: 5, muted: true }, capture: full, captureName: "primula-remote.exe", isolation: off };
    return {
      volume: { percent: body.percent ?? 5, muted: body.muted ?? true },
      capture: full,
      captureName: "primula-remote.exe",
      isolation: off,
    };
  });
  await act(async () =>
    root.render(
      <HostVolumePanel request={request} onClose={() => {}} streamVolume={100} onStreamVolumeChange={() => {}} />,
    ),
  );
  expect(slider().value).toBe("5");
  expect(button("remote.hostVolume.unmute").getAttribute("aria-pressed")).toBe("true");
  expect(container.textContent).not.toContain("remote.hostVolume.capture");

  await act(async () => {
    setSlider(20);
    setSlider(30);
    setSlider(40);
  });
  await act(async () => vi.advanceTimersByTimeAsync(0));
  expect(request).toHaveBeenLastCalledWith("/api/game/volume/set", { percent: 40, muted: null });
  await act(async () => {
    setSlider(50);
    setSlider(60);
  });
  expect(request).toHaveBeenCalledTimes(2);
  await act(async () => vi.advanceTimersByTimeAsync(150));
  expect(request).toHaveBeenCalledTimes(3);
  expect(request).toHaveBeenLastCalledWith("/api/game/volume/set", { percent: 60, muted: null });
  expect(slider().value).toBe("60");

  await act(async () => button("remote.hostVolume.reset").click());
  await act(async () => vi.advanceTimersByTimeAsync(150));
  expect(request).toHaveBeenLastCalledWith("/api/game/volume/set", { percent: 100, muted: false });
  expect(slider().value).toBe("100");
  expect(button("remote.hostVolume.mute").getAttribute("aria-pressed")).toBe("false");
});

it("disables controls without audio and reports errors", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const request = vi
    .fn<(path: string, body: object) => Promise<unknown>>()
    .mockResolvedValueOnce({ volume: null, capture: { percent: 40, muted: false }, captureName: null, isolation: off })
    .mockRejectedValueOnce(new Error("not_viewing"));
  await act(async () =>
    root.render(
      <HostVolumePanel request={request} onClose={() => {}} streamVolume={100} onStreamVolumeChange={() => {}} />,
    ),
  );
  expect(slider().disabled).toBe(true);
  expect(container.textContent).toContain("remote.hostVolume.noAudio");
  expect(container.textContent).toContain("remote.hostVolume.captureLowered");

  await act(async () => button("remote.hostVolume.refresh").click());
  expect(container.querySelector('[role="alert"]')!.textContent).toBe("remote.hostVolume.errors.not_viewing");
});

it("sends a pending change when the panel closes", async () => {
  const request = vi.fn(async (path: string) =>
    path === "/api/game/volume"
      ? { volume: { percent: 50, muted: false }, capture: full, captureName: "primula-remote.exe", isolation: off }
      : { volume: { percent: 70, muted: false }, capture: full, captureName: "primula-remote.exe", isolation: off },
  );
  await act(async () =>
    root.render(
      <HostVolumePanel request={request} onClose={() => {}} streamVolume={100} onStreamVolumeChange={() => {}} />,
    ),
  );
  await act(async () => vi.advanceTimersByTimeAsync(0));
  await act(async () => {
    setSlider(60);
  });
  await act(async () => vi.advanceTimersByTimeAsync(0));
  await act(async () => {
    setSlider(70);
  });
  await act(async () => root.unmount());
  expect(request).toHaveBeenLastCalledWith("/api/game/volume/set", { percent: 70, muted: null });
  root = createRoot(container);
});

function isolateButton() {
  return button("remote.hostVolume.isolate");
}

it("toggles audio isolation for the current stream", async () => {
  const state = (isolation: typeof off) => ({
    volume: { percent: 50, muted: false },
    capture: full,
    captureName: "primula-remote.exe",
    isolation,
  });
  const request = vi.fn(async (path: string, body: { enabled?: boolean }) =>
    path === "/api/game/isolation/set"
      ? state(body.enabled ? { ...off, enabled: true, active: true } : off)
      : state(off),
  );
  await act(async () =>
    root.render(
      <HostVolumePanel request={request} onClose={() => {}} streamVolume={100} onStreamVolumeChange={() => {}} />,
    ),
  );
  expect(isolateButton().getAttribute("aria-pressed")).toBe("false");
  await act(async () => isolateButton().click());
  expect(request).toHaveBeenLastCalledWith("/api/game/isolation/set", { enabled: true });
  expect(isolateButton().getAttribute("aria-pressed")).toBe("true");
  expect(container.textContent).toContain("remote.hostVolume.isolateActive");
  await act(async () => isolateButton().click());
  expect(request).toHaveBeenLastCalledWith("/api/game/isolation/set", { enabled: false });
  expect(container.textContent).not.toContain("remote.hostVolume.isolateActive");
});

it("explains why audio isolation is unavailable or failed", async () => {
  const responses = [
    { ...off, deviceConfigured: false },
    { ...off, enabled: true, error: "device_unavailable" },
    { ...off, enabled: true, error: "something_new" },
  ];
  for (const isolation of responses) {
    const request = vi.fn(async () => ({ volume: null, capture: full, captureName: null, isolation }));
    await act(async () =>
      root.render(
        <HostVolumePanel
          key={JSON.stringify(isolation)}
          request={request}
          onClose={() => {}}
          streamVolume={100}
          onStreamVolumeChange={() => {}}
        />,
      ),
    );
  }
  expect(container.querySelector('[role="alert"]')!.textContent).toBe("remote.hostVolume.isolationErrors.failed");

  await act(async () => root.unmount());
  root = createRoot(container);
  const request = vi.fn(async () => ({ volume: null, capture: full, captureName: null, isolation: responses[0] }));
  await act(async () =>
    root.render(
      <HostVolumePanel request={request} onClose={() => {}} streamVolume={100} onStreamVolumeChange={() => {}} />,
    ),
  );
  expect(isolateButton().disabled).toBe(true);
  expect(container.textContent).toContain("remote.hostVolume.isolateNoDevice");
});

it("notices failed isolation on connect only when it is enabled", async () => {
  const base = { volume: null, capture: full, captureName: null };
  expect(volumeNotice({ ...base, isolation: off })).toBeNull();
  expect(volumeNotice({ ...base, isolation: { ...off, error: "default_device" } })).toBeNull();
  const notice = volumeNotice({ ...base, isolation: { ...off, enabled: true, error: "default_device" } })!;
  expect(notice).toEqual({ capture: null, isolationError: "default_device" });

  const onClose = vi.fn();
  await act(async () =>
    root.render(<VolumeNotices notice={notice} request={vi.fn()} onChange={() => {}} onClose={onClose} />),
  );
  expect(container.textContent).toContain("remote.hostVolume.isolationErrors.default_device");
  await act(async () => button("remote.hostVolume.dismissIsolation").click());
  expect(onClose).toHaveBeenCalled();
});
