// @vitest-environment jsdom
import { act } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { SidebarProvider } from "@/components/ui/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Sidebar } from "../../src/components/Sidebar";

vi.mock("react-i18next", () => ({
  initReactI18next: { type: "3rdParty", init() {} },
  useTranslation: () => ({ t: (key: string) => key }),
}));

beforeEach(() => {
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
});
afterEach(() => vi.unstubAllGlobals());

it("shows the remote, the Linux hub and the settings at the bottom of the menu", async () => {
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const onFeatureSelect = vi.fn();
  const items = (slot: string) => [
    ...container.querySelectorAll<HTMLButtonElement>(`[data-slot="${slot}"] [data-slot="sidebar-menu-button"]`),
  ];
  try {
    await act(async () =>
      root.render(
        <TooltipProvider>
          <SidebarProvider>
            <Sidebar activeFeature="relay" onFeatureSelect={onFeatureSelect} />
          </SidebarProvider>
        </TooltipProvider>,
      ),
    );

    expect(items("sidebar-content").map((item) => item.textContent)).toEqual([
      "navigation.home",
      "navigation.games",
      "navigation.brands",
      "navigation.review",
      "navigation.screenshots",
      "navigation.archive",
    ]);
    const bottom = items("sidebar-footer");
    expect(bottom.map((item) => item.textContent)).toEqual([
      "remoteAdmin.title",
      "relayAdmin.title",
      "navigation.settings",
    ]);
    expect(bottom.map((item) => item.getAttribute("aria-current"))).toEqual([null, "page", null]);

    await act(async () => bottom[0].click());
    expect(onFeatureSelect).toHaveBeenCalledWith("remote");
  } finally {
    await act(async () => root.unmount());
    container.remove();
  }
});
