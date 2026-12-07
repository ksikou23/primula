// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { watchBackendChanges } from "../../src/lib/backendChanges";

const mocks = vi.hoisted(() => ({ listen: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));

let emit: (() => void) | undefined;
let unlisten: ReturnType<typeof vi.fn>;

beforeEach(() => {
  vi.useFakeTimers();
  emit = undefined;
  unlisten = vi.fn();
  mocks.listen.mockImplementation(async (_event: string, handler: () => void) => {
    emit = handler;
    return unlisten;
  });
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  mocks.listen.mockReset();
});

it("loads after subscribing and again only when the change is reported", async () => {
  const load = vi.fn(async () => true);
  const stop = watchBackendChanges("changed", load);
  await vi.advanceTimersByTimeAsync(0);
  expect(mocks.listen).toHaveBeenCalledWith("changed", expect.any(Function));
  expect(load).toHaveBeenCalledTimes(1);

  await vi.advanceTimersByTimeAsync(10_000);
  expect(load).toHaveBeenCalledTimes(1);

  emit!();
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(2);

  stop();
  await vi.advanceTimersByTimeAsync(0);
  expect(unlisten).toHaveBeenCalled();
});

it("retries a failed load until it succeeds", async () => {
  let succeed = false;
  const load = vi.fn(async () => succeed);
  const stop = watchBackendChanges("changed", load, { retryMs: 1000 });
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(1000);
  expect(load).toHaveBeenCalledTimes(2);
  succeed = true;
  await vi.advanceTimersByTimeAsync(1000);
  expect(load).toHaveBeenCalledTimes(3);
  await vi.advanceTimersByTimeAsync(5000);
  expect(load).toHaveBeenCalledTimes(3);
  stop();
});

it("loads again after a change reported during a load", async () => {
  let finish: (() => void) | undefined;
  const load = vi.fn(
    () =>
      new Promise<boolean>((resolve) => {
        finish = () => resolve(true);
      }),
  );
  const stop = watchBackendChanges("changed", load);
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(1);
  emit!();
  emit!();
  expect(load).toHaveBeenCalledTimes(1);
  finish!();
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(2);
  finish!();
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(2);
  stop();
});

it("polls when the change cannot be subscribed to", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.listen.mockRejectedValue(new Error("unavailable"));
  const load = vi.fn(async () => true);
  const stop = watchBackendChanges("changed", load, { retryMs: 1000 });
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(2000);
  expect(load).toHaveBeenCalledTimes(3);
  stop();
  await vi.advanceTimersByTimeAsync(2000);
  expect(load).toHaveBeenCalledTimes(3);
});

it("refreshes periodically only while the page is visible", async () => {
  const load = vi.fn(async () => true);
  let visibility: DocumentVisibilityState = "visible";
  vi.spyOn(document, "visibilityState", "get").mockImplementation(() => visibility);
  const stop = watchBackendChanges("changed", load, { refreshMs: 10_000 });
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(load).toHaveBeenCalledTimes(2);
  visibility = "hidden";
  await vi.advanceTimersByTimeAsync(20_000);
  expect(load).toHaveBeenCalledTimes(2);
  visibility = "visible";
  document.dispatchEvent(new Event("visibilitychange"));
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(3);
  stop();
  await vi.advanceTimersByTimeAsync(20_000);
  expect(load).toHaveBeenCalledTimes(3);
});

it("loads again when the window regains focus only if asked to", async () => {
  const load = vi.fn(async () => true);
  const stopWithout = watchBackendChanges("changed", load);
  await vi.advanceTimersByTimeAsync(0);
  window.dispatchEvent(new Event("focus"));
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(1);
  stopWithout();

  const stop = watchBackendChanges("changed", load, { reloadOnFocus: true });
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(2);
  window.dispatchEvent(new Event("focus"));
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(3);
  stop();
  window.dispatchEvent(new Event("focus"));
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(3);
});

it("loads once after subscribing to several events and again when any of them is reported", async () => {
  const handlers = new Map<string, () => void>();
  const stops = new Map<string, ReturnType<typeof vi.fn>>();
  mocks.listen.mockImplementation(async (event: string, handler: () => void) => {
    handlers.set(event, handler);
    const stop = vi.fn();
    stops.set(event, stop);
    return stop;
  });
  const load = vi.fn(async () => true);
  const stop = watchBackendChanges(["first", "second"], load);
  await vi.advanceTimersByTimeAsync(0);
  expect([...handlers.keys()]).toEqual(["first", "second"]);
  expect(load).toHaveBeenCalledTimes(1);

  handlers.get("second")!();
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(2);
  handlers.get("first")!();
  await vi.advanceTimersByTimeAsync(0);
  expect(load).toHaveBeenCalledTimes(3);

  stop();
  await vi.advanceTimersByTimeAsync(0);
  expect(stops.get("first")).toHaveBeenCalled();
  expect(stops.get("second")).toHaveBeenCalled();
});
