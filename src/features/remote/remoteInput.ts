import type { RemoteInput } from "./remoteConnection";

export type Position = { x: number; y: number };
export type PointerInput = {
  id: number;
  kind: string;
  button: number;
  x: number;
  y: number;
  position: Position | null;
  // Where a press outside the image but on a black bar is sent, when black-bar input is enabled.
  blackBar?: Position | null;
};

type Gesture = {
  id: number;
  kind: string;
  x: number;
  y: number;
  lastY: number;
  position: Position;
  moved: boolean;
  handled: boolean;
  pressed: boolean;
  blackBar: boolean;
  secondId?: number;
};

export class RemoteInputController {
  private readonly pointers = new Set<number>();
  private gesture: Gesture | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly send: (input: RemoteInput) => boolean) {}

  private clearTimer() {
    if (this.timer !== undefined) clearTimeout(this.timer);
    this.timer = undefined;
  }

  private finish(sendRelease: boolean) {
    this.clearTimer();
    const pressed = this.gesture?.pressed;
    this.gesture = null;
    if (pressed && sendRelease) this.send({ action: "up" });
  }

  cancel(sendRelease = true) {
    this.pointers.clear();
    this.finish(sendRelease);
  }

  down(event: PointerInput) {
    if (event.button !== 0 && !(event.kind === "mouse" && event.button === 2)) return;
    this.pointers.add(event.id);
    const current = this.gesture;
    if (this.pointers.size > 1) {
      if (
        this.pointers.size === 2 &&
        current &&
        current.kind === "touch" &&
        event.kind === "touch" &&
        event.position &&
        !current.moved &&
        !current.handled &&
        !current.pressed &&
        !current.blackBar
      ) {
        this.clearTimer();
        current.secondId = event.id;
        if (this.send({ action: "down", ...current.position })) current.pressed = true;
        else this.cancel(false);
      } else {
        this.finish(true);
      }
      return;
    }
    const position = event.position ?? event.blackBar;
    if (!position) return;
    const gesture: Gesture = {
      id: event.id,
      kind: event.kind,
      x: event.x,
      y: event.y,
      lastY: event.y,
      position,
      moved: false,
      handled: false,
      pressed: false,
      blackBar: !event.position,
    };
    this.gesture = gesture;
    if (gesture.blackBar && event.kind !== "touch" && !(event.kind === "mouse" && event.button === 2)) {
      this.timer = setTimeout(() => {
        this.timer = undefined;
        if (this.gesture === gesture) gesture.handled = true;
      }, 600);
    } else if (event.kind === "mouse") {
      if (event.button === 2) {
        gesture.handled = true;
        if (!this.send({ action: "right", ...gesture.position })) this.cancel(false);
      } else if (this.send({ action: "down", ...gesture.position })) {
        gesture.pressed = true;
      } else {
        this.cancel(false);
      }
    } else {
      this.timer = setTimeout(() => {
        this.timer = undefined;
        if (this.gesture !== gesture || gesture.moved || this.pointers.size !== 1) return;
        gesture.handled = true;
        if (!this.send({ action: "right", ...gesture.position })) this.cancel(false);
      }, 600);
    }
  }

  move(event: PointerInput, hover = false, reverseSwipe = false) {
    const gesture = this.gesture;
    if (!gesture) {
      if (hover && this.pointers.size === 0 && event.kind === "mouse" && event.position) {
        if (!this.send({ action: "move", ...event.position })) this.cancel(false);
      }
      return;
    }
    if (gesture.id !== event.id) return;
    if (Math.hypot(event.x - gesture.x, event.y - gesture.y) > 10) {
      gesture.moved = true;
      this.clearTimer();
    }
    const position = gesture.blackBar && gesture.kind === "touch" ? gesture.position : event.position;
    if (!position || (gesture.blackBar && gesture.kind !== "touch")) return;
    if (gesture.pressed) {
      if (!this.send({ action: "move", ...position })) this.cancel(false);
    } else if (!gesture.handled && gesture.moved) {
      const distance = event.y - gesture.lastY;
      if (Math.abs(distance) >= 30) {
        gesture.lastY = event.y;
        const delta = distance > 0 !== reverseSwipe ? 120 : -120;
        if (!this.send({ action: "scroll", ...position, delta })) {
          this.cancel(false);
        }
      }
    }
  }

  up(event: PointerInput, cancelled = false) {
    this.pointers.delete(event.id);
    const gesture = this.gesture;
    if (!gesture || (gesture.id !== event.id && gesture.secondId !== event.id)) return;
    const click =
      !cancelled &&
      !gesture.pressed &&
      !gesture.handled &&
      !gesture.moved &&
      gesture.id === event.id &&
      this.pointers.size === 0 &&
      (gesture.blackBar || event.position !== null) &&
      Math.hypot(event.x - gesture.x, event.y - gesture.y) <= 10;
    this.finish(true);
    if (click) this.send({ action: "click", ...gesture.position });
  }

  wheel(position: Position, deltaY: number, reverse = false) {
    if (deltaY !== 0 && Number.isFinite(deltaY)) {
      this.send({ action: "scroll", ...position, delta: deltaY > 0 !== reverse ? -120 : 120 });
    }
  }
}
