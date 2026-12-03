// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { AppInformation } from "../../src/features/settings/general/AppInformation";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), openUrl: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: mocks.openUrl }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));

function buttonByText(text: string) {
  return [...document.querySelectorAll("button")].find((button) => button.textContent?.trim() === text)!;
}

it("shows third-party notices, retries failed loads, and opens the source code", async () => {
  const fetchMock = vi
    .fn()
    .mockResolvedValueOnce(new Response("<!doctype html>", { headers: { "content-type": "text/html" } }))
    .mockResolvedValueOnce(new Response("notice text", { headers: { "content-type": "text/plain" } }));
  vi.stubGlobal("fetch", fetchMock);
  vi.spyOn(console, "error").mockImplementation(() => {});
  mocks.openUrl.mockResolvedValueOnce(undefined);
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<AppInformation />));
    expect(container.textContent).toContain("Copyright (C) 2026 ksikou23");
    await act(async () => {
      buttonByText("settings.general.license.viewThirdParty").click();
    });
    expect(fetchMock).toHaveBeenCalledWith("/third-party-notices.txt");
    expect(document.querySelector('[role="alert"]')?.textContent).toBe("settings.general.license.loadError");
    await act(async () => {
      buttonByText("audio.retry").click();
    });
    expect(document.querySelector("pre")?.textContent).toBe("notice text");
    expect(document.querySelector('[role="alert"]')).toBeNull();
    await act(async () => {
      buttonByText("common.close").click();
    });
    expect(document.querySelector("pre")).toBeNull();
    await act(async () => {
      buttonByText("settings.general.license.sourceCode").click();
    });
    expect(mocks.openUrl).toHaveBeenCalledWith("https://github.com/ksikou23/primula");
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    mocks.openUrl.mockReset();
  }
});

it("opens the settings folder and allows retrying after an error", async () => {
  let reject!: (error: Error) => void;
  mocks.invoke.mockReturnValueOnce(
    new Promise((_, fail) => {
      reject = fail;
    }),
  );
  mocks.invoke.mockResolvedValueOnce(undefined);
  vi.spyOn(console, "error").mockImplementation(() => {});
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<AppInformation />));
    const button = container.querySelector("button")!;
    await act(async () => {
      button.click();
    });
    expect(mocks.invoke).toHaveBeenCalledWith("open_settings_folder");
    expect(button.disabled).toBe(true);
    await act(async () => {
      reject(new Error("open failed"));
    });
    expect(container.querySelector('[role="alert"]')?.textContent).toBe("settings.general.openSettingsFolderError");
    expect(button.disabled).toBe(false);
    await act(async () => {
      button.click();
    });
    expect(mocks.invoke).toHaveBeenCalledTimes(2);
    expect(container.querySelector('[role="alert"]')).toBeNull();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.restoreAllMocks();
    mocks.invoke.mockReset();
  }
});
