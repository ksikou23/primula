// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RunningGameAudio } from "../../src/features/home/RunningGameAudio";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, values?: Record<string, string>) => (values?.devices ? `${key}:${values.devices}` : key),
  }),
}));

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
  mocks.invoke.mockReset();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const slider = () => container.querySelector<HTMLInputElement>('input[type="range"]')!;
const button = (label: string) =>
  Array.from(container.querySelectorAll("button")).find(
    (element) => element.getAttribute("aria-label") === label || element.textContent === label,
  )!;

function setSlider(value: number) {
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  setter.call(slider(), String(value));
  slider().dispatchEvent(new Event("input", { bubbles: true }));
}

const state = (overrides: object = {}) => ({
  volume: { percent: 40, muted: false },
  outputs: [],
  isolated: false,
  ...overrides,
});

it("changes volume and mute with throttling", async () => {
  mocks.invoke.mockImplementation(async (command: string, args: { percent?: number | null; muted?: boolean | null }) =>
    command === "set_running_game_volume"
      ? state({ volume: { percent: args.percent ?? 40, muted: args.muted ?? false } })
      : state(),
  );
  await act(async () => root.render(<RunningGameAudio gameId="game-1" title="Game" />));
  expect(slider().value).toBe("40");

  await act(async () => {
    setSlider(60);
    setSlider(70);
  });
  await act(async () => vi.advanceTimersByTimeAsync(0));
  expect(mocks.invoke).toHaveBeenLastCalledWith("set_running_game_volume", {
    gameId: "game-1",
    percent: 70,
    muted: null,
  });
  await act(async () => vi.advanceTimersByTimeAsync(150));
  await act(async () => button("home.audio.mute").click());
  await act(async () => vi.advanceTimersByTimeAsync(150));
  expect(mocks.invoke).toHaveBeenLastCalledWith("set_running_game_volume", {
    gameId: "game-1",
    percent: null,
    muted: true,
  });
  expect(button("home.audio.unmute").getAttribute("aria-pressed")).toBe("true");
});

it("offers to send the game back to the default output", async () => {
  mocks.invoke.mockImplementation(async (command: string) =>
    command === "reset_running_game_output"
      ? state()
      : state({
          outputs: [
            { id: "display", name: "Display" },
            { id: "usb", name: null },
          ],
        }),
  );
  await act(async () => root.render(<RunningGameAudio gameId="game-1" title="Game" />));
  expect(container.textContent).toContain("home.audio.output:Display, home.audio.unknownDevice");
  await act(async () => button("home.audio.resetOutput").click());
  expect(mocks.invoke).toHaveBeenLastCalledWith("reset_running_game_output", { gameId: "game-1" });
  expect(container.textContent).not.toContain("home.audio.output");
});

it("leaves the output of a game isolated for a remote stream alone", async () => {
  mocks.invoke.mockResolvedValue(state({ outputs: [{ id: "display", name: "Display" }], isolated: true }));
  await act(async () => root.render(<RunningGameAudio gameId="game-1" title="Game" />));
  expect(container.textContent).toContain("home.audio.isolated");
  expect(container.textContent).not.toContain("home.audio.resetOutput");
});

it("disables controls without audio and reports errors", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.invoke
    .mockResolvedValueOnce(state({ volume: null }))
    .mockRejectedValueOnce("game_not_running")
    .mockRejectedValueOnce("audio_unavailable");
  await act(async () => root.render(<RunningGameAudio gameId="game-1" title="Game" />));
  expect(slider().disabled).toBe(true);
  expect(container.textContent).toContain("home.audio.noAudio");
  // A game that just exited is not an error; its card disappears with the next running games update.
  await act(async () => vi.advanceTimersByTimeAsync(1000));
  expect(container.querySelector('[role="alert"]')).toBeNull();
  expect(slider().disabled).toBe(true);
  await act(async () => vi.advanceTimersByTimeAsync(1000));
  expect(container.querySelector('[role="alert"]')!.textContent).toBe("home.audio.errors.audio_unavailable");
});
