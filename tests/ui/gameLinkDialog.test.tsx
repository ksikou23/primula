// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, expect, it, vi } from "vitest";
import { TooltipProvider } from "../../src/components/ui/tooltip";
import { GameLinkDialog } from "../../src/features/games/GameLinkDialog";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  notice: vi.fn(),
  waiting: false,
  language: "ja",
  mainLinkSite: null as "erogamescape" | "vndb" | null,
}));
vi.mock("../../src/settings", () => ({
  useSettingsSnapshot: () => ({ values: { mainLinkSite: mocks.mainLinkSite } }),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));
vi.mock("react-i18next", () => ({
  useTranslation: () => ({ t: (key: string) => key, i18n: { language: mocks.language } }),
}));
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
  mocks.language = "ja";
  mocks.mainLinkSite = null;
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
        <GameLinkDialog gameId="game" onClose={onClose} />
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
          <GameLinkDialog gameId="game" onClose={onClose} onChanged={onChanged} />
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

it("starts on VNDB outside Japanese and switches to ErogameScape", async () => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  mocks.language = "en";
  mocks.invoke.mockImplementation(async (command: string) => {
    if (command === "get_vndb_link") return { searchTitle: "Window", linked: null };
    if (command === "search_vndb")
      return [
        {
          id: "v1",
          title: "Taitoru",
          originalTitle: "タイトル",
          englishTitle: null,
          brand: "Brand",
          originalBrand: "ブランド",
          releaseDate: "2025-10",
        },
      ];
    if (command === "link_vndb") return null;
    if (command === "get_erogamescape_link") return { searchTitle: "Window", linkedId: null };
    if (command === "search_erogamescape")
      return [{ id: 5, title: "Japanese", brand: "", releaseDate: "", label: null }];
    throw new Error(`Unexpected command: ${command}`);
  });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  const onClose = vi.fn();
  const button = (text: string) =>
    Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find((item) => item.textContent?.includes(text));
  try {
    await act(async () => {
      root.render(
        <TooltipProvider>
          <GameLinkDialog gameId="game" onClose={onClose} />
        </TooltipProvider>,
      );
    });
    expect(mocks.invoke).toHaveBeenCalledWith("search_vndb", { query: "Window", gameId: "game" });
    expect(button("Taitoru")!.textContent).toContain("Brand");
    expect(button("Taitoru")!.textContent).toContain("タイトル");
    await act(async () => button("ErogameScape")!.click());
    expect(button("Taitoru")).toBeUndefined();
    expect(button("Japanese")).toBeDefined();
    await act(async () => button("VNDB")!.click());
    expect(button("Japanese")).toBeUndefined();
    await act(async () => button("Taitoru")!.click());
    expect(mocks.invoke).toHaveBeenCalledWith("link_vndb", { gameId: "game", id: "v1" });
    expect(mocks.notice).not.toHaveBeenCalled();
    expect(onClose).toHaveBeenCalledOnce();
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it.each([
  ["ja", "vndb", "get_vndb_link"],
  ["en", "erogamescape", "get_erogamescape_link"],
] as const)("starts on the chosen main site in %s", async (language, mainLinkSite, command) => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  mocks.language = language;
  mocks.mainLinkSite = mainLinkSite;
  mocks.invoke.mockResolvedValue({ searchTitle: "", linked: null, linkedId: null });
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => {
      root.render(
        <TooltipProvider>
          <GameLinkDialog gameId="game" onClose={vi.fn()} />
        </TooltipProvider>,
      );
    });
    expect(mocks.invoke.mock.calls.map(([name]) => name)).toEqual([command]);
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});

it("explains a browser check that stops the ErogameScape search", async () => {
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
    if (command === "search_erogamescape") throw "erogamescape_challenge";
    throw new Error(`Unexpected command: ${command}`);
  });
  const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
  const container = document.createElement("div");
  document.body.appendChild(container);
  const root = createRoot(container);
  try {
    await act(async () => {
      root.render(
        <TooltipProvider>
          <GameLinkDialog gameId="game" onClose={vi.fn()} />
        </TooltipProvider>,
      );
    });
    expect(document.body.textContent).toContain("erogamescape.challengeError");
    expect(document.body.textContent).not.toContain("erogamescape.operationError");
  } finally {
    consoleError.mockRestore();
    await act(async () => root.unmount());
    container.remove();
  }
});
