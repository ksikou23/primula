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
    results: {
      games: { found: 8, missing: 0, invalid: 0, failed: 0, unprocessed: 0 },
      brands: { found: 6, missing: 1, invalid: 0, failed: 0, unprocessed: 0 },
      vndb: { found: 2, missing: 1, invalid: 3, failed: 4, unprocessed: 5 },
    },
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
  UPDATE_TARGETS: ["games", "brands", "vndb"],
  startErogamescapeUpdate: vi.fn(),
  recoverErogamescapeUpdateStart: vi.fn(),
  refreshErogamescapeUpdateStatus: vi.fn(),
}));

it("shows the outcome of each target in the same form, leaving out empty counts", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<ExternalInformationUpdate />));
    expect(container.textContent).toContain("erogamescape.updateStatus.failed");
    const rows = Array.from(container.querySelectorAll("li")).map((row) =>
      Array.from(row.children).map((cell) => cell.textContent!.replace("erogamescape.", "")),
    );
    expect(rows).toEqual([
      ["updateTarget.games", 'updateResult.found{"number":8}'],
      ["updateTarget.brands", 'updateResult.found{"number":6}', 'updateResult.missing{"number":1}'],
      [
        "updateTarget.vndb",
        'updateResult.found{"number":2}',
        'updateResult.missing{"number":1}',
        'updateResult.invalid{"number":3}',
        'updateResult.failed{"number":4}',
        'updateResult.unprocessed{"number":5}',
      ],
    ]);
  } finally {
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
    expect(update.textContent).toContain("erogamescape.updateStatus.failed");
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

it("marks finished and failed steps and shows rate-limit waiting during an update", async () => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  state.update.status = "running";
  state.update.vndbWaiting = true;
  state.update.results.brands.unprocessed = 3;
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => root.render(<ErogamescapeUpdateDialog />));
    const dialog = document.querySelector('[role="dialog"]')!;
    const steps = () => Array.from(dialog.querySelectorAll("li"));
    const marks = () =>
      steps().map((step) => step.querySelector("svg")?.getAttribute("aria-label") ?? step.children[0].textContent);
    expect(marks()).toEqual(["erogamescape.updateStep.done", "erogamescape.updateStep.failed", "3"]);
    expect(steps().map((step) => step.children[2].textContent)).toEqual([
      'erogamescape.progress.count{"completed":8,"total":8}',
      'erogamescape.progress.count{"completed":7,"total":10}',
      'erogamescape.progress.count{"completed":2,"total":15}',
    ]);
    expect(steps().map((step) => step.getAttribute("aria-current"))).toEqual([null, null, "step"]);
    expect(dialog.textContent).toContain("erogamescape.vndbWaiting");
    state.update.stage = "games";
    await act(async () => root.render(<ErogamescapeUpdateDialog key="games" />));
    const reopened = document.querySelector('[role="dialog"]')!;
    expect(Array.from(reopened.querySelectorAll("li")).map((step) => step.children[0].textContent)).toEqual([
      "1",
      "2",
      "3",
    ]);
  } finally {
    state.update.status = "failed";
    state.update.vndbWaiting = false;
    state.update.stage = "vndb";
    state.update.results.brands.unprocessed = 0;
    await act(async () => root.unmount());
    container.remove();
  }
});
