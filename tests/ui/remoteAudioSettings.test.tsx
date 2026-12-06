// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RemoteAudioSettings } from "../../src/features/settings/remote/RemoteAudioSettings";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, values?: Record<string, string>) => (values?.name ? `${key}:${values.name}` : key),
  }),
}));

const devices = [
  { id: "speakers", name: "Speakers", isDefault: true, isCommunications: false },
  { id: "display", name: "Display", isDefault: false, isCommunications: false },
];

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
  mocks.invoke.mockReset();
  vi.restoreAllMocks();
});

function mockBackend(settings: { isolate: boolean; deviceId: string | null }, listed = devices) {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_audio_settings") return settings;
    if (command === "list_output_devices") return listed;
    return undefined;
  });
}

const select = () => container.querySelector("select")!;
const toggle = () => container.querySelector<HTMLElement>('[role="switch"]')!;

it("lists output devices without allowing the default one", async () => {
  mockBackend({ isolate: false, deviceId: null });
  await act(async () => root.render(<RemoteAudioSettings />));
  const options = Array.from(select().options);
  expect(options.map((option) => option.value)).toEqual(["", "speakers", "display"]);
  expect(options[1].disabled).toBe(true);
  expect(options[1].textContent).toBe("remoteAdmin.audioIsolation.defaultDevice:Speakers");
  expect(toggle().getAttribute("aria-disabled") ?? String(toggle().hasAttribute("data-disabled"))).toMatch(/true/);
});

it("saves the chosen device and the isolation switch", async () => {
  mockBackend({ isolate: false, deviceId: null });
  await act(async () => root.render(<RemoteAudioSettings />));
  await act(async () => {
    select().value = "display";
    select().dispatchEvent(new Event("change", { bubbles: true }));
  });
  expect(mocks.invoke).toHaveBeenCalledWith("set_remote_audio_settings", {
    settings: { isolate: false, deviceId: "display" },
  });
  await act(async () => toggle().click());
  expect(mocks.invoke).toHaveBeenLastCalledWith("set_remote_audio_settings", {
    settings: { isolate: true, deviceId: "display" },
  });

  await act(async () => {
    select().value = "";
    select().dispatchEvent(new Event("change", { bubbles: true }));
  });
  expect(mocks.invoke).toHaveBeenLastCalledWith("set_remote_audio_settings", {
    settings: { isolate: false, deviceId: null },
  });
});

it("warns when the saved device is missing or became the default", async () => {
  mockBackend({ isolate: true, deviceId: "usb" });
  await act(async () => root.render(<RemoteAudioSettings />));
  expect(select().value).toBe("usb");
  expect(container.textContent).toContain("remoteAdmin.audioIsolation.deviceMissing");

  await act(async () => root.unmount());
  root = createRoot(container);
  mockBackend({ isolate: true, deviceId: "display" }, [
    { id: "speakers", name: "Speakers", isDefault: false, isCommunications: false },
    { id: "display", name: "Display", isDefault: true, isCommunications: false },
  ]);
  await act(async () => root.render(<RemoteAudioSettings />));
  expect(container.textContent).toContain("remoteAdmin.audioIsolation.defaultSelected");
});

it("marks the default communications device and warns when it is selected", async () => {
  const listed = [
    { id: "speakers", name: "Speakers", isDefault: true, isCommunications: false },
    { id: "cable", name: "Cable", isDefault: false, isCommunications: true },
    { id: "display", name: "Display", isDefault: false, isCommunications: false },
  ];
  mockBackend({ isolate: false, deviceId: "display" }, listed);
  await act(async () => root.render(<RemoteAudioSettings />));
  const cable = Array.from(select().options).find((option) => option.value === "cable")!;
  expect(cable.disabled).toBe(false);
  expect(cable.textContent).toBe("remoteAdmin.audioIsolation.communicationsDevice:Cable");
  expect(container.textContent).not.toContain("remoteAdmin.audioIsolation.communicationsSelected");

  await act(async () => {
    select().value = "cable";
    select().dispatchEvent(new Event("change", { bubbles: true }));
  });
  expect(container.textContent).toContain("remoteAdmin.audioIsolation.communicationsSelected");
});

it("reports failures", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_audio_settings") return { isolate: false, deviceId: "display" };
    if (command === "list_output_devices") throw new Error("COM failure");
    throw new Error("save failed");
  });
  await act(async () => root.render(<RemoteAudioSettings />));
  expect(container.textContent).toContain("remoteAdmin.audioIsolation.devicesError");
});
