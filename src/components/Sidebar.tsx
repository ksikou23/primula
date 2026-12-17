import { useTranslation } from "react-i18next";
import {
  Sidebar as ShadcnSidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarTrigger,
} from "@/components/ui/sidebar";
import { featureRegistry, type FeatureId } from "../features/featureRegistry";

interface SidebarProps {
  activeFeature: FeatureId;
  onFeatureSelect: (feature: FeatureId) => void;
}

export function Sidebar({ activeFeature, onFeatureSelect }: SidebarProps) {
  const { t } = useTranslation();

  const renderMenu = (bottom: boolean) => (
    <SidebarMenu className="gap-1">
      {featureRegistry
        .filter((feature) => feature.bottom === bottom)
        .map((feature) => {
          const Icon = feature.icon;
          const label = t(feature.labelKey);

          return (
            <SidebarMenuItem key={feature.id}>
              <SidebarMenuButton
                isActive={activeFeature === feature.id}
                tooltip={label}
                className="h-10 group-data-[collapsible=icon]:size-10! group-data-[collapsible=icon]:justify-center group-data-[collapsible=icon]:mx-auto"
                aria-current={activeFeature === feature.id ? "page" : undefined}
                onClick={() => onFeatureSelect(feature.id)}
              >
                <Icon />
                <span className="group-data-[collapsible=icon]:hidden">{label}</span>
              </SidebarMenuButton>
            </SidebarMenuItem>
          );
        })}
    </SidebarMenu>
  );

  return (
    <ShadcnSidebar collapsible="icon">
      <SidebarHeader className="px-4 py-3">
        <div className="flex h-12 items-center gap-2 overflow-hidden group-data-[collapsible=icon]:justify-center">
          <img src="/icon.svg" alt="" className="size-8 shrink-0" />
          <span className="truncate font-semibold group-data-[collapsible=icon]:hidden">Primula</span>
        </div>
      </SidebarHeader>

      <SidebarContent>
        <SidebarGroup className="mt-2 p-2">{renderMenu(false)}</SidebarGroup>
      </SidebarContent>

      <SidebarFooter className="p-2">
        {renderMenu(true)}
        <SidebarTrigger
          aria-label={t("navigation.toggleSidebar")}
          title={t("navigation.toggleSidebar")}
          className="w-full justify-center"
        />
      </SidebarFooter>
    </ShadcnSidebar>
  );
}
