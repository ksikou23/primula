// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { expect, it, vi } from "vitest";
import { ErogamescapeSettings } from "../../src/features/settings/general/ErogamescapeSettings";
import { ErogamescapeUpdateDialog } from "../../src/features/settings/general/ErogamescapeUpdateDialog";
import { ExternalInformationUpdate } from "../../src/features/settings/general/ExternalInformationUpdate";
import { startErogamescapeUpdate } from "../../src/features/settings/general/erogamescapeUpdate";

const state = vi.hoisted(() => ({
  update: {
    status: "failed",
    stage: "vndb",
    completed: 2,
    total: 15,
    vndbWaiting: false,
    vndbCountsReady: true,
    vndbFound: 2,
    vndbMissing: 1,
    vndbInvalid: 3,
    vndbFailed: 4,
    vndbUnprocessed: 5,
  },
}));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({
    t: (key: string, values?: object) => `${key}${values ? JSON.stringify(values) : ""}`,
    i18n: { language: "ja" },
  }),
}));
vi.mock("../../src/settings", () => ({
  useSettingsSnapshot: () => ({ values: { erogamescapeOnRegistration: false, mainLinkSite: null }, saving: {} }),
  setUiSetting: vi.fn(),
}));
vi.mock("../../src/features/settings/general/erogamescapeUpdate", () => ({
  useErogamescapeUpdate: () => ({ update: state.update, ready: true, starting: false, pending: 0, startError: false }),
  startErogamescapeUpdate: vi.fn(),
  recoverErogamescapeUpdateStart: vi.fn(),
  refreshErogamescapeUpdateStatus: vi.fn(),
}));

it("shows distinct VNDB outcomes only after the targets have been enumerated", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<ExternalInformationUpdate />));
    expect(container.textContent).toContain("erogamescape.vndbUpdateError");
    expect(container.textContent).toContain(
      'erogamescape.vndbResult{"found":2,"missing":1,"invalid":3,"failed":4,"unprocessed":5}',
    );
    state.update.vndbCountsReady = false;
    await act(async () => root.render(<ExternalInformationUpdate />));
    expect(container.textContent).not.toContain("erogamescape.vndbResult");
  } finally {
    state.update.vndbCountsReady = true;
    await act(async () => root.unmount());
    container.remove();
  }
});

it("places the update action and its status in a separate section from ErogameScape settings", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () =>
      root.render(
        <>
          <ErogamescapeSettings />
          <ExternalInformationUpdate />
        </>,
      ),
    );
    const [settings, update] = container.querySelectorAll("section");
    expect(settings.textContent).toContain("erogamescape.onRegistration");
    expect(settings.textContent).not.toContain("erogamescape.update");
    expect(settings.querySelector('[role="combobox"]')!.textContent).toBe("ErogameScape");
    expect(update.textContent).toContain("externalInformationUpdate.title");
    expect(update.textContent).toContain("erogamescape.vndbUpdateError");
    const button = update.querySelector("button")!;
    expect(button.textContent).toBe("erogamescape.update");
    await act(async () => button.click());
    expect(startErogamescapeUpdate).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    container.remove();
    vi.clearAllMocks();
  }
});

it("shows rate-limit waiting alongside VNDB update progress", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  state.update.status = "running";
  state.update.vndbWaiting = true;
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<ErogamescapeUpdateDialog />));
    const dialog = document.querySelector('[role="dialog"]')!;
    expect(dialog.textContent).toContain('erogamescape.progress.vndb{"completed":2,"total":15}');
    expect(dialog.textContent).toContain("erogamescape.vndbWaiting");
  } finally {
    state.update.status = "failed";
    state.update.vndbWaiting = false;
    await act(async () => root.unmount());
    container.remove();
  }
});
