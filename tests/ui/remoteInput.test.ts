import { afterEach, describe, expect, it, vi } from "vitest";
import { RemoteInputController, type PointerInput } from "../../src/features/remote/remoteInput";
import type { RemoteInput } from "../../src/features/remote/remoteConnection";

function point(id: number, x: number, y: number, options: Partial<PointerInput> = {}): PointerInput {
  return { id, kind: "touch", button: 0, x, y, position: { x: x / 100, y: y / 100 }, ...options };
}

function setup() {
  const sent: RemoteInput[] = [];
  const input = new RemoteInputController((value) => {
    sent.push(value);
    return true;
  });
  return { sent, input };
}

afterEach(() => vi.useRealTimers());

describe("remote input gestures", () => {
  it("distinguishes a tap, long press and scroll", () => {
    vi.useFakeTimers();
    const { sent, input } = setup();
    input.down(point(1, 50, 50));
    input.up(point(1, 50, 50));
    input.down(point(2, 50, 50));
    vi.advanceTimersByTime(600);
    input.up(point(2, 50, 50));
    input.down(point(3, 50, 50));
    input.move(point(3, 50, 85));
    vi.advanceTimersByTime(600);
    input.up(point(3, 50, 85));
    expect(sent).toEqual([
      { action: "click", x: 0.5, y: 0.5 },
      { action: "right", x: 0.5, y: 0.5 },
      { action: "scroll", x: 0.5, y: 0.85, delta: 120 },
    ]);
  });

  it("drags with two fingers and releases when either finger ends", () => {
    vi.useFakeTimers();
    const { sent, input } = setup();
    input.down(point(1, 50, 50));
    input.down(point(2, 60, 50));
    input.move(point(1, 70, 50));
    input.up(point(2, 60, 50));
    input.up(point(1, 70, 50));
    vi.advanceTimersByTime(600);
    expect(sent).toEqual([{ action: "down", x: 0.5, y: 0.5 }, { action: "move", x: 0.7, y: 0.5 }, { action: "up" }]);
  });

  it("releases a drag on cancellation or an additional finger", () => {
    const { sent, input } = setup();
    input.down(point(1, 50, 50));
    input.down(point(2, 60, 50));
    input.down(point(3, 70, 50));
    input.up(point(1, 50, 50));
    input.up(point(2, 60, 50));
    input.up(point(3, 70, 50));
    input.down(point(4, 50, 50));
    input.down(point(5, 60, 50));
    input.up(point(4, 50, 50), true);
    input.cancel();
    expect(sent.map((item) => item.action)).toEqual(["down", "up", "down", "up"]);
  });

  it("supports mouse dragging, right-click and wheel direction", () => {
    const { sent, input } = setup();
    input.down(point(1, 50, 50, { kind: "mouse" }));
    input.move(point(1, 60, 50, { kind: "mouse" }));
    input.up(point(1, 60, 50, { kind: "mouse" }));
    input.down(point(2, 50, 50, { kind: "mouse", button: 2 }));
    input.up(point(2, 50, 50, { kind: "mouse", button: 2 }));
    input.wheel({ x: 0.5, y: 0.5 }, 1);
    input.wheel({ x: 0.5, y: 0.5 }, -1);
    expect(sent).toEqual([
      { action: "down", x: 0.5, y: 0.5 },
      { action: "move", x: 0.6, y: 0.5 },
      { action: "up" },
      { action: "right", x: 0.5, y: 0.5 },
      { action: "scroll", x: 0.5, y: 0.5, delta: -120 },
      { action: "scroll", x: 0.5, y: 0.5, delta: 120 },
    ]);
  });

  it("only sends hover moves for an idle mouse within the image", () => {
    const { sent, input } = setup();
    input.move(point(1, 50, 50, { kind: "mouse" }));
    input.move(point(1, 50, 50), true);
    input.move(point(1, 50, 50, { kind: "mouse", position: null }), true);
    input.move(point(1, 50, 50, { kind: "mouse" }), true);
    input.down(point(2, 50, 50));
    input.move(point(1, 60, 50, { kind: "mouse" }), true);
    input.up(point(2, 50, 50), true);
    input.down(point(1, 50, 50, { kind: "mouse" }));
    input.move(point(1, 60, 50, { kind: "mouse" }), true);
    input.up(point(1, 60, 50, { kind: "mouse" }));
    expect(sent).toEqual([
      { action: "move", x: 0.5, y: 0.5 },
      { action: "down", x: 0.5, y: 0.5 },
      { action: "move", x: 0.6, y: 0.5 },
      { action: "up" },
    ]);
  });

  it("does not click outside the image or after movement and interruption", () => {
    vi.useFakeTimers();
    const { sent, input } = setup();
    input.down(point(1, 50, 50));
    input.move(point(1, 65, 50, { position: null }));
    input.up(point(1, 50, 50));
    input.down(point(2, 50, 50));
    input.up(point(2, 50, 50), true);
    input.down(point(3, 50, 50, { position: null }));
    input.up(point(3, 50, 50));
    vi.advanceTimersByTime(600);
    expect(sent).toEqual([]);
  });

  it("maps uninterrupted black-bar taps and long presses to the center", () => {
    vi.useFakeTimers();
    const { sent, input } = setup();
    const bar = (id: number, x = 10, y = 10, options: Partial<PointerInput> = {}) =>
      point(id, x, y, { position: null, blackBar: { x: 0.5, y: 0.5 }, ...options });
    input.down(bar(1));
    input.up(bar(1));
    input.down(bar(2, 10, 10, { kind: "mouse" }));
    input.up(bar(2, 10, 10, { kind: "mouse" }));
    input.down(bar(3));
    vi.advanceTimersByTime(600);
    input.up(bar(3));
    input.down(bar(4));
    input.move(bar(4, 30, 10));
    vi.advanceTimersByTime(600);
    input.up(bar(4, 30, 10));
    input.down(bar(5));
    input.up(bar(5), true);
    input.down(bar(6));
    input.down(point(7, 50, 50));
    vi.advanceTimersByTime(600);
    input.up(bar(6));
    input.up(point(7, 50, 50));
    input.down(bar(8, 10, 10, { kind: "mouse", button: 2 }));
    input.up(bar(8, 10, 10, { kind: "mouse", button: 2 }));
    input.down(bar(9, 10, 10, { kind: "mouse" }));
    vi.advanceTimersByTime(600);
    input.up(bar(9, 10, 10, { kind: "mouse" }));
    expect(sent).toEqual([
      { action: "click", x: 0.5, y: 0.5 },
      { action: "click", x: 0.5, y: 0.5 },
      { action: "right", x: 0.5, y: 0.5 },
      { action: "right", x: 0.5, y: 0.5 },
    ]);
  });

  it("sends black-bar input to the given target position", () => {
    const { sent, input } = setup();
    input.down(point(1, 10, 50, { position: null, blackBar: { x: 0, y: 0.5 } }));
    input.up(point(1, 10, 50, { position: null, blackBar: { x: 0, y: 0.5 } }));
    input.down(point(2, 10, 50, { position: null, blackBar: null }));
    input.up(point(2, 10, 50, { position: null, blackBar: null }));
    expect(sent).toEqual([{ action: "click", x: 0, y: 0.5 }]);
  });

  it("scrolls at the center when swiping on a black bar", () => {
    vi.useFakeTimers();
    const { sent, input } = setup();
    const bar = (y: number) => point(1, 10, y, { position: null, blackBar: { x: 0.5, y: 0.5 } });
    input.down(bar(50));
    input.move(bar(85));
    input.move(bar(45));
    vi.advanceTimersByTime(600);
    input.up(bar(45));
    expect(sent).toEqual([
      { action: "scroll", x: 0.5, y: 0.5, delta: 120 },
      { action: "scroll", x: 0.5, y: 0.5, delta: -120 },
    ]);
  });

  it("stops a gesture after sending input fails", () => {
    const send = vi.fn<(input: RemoteInput) => boolean>().mockReturnValueOnce(false);
    const input = new RemoteInputController(send);
    input.down(point(1, 50, 50, { kind: "mouse" }));
    input.move(point(1, 60, 50, { kind: "mouse" }));
    input.up(point(1, 60, 50, { kind: "mouse" }));
    expect(send).toHaveBeenCalledOnce();
    expect(send).toHaveBeenCalledWith({ action: "down", x: 0.5, y: 0.5 });
  });
});
