import { useState } from "react";
import { AppWindow, Eye, EyeOff, Plus } from "lucide-react";
import { useTranslation } from "react-i18next";
import { cn } from "cn";
import { Button } from "@/components/ui/button";

type WindowListItemProps = {
  title: string;
  exeName: string | null;
  exePath: string | null;
  iconUrl: string | null;
  isHidden: boolean;
  registrationDisabled: boolean;
  hiddenSettingsDisabled: boolean;
  onRegister: () => void;
  onToggleHidden: () => void;
};

export function WindowListItem({
  title,
  exeName,
  exePath,
  iconUrl,
  isHidden,
  registrationDisabled,
  hiddenSettingsDisabled,
  onRegister,
  onToggleHidden,
}: WindowListItemProps) {
  const { t } = useTranslation();
  const [failedIconUrl, setFailedIconUrl] = useState<string | null>(null);

  return (
    <li className={cn("flex items-center gap-3 px-3 py-2", isHidden && "text-muted-foreground")}>
      {iconUrl && iconUrl !== failedIconUrl ? (
        <img
          src={iconUrl}
          alt=""
          className="size-6 shrink-0"
          onError={() => {
            console.error("Failed to display executable icon:", exePath);
            setFailedIconUrl(iconUrl);
          }}
        />
      ) : (
        <AppWindow aria-hidden="true" className="size-6 shrink-0 text-muted-foreground" />
      )}
      <div className="min-w-0 flex-1">
        <p title={title} className="truncate text-sm font-medium">
          {title}
        </p>
        <p title={exePath ?? undefined} className="truncate text-xs text-muted-foreground">
          {exeName ?? t("home.exeNameUnavailable")}
        </p>
      </div>
      <Button
        variant="outline"
        size="sm"
        disabled={registrationDisabled}
        onClick={onRegister}
        aria-label={t("home.registerWindow", { title })}
      >
        <Plus aria-hidden="true" />
        {t("home.registerGame")}
      </Button>
      <Button
        variant="ghost"
        size="sm"
        className="min-w-20 justify-start"
        disabled={hiddenSettingsDisabled || !exeName?.trim()}
        onClick={onToggleHidden}
        aria-label={t(isHidden ? "home.showExecutable" : "home.hideExecutable", {
          exeName: exeName ?? t("home.exeNameUnavailable"),
        })}
      >
        {isHidden ? <Eye aria-hidden="true" /> : <EyeOff aria-hidden="true" />}
        {t(isHidden ? "home.show" : "home.hide")}
      </Button>
    </li>
  );
}
