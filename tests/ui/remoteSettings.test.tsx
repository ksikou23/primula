// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { RemoteSettings } from "../../src/features/settings/remote/RemoteSettings";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  openUrl: vi.fn(),
  getRemotePort: vi.fn().mockResolvedValue(10039),
  getRemoteSettings: vi.fn().mockResolvedValue({ enabled: false, origin: "", notifyConnections: true }),
  gamesError: false,
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string, args?: unknown) =>
    command === "get_remote_port"
      ? mocks.getRemotePort()
      : command === "get_remote_settings"
        ? mocks.getRemoteSettings()
        : command === "get_remote_audio_settings"
          ? Promise.resolve({ isolate: true, deviceId: "display" })
          : command === "list_output_devices"
            ? Promise.resolve([{ id: "display", name: "Display", isDefault: false, isCommunications: false }])
            : args === undefined
              ? mocks.invoke(command)
              : mocks.invoke(command, args),
}));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: mocks.openUrl }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, options?: Record<string, unknown>) => (options ? `${key} ${JSON.stringify(options)}` : key),
    i18n: { language: "en" },
  }),
}));
vi.mock("../../src/gameData", () => ({ useGameData: () => ({ data: { gamesById: new Map() } }) }));
vi.mock("../../src/features/games/runningGames", () => ({
  useRunningGamesSnapshot: () =>
    mocks.gamesError
      ? { status: "error", error: "failed" }
      : {
          status: "loaded",
          result: { games: [{ gameId: "game-1", title: "Game", executablePath: "game.exe" }] },
        },
}));

afterEach(() => {
  mocks.invoke.mockReset();
  mocks.openUrl.mockReset();
  mocks.getRemotePort.mockReset().mockResolvedValue(10039);
  mocks.getRemoteSettings.mockReset().mockResolvedValue({ enabled: false, origin: "", notifyConnections: true });
  mocks.gamesError = false;
  vi.restoreAllMocks();
});

/** Opens a tab. Some hidden tabs stay in the document, so look for buttons in the one shown. */
async function openTab(container: HTMLElement, title: string) {
  const tab = Array.from(container.querySelectorAll<HTMLElement>('[role="tab"]')).find(
    (item) => item.textContent === title,
  )!;
  await act(async () => tab.click());
}

/** Confirms in the dialog that a removal button opens. */
async function confirm() {
  const buttons = document.querySelectorAll<HTMLButtonElement>('[role="alertdialog"] button');
  await act(async () => buttons[buttons.length - 1].click());
}

it("opens official software download pages and reports failures", async () => {
  mocks.invoke.mockResolvedValue(null);
  mocks.openUrl.mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("open failed"));
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    const buttons = Array.from(container.querySelectorAll("button"));
    const tailscale = buttons.find((button) => button.textContent?.includes("https://tailscale.com/download"))!;
    const gstreamer = buttons.find((button) =>
      button.textContent?.includes("https://gstreamer.freedesktop.org/download/"),
    )!;
    await act(async () => tailscale.click());
    expect(mocks.openUrl).toHaveBeenCalledWith("https://tailscale.com/download");
    await act(async () => gstreamer.click());
    expect(mocks.openUrl).toHaveBeenCalledWith("https://gstreamer.freedesktop.org/download/");
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remoteAdmin.downloadError");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows localized guidance when the configured GStreamer path is invalid", async () => {
  mocks.getRemoteSettings.mockResolvedValue({ enabled: false, origin: "https://device.tailnet.ts.net" });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status") return null;
    if (command === "start_remote") throw "remote_gstreamer_path_invalid";
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    const enable = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "remoteAdmin.enable",
    )!;
    await act(async () => enable.click());
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remoteAdmin.invalidGstreamerPath");
    expect(container.textContent).not.toContain("remote_gstreamer_path_invalid");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("loads and saves the address, and can disable startup after a failed automatic start", async () => {
  mocks.getRemoteSettings.mockResolvedValue({ enabled: true, origin: "https://old.tailnet.ts.net" });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status") return null;
    if (command === "set_remote_origin" || command === "stop_remote") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (key: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === key)!;
  try {
    await act(async () => root.render(<RemoteSettings />));
    const steps = Array.from(container.querySelectorAll("ol h2")).map((heading) => heading.textContent);
    expect(steps).toEqual([
      "1remoteAdmin.steps.software",
      "2remoteAdmin.steps.address",
      "3remoteAdmin.steps.serve",
      "4remoteAdmin.steps.enable",
    ]);
    const input = container.querySelector<HTMLInputElement>("#remote-origin")!;
    expect(input.value).toBe("https://old.tailnet.ts.net");
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(
        input,
        "https://new.tailnet.ts.net",
      );
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => button("remoteAdmin.saveOrigin").click());
    expect(mocks.invoke).toHaveBeenCalledWith("set_remote_origin", { origin: "https://new.tailnet.ts.net" });
    await act(async () => button("remoteAdmin.stop").click());
    expect(mocks.invoke).toHaveBeenCalledWith("stop_remote");
    expect(container.textContent).not.toContain("remoteAdmin.stop");
    expect(input.value).toBe("https://new.tailnet.ts.net");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports an address save failure without losing the edited value", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status") return null;
    if (command === "set_remote_origin") throw new Error("Invalid address");
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    const input = container.querySelector<HTMLInputElement>("#remote-origin")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "https://example.com");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const save = Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === "remoteAdmin.saveOrigin",
    )!;
    await act(async () => save.click());
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("Invalid address");
    expect(input.value).toBe("https://example.com");
    expect(save.disabled).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("saves a fixed port, validates it, and requires saving before startup", async () => {
  mocks.getRemotePort.mockResolvedValue(4321);
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status") return null;
    if (command === "set_remote_port") return;
    if (command === "start_remote") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (key: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === key)!;
  const change = async (input: HTMLInputElement, value: string) => {
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  try {
    await act(async () => root.render(<RemoteSettings />));
    const port = container.querySelector<HTMLInputElement>("#remote-port")!;
    expect(port.value).toBe("4321");
    await change(container.querySelector<HTMLInputElement>("#remote-origin")!, "https://device.tailnet.ts.net");
    await change(port, "65536");
    expect(container.textContent).toContain("remoteAdmin.invalidPort");
    expect(button("remoteAdmin.savePort").disabled).toBe(true);
    expect(button("remoteAdmin.enable").disabled).toBe(true);
    await change(port, "6789");
    expect(button("remoteAdmin.enable").disabled).toBe(true);
    await act(async () => button("remoteAdmin.savePort").click());
    expect(mocks.invoke).toHaveBeenCalledWith("set_remote_port", { port: 6789 });
    expect(button("remoteAdmin.enable").disabled).toBe(false);
    await act(async () => button("remoteAdmin.enable").click());
    expect(mocks.invoke).toHaveBeenCalledWith("start_remote", {
      gameId: null,
      origin: "https://device.tailnet.ts.net",
    });
    await change(port, "");
    expect(container.textContent).toContain("remoteAdmin.invalidPort");
    expect(button("remoteAdmin.savePort").disabled).toBe(true);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports a port loading error and allows retry", async () => {
  mocks.getRemotePort.mockRejectedValueOnce(new Error("Settings unavailable")).mockResolvedValueOnce(4321);
  mocks.invoke.mockResolvedValue(null);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("Settings unavailable");
    expect(container.querySelector<HTMLInputElement>("#remote-port")?.disabled).toBe(true);
    const retry = Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === "remoteAdmin.retryPort",
    )!;
    await act(async () => retry.click());
    expect(container.querySelector('[role="alert"]')).toBeNull();
    expect(container.querySelector<HTMLInputElement>("#remote-port")?.value).toBe("4321");
    expect(container.querySelector<HTMLInputElement>("#remote-port")?.disabled).toBe(false);
    expect(container.querySelector("code")?.textContent).toBe("tailscale serve --bg --https=443 http://127.0.0.1:4321");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("copies the Serve command using saved settings and reports clipboard errors", async () => {
  mocks.getRemotePort.mockResolvedValue(4321);
  mocks.getRemoteSettings.mockResolvedValue({ enabled: false, origin: "https://device.tailnet.ts.net:8443" });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status") return null;
    if (command === "set_remote_port" || command === "set_remote_origin") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  const clipboardDescriptor = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  const writeText = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("Clipboard unavailable"));
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (key: string) =>
    Array.from(container.querySelectorAll("button")).find((item) => item.textContent === key)!;
  const change = async (input: HTMLInputElement, value: string) => {
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  try {
    await act(async () => root.render(<RemoteSettings />));
    const command = () => container.querySelector("code")!.textContent;
    expect(command()).toBe("tailscale serve --bg --https=8443 http://127.0.0.1:4321");
    expect(container.textContent).not.toContain("remoteAdmin.serveCommandUnsaved");
    await change(container.querySelector<HTMLInputElement>("#remote-port")!, "6789");
    await change(container.querySelector<HTMLInputElement>("#remote-origin")!, "https://device.tailnet.ts.net:9443");
    expect(command()).toBe("tailscale serve --bg --https=8443 http://127.0.0.1:4321");
    expect(container.textContent).toContain("remoteAdmin.serveCommandUnsaved");
    await act(async () => button("remoteAdmin.copyCommand").click());
    expect(writeText).toHaveBeenCalledWith(command());
    expect(container.textContent).toContain("remoteAdmin.commandCopied");
    await act(async () => button("remoteAdmin.copyCommand").click());
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remoteAdmin.commandCopyError");
    await act(async () => button("remoteAdmin.savePort").click());
    expect(command()).toBe("tailscale serve --bg --https=8443 http://127.0.0.1:6789");
    expect(container.textContent).not.toContain("remoteAdmin.commandCopyError");
    await act(async () => button("remoteAdmin.saveOrigin").click());
    expect(command()).toBe("tailscale serve --bg --https=9443 http://127.0.0.1:6789");
    expect(container.textContent).not.toContain("remoteAdmin.serveCommandUnsaved");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    if (clipboardDescriptor) Object.defineProperty(navigator, "clipboard", clipboardDescriptor);
    else Reflect.deleteProperty(navigator, "clipboard");
  }
});

it("does not produce a Serve command for an invalid saved origin", async () => {
  mocks.getRemoteSettings.mockResolvedValue({ enabled: false, origin: "not-an-address" });
  mocks.invoke.mockResolvedValue(null);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.querySelector("code")).toBeNull();
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remoteAdmin.serveCommandUnavailable");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("uses the active session address and port for the Serve command", async () => {
  mocks.getRemotePort.mockResolvedValue(1111);
  mocks.getRemoteSettings.mockResolvedValue({ enabled: true, origin: "https://device.tailnet.ts.net:8443" });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return { gameId: null, origin: "https://device.tailnet.ts.net:9443", port: 4321 };
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_peers") return [];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    await openTab(container, "remoteAdmin.tabs.settings");
    expect(container.querySelector("code")?.textContent).toBe(
      "tailscale serve --bg --https=9443 http://127.0.0.1:4321",
    );
    expect(container.querySelector("#remote-port")).toBeNull();
    expect(container.textContent).not.toContain("remoteAdmin.savePort");
    expect(container.textContent).toContain("remoteAdmin.localPort: 127.0.0.1:4321");
    expect(container.textContent).toContain("remoteAdmin.origin: https://device.tailnet.ts.net:9443");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("starts the service without a game, manages pairing, and disables it", async () => {
  let session: { gameId: null; origin: string; port: number } | null = null;
  let devices = [
    { id: "0123456789abcdef0123456789abcdef", name: "Phone", kind: "device", unlock: "none" },
    { id: "fedcba9876543210fedcba9876543210", name: "PC", kind: "hub", unlock: "none" },
  ];
  mocks.invoke.mockImplementation(async (command: string, args?: Record<string, string>) => {
    if (command === "get_remote_status") return session;
    if (command === "list_remote_devices") return devices;
    if (command === "list_remote_peers") return [];
    if (command === "list_remote_passkeys") return [];
    if (command === "get_remote_last_connected") return {};
    if (command === "start_remote") {
      session = { gameId: null, origin: args!.origin, port: 4321 };
      return 4321;
    }
    if (command === "begin_remote_pairing")
      return { pin: args!.kind === "hub" ? "654321" : "123456", expires_in_seconds: 300 };
    if (command === "revoke_remote_device") {
      devices = devices.filter((device) => device.id !== args!.id);
      return;
    }
    if (command === "stop_remote") {
      session = null;
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === text && !item.closest("[hidden]"),
    )!;
  try {
    await act(async () => root.render(<RemoteSettings />));
    const input = container.querySelector<HTMLInputElement>("#remote-origin")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(
        input,
        "https://device.tailnet.ts.net",
      );
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await act(async () => button("remoteAdmin.enable").click());
    expect(mocks.invoke).toHaveBeenCalledWith("start_remote", {
      gameId: null,
      origin: "https://device.tailnet.ts.net",
    });
    const shown = () => container.querySelector('[role="tabpanel"]:not([hidden])')!.textContent;
    expect(shown()).toContain("Phone");
    expect(shown()).toContain("remoteAdmin.lastSeenUnknown");
    // A hub is listed with the other PCs. It has no lock of its own, so it has no passkey setting.
    expect(container.querySelectorAll('[role="tabpanel"]:not([hidden]) summary')).toHaveLength(1);
    expect(container.textContent.match(/remoteAdmin\.requirePasskey/g)).toHaveLength(1);
    await act(async () => button("relayAdmin.addDevice").click());
    expect(mocks.invoke).toHaveBeenCalledWith("begin_remote_pairing", { kind: "device", relay: false });
    expect(shown()).toContain("relayAdmin.pairingSteps");
    expect(shown()).toContain("remoteAdmin.pin: 123456");
    await openTab(container, "remoteAdmin.tabs.peers");
    expect(shown()).not.toContain("Phone");
    await act(async () => button("remoteAdmin.createHubPin").click());
    expect(mocks.invoke).toHaveBeenCalledWith("begin_remote_pairing", { kind: "hub", relay: false });
    expect(shown()).toContain("remoteAdmin.hubPinSteps");
    expect(shown()).toContain("remoteAdmin.hubPin: 654321");
    expect(shown()).not.toContain("remoteAdmin.noHubs");
    await act(async () => button("remoteAdmin.revoke").click());
    expect(document.querySelector('[role="alertdialog"]')?.textContent).toContain("remoteAdmin.confirm.revokeHub");
    await confirm();
    expect(mocks.invoke).toHaveBeenCalledWith("revoke_remote_device", {
      id: "fedcba9876543210fedcba9876543210",
      relay: false,
    });
    expect(shown()).toContain("remoteAdmin.noHubs");
    await openTab(container, "relayAdmin.tabs.devices");
    await act(async () => button("remoteAdmin.revoke").click());
    await confirm();
    expect(mocks.invoke).toHaveBeenCalledWith("revoke_remote_device", {
      id: "0123456789abcdef0123456789abcdef",
      relay: false,
    });
    expect(container.textContent).not.toContain("Phone");
    await act(async () => button("remoteAdmin.stop").click());
    expect(container.textContent).toContain("remoteAdmin.steps.enable");
    expect(container.querySelector<HTMLInputElement>("#remote-port")?.disabled).toBe(false);
    expect(container.textContent).toContain("remoteAdmin.savePort");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("reports an unexpected process exit instead of showing an active session", async () => {
  let statusChecks = 0;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status") {
      statusChecks++;
      if (statusChecks === 1) return { gameId: "game-1", origin: "https://device.tailnet.ts.net", port: 4321 };
      throw new Error("Remote process exited unexpectedly");
    }
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_peers") return [];
    throw new Error(`Unexpected command: ${command}`);
  });

  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.useFakeTimers();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.textContent).toContain("https://device.tailnet.ts.net");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("Remote process exited unexpectedly");
    expect(container.textContent).not.toContain("https://device.tailnet.ts.net");
    expect(container.textContent).toContain("remoteAdmin.stop");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
  }
});

it("keeps the stop control available when the device list fails", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return { gameId: "game-1", origin: "https://device.tailnet.ts.net", port: 4321 };
    if (command === "list_remote_devices") throw new Error("Device list failed");
    if (command === "list_remote_peers") return [];
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.textContent).toContain("remoteAdmin.stop");
    expect(container.textContent).not.toContain("remoteAdmin.noDevices");
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("Device list failed");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("hides an expired pairing PIN", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return { gameId: "game-1", origin: "https://device.tailnet.ts.net", port: 4321 };
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_peers") return [];
    if (command === "begin_remote_pairing") return { pin: "123456", expires_in_seconds: 1 };
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.useFakeTimers();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    const pair = Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === "relayAdmin.addDevice",
    )!;
    await act(async () => pair.click());
    expect(container.textContent).toContain("123456");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.textContent).not.toContain("123456");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
  }
});

it("disables startup and explains unsupported platforms", async () => {
  mocks.invoke.mockRejectedValue("unsupported_platform");
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.useFakeTimers();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remoteAdmin.unsupported");
    expect(container.querySelector<HTMLInputElement>("#remote-port")?.disabled).toBe(true);
    const enable = Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === "remoteAdmin.enable",
    )!;
    expect(enable.disabled).toBe(true);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(3000);
    });
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
  }
});

it("reports when running games cannot be checked", async () => {
  mocks.gamesError = true;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return { gameId: "game-1", origin: "https://device.tailnet.ts.net", port: 4321 };
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_peers") return [];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remoteAdmin.gamesError");
    expect(container.textContent).toContain("remoteAdmin.activeGame: game-1");
    expect(container.textContent).toContain("remoteAdmin.stop");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("allows enabling the service when running game information is unavailable", async () => {
  mocks.gamesError = true;
  mocks.getRemoteSettings.mockResolvedValue({ enabled: false, origin: "https://device.tailnet.ts.net" });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status") return null;
    if (command === "start_remote") return 4321;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    const enable = Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === "remoteAdmin.enable",
    )!;
    expect(enable.disabled).toBe(false);
    await act(async () => enable.click());
    expect(mocks.invoke).toHaveBeenCalledWith("start_remote", {
      gameId: null,
      origin: "https://device.tailnet.ts.net",
    });
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("starts registration without selecting a game", async () => {
  let started = false;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return started ? { gameId: null, origin: "https://device.tailnet.ts.net", port: 4321 } : null;
    if (command === "start_remote") {
      started = true;
      return 4321;
    }
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_peers") return [];
    throw new Error(`Unexpected command: ${command}`);
  });

  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    const input = container.querySelector<HTMLInputElement>("#remote-origin")!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(
        input,
        "https://device.tailnet.ts.net",
      );
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    const start = Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === "remoteAdmin.enable",
    )!;
    await act(async () => start.click());
    expect(mocks.invoke).toHaveBeenCalledWith("start_remote", {
      gameId: null,
      origin: "https://device.tailnet.ts.net",
    });
    expect(container.textContent).toContain("remoteAdmin.pairingOnlyActive");
    expect(container.textContent).toContain("relayAdmin.addDevice");
    expect(container.textContent).not.toContain("remoteAdmin.activeGame");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows stream changes as information without stream controls", async () => {
  let gameId: string | null = null;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return { gameId, origin: "https://device.tailnet.ts.net", port: 4321, streamError: null };
    if (command === "list_remote_devices")
      return [{ id: "0123456789abcdef0123456789abcdef", name: "Phone", kind: "device" }];
    if (command === "list_remote_peers") return [];
    if (command === "list_remote_passkeys") return [];
    throw new Error(`Unexpected command: ${command}`);
  });
  vi.useFakeTimers();
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.querySelector("#remote-game")).toBeNull();
    expect(container.textContent).toContain("remoteAdmin.pairingOnlyActive");
    gameId = "game-1";
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.textContent).toContain("remoteAdmin.activeGame: Game");
    expect(container.textContent).not.toContain("remoteAdmin.start");
    expect(container.textContent).not.toContain("remoteAdmin.stopStream");
    gameId = null;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(container.textContent).toContain("remoteAdmin.pairingOnlyActive");
    expect(container.textContent).toContain("Phone");
    expect(mocks.invoke).not.toHaveBeenCalledWith("stop_remote");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.useRealTimers();
  }
});

it("shows a stream failure while keeping the service controls", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return { gameId: null, origin: "https://device.tailnet.ts.net", port: 4321, streamError: "Window unavailable" };
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_peers") return [];
    throw new Error(`Unexpected command: ${command}`);
  });

  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("Window unavailable");
    expect(container.textContent).toContain("remoteAdmin.stop");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("warns when automatic focus fails while keeping streaming active", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return {
        gameId: "game-1",
        origin: "https://device.tailnet.ts.net",
        port: 4321,
        streamError: null,
        focusFailed: true,
      };
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_peers") return [];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.querySelector('[role="alert"]')?.textContent).toContain("remoteAdmin.focusFailed");
    const stop = Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === "remoteAdmin.stop",
    )!;
    expect(stop.disabled).toBe(false);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("tells that this PC's games are not streamed when the remote runs as a hub only", async () => {
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return {
        gameId: null,
        origin: "https://device.tailnet.ts.net",
        port: 4321,
        streamError: null,
        focusFailed: false,
        hubOnly: true,
      };
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_peers") return [];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.textContent).toContain("remoteAdmin.pairingOnlyActive");
    expect(container.textContent).toContain("remoteAdmin.hubOnly");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("can be set to be only a hub, which needs no GStreamer", async () => {
  let running = false;
  mocks.getRemoteSettings.mockResolvedValue({
    enabled: false,
    origin: "https://device.tailnet.ts.net",
    notifyConnections: true,
    hubOnly: false,
  });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status")
      return running
        ? { gameId: null, origin: "https://device.tailnet.ts.net", port: 4321, hubOnly: true, focusFailed: false }
        : null;
    if (command === "start_remote") running = true;
    if (command === "start_remote" || command === "set_remote_hub_only") return;
    if (command === "get_remote_last_connected") return {};
    if (command.startsWith("list_remote_")) return [];
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    const radios = () => Array.from(container.querySelectorAll('[role="radio"]'));
    expect(radios().map((radio) => radio.getAttribute("aria-checked"))).toEqual(["true", "false"]);
    expect(container.textContent).toContain("GStreamer");
    await act(async () => (radios()[1] as HTMLElement).click());
    expect(mocks.invoke).toHaveBeenCalledWith("set_remote_hub_only", { hubOnly: true });
    expect(radios().map((radio) => radio.getAttribute("aria-checked"))).toEqual(["false", "true"]);
    expect(container.textContent).not.toContain("GStreamer");
    expect(container.textContent).not.toContain("remoteAdmin.foregroundNudge");

    const enable = Array.from(container.querySelectorAll("button")).find(
      (button) => button.textContent === "remoteAdmin.enable",
    )!;
    await act(async () => enable.click());
    // Chosen, so nothing is reported as missing, and it cannot be changed while running.
    expect(container.textContent).toContain("remoteAdmin.modes.hub");
    expect(container.textContent).not.toContain("remoteAdmin.hubOnly");
    expect(radios()).toEqual([]);
    // There are no games here for another hub to list, nor any game audio.
    await openTab(container, "remoteAdmin.tabs.peers");
    expect(container.textContent).toContain("remoteAdmin.noPeers");
    expect(container.textContent).not.toContain("remoteAdmin.createHubPin");
    await openTab(container, "remoteAdmin.tabs.settings");
    expect(container.textContent).toContain("remoteAdmin.notifyConnections");
    expect(container.textContent).not.toContain("remoteAdmin.audioIsolation");
    expect(container.querySelector("#remote-idle-stop")).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("saves how long a stream may go without input", async () => {
  mocks.getRemoteSettings.mockResolvedValue({
    enabled: true,
    origin: "https://device.tailnet.ts.net",
    notifyConnections: true,
    hubOnly: false,
    idleStopMinutes: 60,
  });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status") return { gameId: null, origin: "https://device.tailnet.ts.net", port: 4321 };
    if (command.startsWith("list_remote_")) return [];
    if (command === "get_remote_last_connected") return {};
    if (command === "set_remote_idle_stop_minutes") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    await openTab(container, "remoteAdmin.tabs.settings");
    const select = container.querySelector<HTMLSelectElement>("#remote-idle-stop")!;
    expect(select.value).toBe("60");
    await act(async () => {
      select.value = "30";
      select.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(mocks.invoke).toHaveBeenCalledWith("set_remote_idle_stop_minutes", { minutes: 30 });
    expect(select.value).toBe("30");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows when each device last connected and saves the connection notification setting", async () => {
  const lastSeenAt = Date.UTC(2026, 0, 2, 3, 4) / 1000;
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_remote_status") return { gameId: null, origin: "https://device.tailnet.ts.net", port: 4321 };
    if (command === "list_remote_devices")
      return [{ id: "0123456789abcdef0123456789abcdef", name: "Phone", kind: "device" }];
    if (command === "list_remote_peers") return [];
    if (command === "list_remote_passkeys") return [];
    if (command === "get_remote_last_connected") return { "0123456789abcdef0123456789abcdef": lastSeenAt };
    if (command === "set_remote_connection_notifications") return;
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    const time = new Intl.DateTimeFormat("en", { dateStyle: "medium", timeStyle: "short" }).format(lastSeenAt * 1000);
    expect(container.textContent).toContain(`remoteAdmin.lastSeen ${JSON.stringify({ time })}`);
    // The game audio switch is already on before the tab is opened, so it does not turn on in view.
    const switches = Array.from(container.querySelectorAll('[role="tabpanel"][hidden] [role="switch"]'));
    expect(switches.map((item) => item.getAttribute("aria-checked"))).toEqual(["true", "true"]);
    await openTab(container, "remoteAdmin.tabs.settings");
    const toggle = container.querySelector<HTMLElement>('[role="switch"]')!;
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    await act(async () => toggle.click());
    expect(mocks.invoke).toHaveBeenCalledWith("set_remote_connection_notifications", { enabled: false });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("shows the passkeys before checking the other PCs, which can take seconds", async () => {
  const loaded: string[] = [];
  mocks.invoke.mockImplementation(async (command: string) => {
    loaded.push(command);
    if (command === "get_remote_status")
      return { gameId: null, origin: "https://device.tailnet.ts.net", port: 4321, streamError: null };
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_passkeys") return [{ id: "p", name: "Phone", created_at: 1, last_used_at: null }];
    if (command === "get_remote_last_connected") return {};
    if (command === "list_remote_peers") return new Promise(() => {});
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<RemoteSettings />));
    expect(container.textContent).toContain("remoteAdmin.passkeyName");
    expect(loaded.indexOf("list_remote_passkeys")).toBeGreaterThan(-1);
    expect(loaded.indexOf("list_remote_peers")).toBeGreaterThan(loaded.indexOf("list_remote_passkeys"));
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("adds other PCs with a hub PIN, shows whether they answer, and removes them", async () => {
  let peers: { id: string; name: string; origin: string; status: string }[] = [];
  mocks.invoke.mockImplementation(async (command: string, args?: Record<string, string>) => {
    if (command === "get_remote_status")
      return { gameId: null, origin: "https://device.tailnet.ts.net", port: 4321, streamError: null };
    if (command === "list_remote_devices") return [];
    if (command === "list_remote_passkeys") return [];
    if (command === "get_remote_last_connected") return {};
    if (command === "list_remote_peers") return peers;
    if (command === "add_remote_peer") {
      if (args!.pin !== "123456") throw "peer_rejected";
      peers = [{ id: "0123456789abcdef0123456789abcdef", name: "pc-b", origin: args!.origin, status: "ok" }];
      return peers[0];
    }
    if (command === "remove_remote_peer") {
      peers = [];
      return;
    }
    throw new Error(`Unexpected command: ${command}`);
  });
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const button = (text: string) =>
    Array.from(container.querySelectorAll("button")).find(
      (item) => item.textContent === text && !item.closest("[hidden]"),
    )!;
  const type = async (selector: string, value: string) => {
    const input = container.querySelector<HTMLInputElement>(selector)!;
    await act(async () => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  };
  try {
    await act(async () => root.render(<RemoteSettings />));
    await openTab(container, "remoteAdmin.tabs.peers");
    expect(container.textContent).toContain("remoteAdmin.noPeers");
    await act(async () => button("relayAdmin.addPeer").click());
    expect(button("remoteAdmin.addPeer").disabled).toBe(true);
    await type("#peer-origin", "https://pc-b.tailnet.ts.net");
    await type("#peer-pin", "000000");
    await act(async () => button("remoteAdmin.addPeer").click());
    expect(container.textContent).toContain("remoteAdmin.peerError.peer_rejected");
    // What was entered is still there after looking at another tab.
    await openTab(container, "relayAdmin.tabs.devices");
    await openTab(container, "remoteAdmin.tabs.peers");
    expect(container.querySelector<HTMLInputElement>("#peer-origin")?.value).toBe("https://pc-b.tailnet.ts.net");
    await type("#peer-pin", "123456");
    await act(async () => button("remoteAdmin.addPeer").click());
    expect(mocks.invoke).toHaveBeenCalledWith("add_remote_peer", {
      origin: "https://pc-b.tailnet.ts.net",
      pin: "123456",
      relay: false,
    });
    expect(container.textContent).toContain("pc-b");
    expect(container.textContent).toContain("remoteAdmin.peerStatus.ok");
    expect(container.querySelector("#peer-pin")).toBeNull();
    peers = [{ ...peers[0], status: "peer_protocol_mismatch" }];
    await act(async () => button("remoteAdmin.checkPeers").click());
    expect(container.textContent).toContain("remoteAdmin.peerStatus.peer_protocol_mismatch");
    await act(async () => button("remoteAdmin.revoke").click());
    await confirm();
    expect(mocks.invoke).toHaveBeenCalledWith("remove_remote_peer", {
      id: "0123456789abcdef0123456789abcdef",
      relay: false,
    });
    expect(container.textContent).toContain("remoteAdmin.noPeers");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
