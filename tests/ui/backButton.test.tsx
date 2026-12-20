// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { BackButton } from "../../src/components/BackButton";

it("goes back with the mouse's back button and Alt+Left unless a dialog is open", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const dialog = document.createElement("div");
  dialog.setAttribute("role", "dialog");
  const root = createRoot(container);
  const first = vi.fn();
  const onBack = vi.fn();
  const mouse = (button: number) =>
    document.body.dispatchEvent(new MouseEvent("mouseup", { bubbles: true, cancelable: true, button }));
  const key = (init: KeyboardEventInit) =>
    document.body.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
  try {
    await act(async () => root.render(<BackButton label="Back" onBack={first} />));
    await act(async () => root.render(<BackButton label="Back" onBack={onBack} />));
    mouse(0);
    mouse(4);
    key({ key: "ArrowLeft" });
    key({ key: "ArrowLeft", altKey: true, ctrlKey: true });
    expect(onBack).not.toHaveBeenCalled();

    mouse(3);
    expect(onBack).toHaveBeenCalledTimes(1);
    key({ key: "ArrowLeft", altKey: true });
    expect(onBack).toHaveBeenCalledTimes(2);
    container.querySelector("button")!.click();
    expect(onBack).toHaveBeenCalledTimes(3);

    document.body.appendChild(dialog);
    mouse(3);
    key({ key: "ArrowLeft", altKey: true });
    expect(onBack).toHaveBeenCalledTimes(3);
    expect(first).not.toHaveBeenCalled();
    dialog.remove();
  } finally {
    dialog.remove();
    await act(async () => root.unmount());
    container.remove();
  }
  mouse(3);
  expect(onBack).toHaveBeenCalledTimes(3);
});
