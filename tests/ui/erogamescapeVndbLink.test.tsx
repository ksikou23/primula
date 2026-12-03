// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "../../src/components/ui/tooltip";
import { ErogamescapeLinkDialog } from "../../src/features/games/ErogamescapeLinkDialog";

const mocks = vi.hoisted(() => ({ invoke: vi.fn(), notice: vi.fn(), waiting: false }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("../../src/features/games/useGameTitlesChanged", () => ({
  useGameTitlesChanged: () => ({ initialized: true, revision: 0 }),
}));
vi.mock("../../src/features/settings/general/erogamescapeUpdate", () => ({
  trackErogamescapeOperation: (action: () => Promise<unknown>) => action(),
  reportVndbLinkNotice: mocks.notice,
  useErogamescapeUpdate: () => ({ update: { status: "idle", vndbWaiting: mocks.waiting } }),
}));

afterEach(() => {
  mocks.invoke.mockReset();
  mocks.notice.mockReset();
  mocks.waiting = false;
  vi.unstubAllGlobals();
});

it("shows VNDB throttling while keeping the link dialog non-cancellable", async () => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  let resolveLink!: (value: string) => void;
  const pendingLink = new Promise<string>((resolve) => {
    resolveLink = resolve;
  });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_erogamescape_link")
      return {
        searchTitle: "Example",
        linkedTitle: null,
        linkedId: null,
        linkedBrand: null,
        linkedReleaseDate: null,
        linkedModel: null,
        linkedErogame: null,
      };
    if (command === "search_erogamescape")
      return [{ id: 5, title: "Example", brand: "", releaseDate: "", label: null }];
    if (command === "link_erogamescape") return pendingLink;
    throw new Error(`Unexpected command: ${command}`);
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const onClose = vi.fn();
  const render = () =>
    root.render(
      <TooltipProvider>
        <ErogamescapeLinkDialog gameId="game" onClose={onClose} />
      </TooltipProvider>,
    );
  try {
    await act(async () => render());
    const result = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) =>
      button.textContent?.includes("Example"),
    )!;
    await act(async () => {
      result.click();
    });
    mocks.waiting = true;
    await act(async () => render());
    expect(document.body.textContent).toContain("erogamescape.vndbWaiting");
    const close = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent === "common.close",
    )!;
    expect(close.disabled).toBe(true);
    await act(async () => {
      close.click();
    });
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => {
      resolveLink("success");
      await pendingLink;
    });
    expect(onClose).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("closes a successful ErogameScape link and reports the separate VNDB failure", async () => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_erogamescape_link")
      return {
        searchTitle: "Example",
        linkedTitle: null,
        linkedId: null,
        linkedBrand: null,
        linkedReleaseDate: null,
        linkedModel: null,
        linkedErogame: null,
      };
    if (command === "search_erogamescape")
      return [{ id: 5, title: "Example", brand: "", releaseDate: "", label: null }];
    if (command === "link_erogamescape") return "failed";
    throw new Error(`Unexpected command: ${command}`);
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const onClose = vi.fn();
  const onChanged = vi.fn();
  try {
    await act(async () => {
      root.render(
        <TooltipProvider>
          <ErogamescapeLinkDialog gameId="game" onClose={onClose} onChanged={onChanged} />
        </TooltipProvider>,
      );
    });
    const result = Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((button) =>
      button.textContent?.includes("Example"),
    );
    expect(result).toBeDefined();
    await act(async () => {
      result!.click();
    });
    expect(mocks.invoke).toHaveBeenCalledWith("link_erogamescape", { gameId: "game", id: 5 });
    expect(mocks.notice).toHaveBeenCalledWith("failed");
    expect(onChanged).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
