import { useId } from "react";
import { Select } from "@base-ui/react/select";
import { Switch } from "@base-ui/react/switch";
import { ChevronDown } from "lucide-react";
import { useTranslation } from "react-i18next";
import { mainLinkSite } from "@/features/games/linkSites";
import { setUiSetting, useSettingsSnapshot } from "@/settings";

const SITE_NAMES = { erogamescape: "ErogameScape", vndb: "VNDB" };

export function ErogamescapeSettings() {
  const { t, i18n } = useTranslation();
  const mainSiteId = useId();
  const { values, saving } = useSettingsSnapshot();
  const mainSite = mainLinkSite(values.mainLinkSite, i18n.resolvedLanguage ?? i18n.language);

  return (
    <section className="space-y-4 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm">
      <h2 className="text-base font-semibold">{t("erogamescape.linkTitle")}</h2>
      <div className="flex items-center justify-between gap-4">
        <label htmlFor="erogamescape-registration" className="text-sm">
          {t("erogamescape.onRegistration")}
        </label>
        <Switch.Root
          id="erogamescape-registration"
          checked={values.erogamescapeOnRegistration}
          disabled={Boolean(saving.erogamescapeOnRegistration)}
          onCheckedChange={(value) => void setUiSetting("erogamescapeOnRegistration", value)}
          className="inline-flex h-5 w-9 shrink-0 items-center rounded-full bg-input p-0.5 outline-none transition-colors focus-visible:ring-3 focus-visible:ring-ring/50 data-checked:bg-primary disabled:opacity-50"
        >
          <Switch.Thumb className="size-4 rounded-full bg-white shadow-sm transition-transform data-checked:translate-x-4" />
        </Switch.Root>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <label htmlFor={mainSiteId} className="text-sm">
            {t("erogamescape.mainSite")}
          </label>
          <p className="text-sm text-muted-foreground">{t("erogamescape.mainSiteDescription")}</p>
        </div>
        <Select.Root
          value={mainSite}
          onValueChange={(value) => {
            if (value) void setUiSetting("mainLinkSite", value);
          }}
        >
          <Select.Trigger
            id={mainSiteId}
            disabled={Boolean(saving.mainLinkSite)}
            className="flex h-10 min-w-48 items-center justify-between gap-2 rounded-md border border-input bg-background px-3 text-sm disabled:opacity-50"
          >
            <Select.Value>{SITE_NAMES[mainSite]}</Select.Value>
            <Select.Icon>
              <ChevronDown aria-hidden="true" className="size-4" />
            </Select.Icon>
          </Select.Trigger>
          <Select.Portal>
            <Select.Positioner sideOffset={4} align="start" alignItemWithTrigger={false} className="z-50">
              <Select.Popup className="min-w-48 rounded-md border border-input bg-popover p-1 text-popover-foreground shadow-md">
                {(["erogamescape", "vndb"] as const).map((site) => (
                  <Select.Item
                    key={site}
                    value={site}
                    className="cursor-default rounded-sm px-2 py-1.5 outline-none data-highlighted:bg-accent"
                  >
                    <Select.ItemText>{SITE_NAMES[site]}</Select.ItemText>
                  </Select.Item>
                ))}
              </Select.Popup>
            </Select.Positioner>
          </Select.Portal>
        </Select.Root>
      </div>
    </section>
  );
}
