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
  hiddenSettingsLoadFailed: boolean;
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
  hiddenSettingsLoadFailed,
  onRegister,
  onToggleHidden,
}: WindowListItemProps) {
  const { t } = useTranslation();
  const [failedIconUrl, setFailedIconUrl] = useState<string | null>(null);

  return (
    <li
      className={cn(
        "flex items-start justify-between gap-4 rounded-lg border border-border p-4 text-card-foreground",
        isHidden ? "bg-muted/50" : "bg-card"
      )}
    >
      {iconUrl && iconUrl !== failedIconUrl ? (
        <img
          src={iconUrl}
          alt=""
          className="size-8 shrink-0"
          onError={() => {
            console.error("Failed to display executable icon:", exePath);
            setFailedIconUrl(iconUrl);
          }}
        />
      ) : (
        <AppWindow aria-hidden="true" className="size-8 shrink-0 text-muted-foreground" />
      )}
      <div className="min-w-0 flex-1">
        <p
          title={title}
          className={cn(
            "truncate text-lg font-semibold",
            isHidden && "text-muted-foreground"
          )}
        >
          {title}
        </p>
        <p
          title={exePath ?? undefined}
          className="break-all text-sm text-muted-foreground"
        >
          {exeName ?? t("home.exeNameUnavailable")}
        </p>
      </div>
      <div className="flex shrink-0 flex-col items-end gap-1">
        <Button
          size="sm"
          disabled={registrationDisabled}
          onClick={onRegister}
          aria-label={t("home.registerWindow", { title })}
        >
          <Plus aria-hidden="true" />
          {t("home.registerGame")}
        </Button>
        <Button
          variant="outline"
          size="sm"
          disabled={hiddenSettingsLoadFailed || !exeName?.trim()}
          onClick={onToggleHidden}
          aria-label={t(
            isHidden ? "home.showExecutable" : "home.hideExecutable",
            { exeName: exeName ?? t("home.exeNameUnavailable") }
          )}
          className="shrink-0"
        >
          {isHidden ? (
            <Eye aria-hidden="true" />
          ) : (
            <EyeOff aria-hidden="true" />
          )}
          {t(isHidden ? "home.show" : "home.hide")}
        </Button>
        {isHidden && (
          <p className="max-w-40 break-words text-right text-xs text-muted-foreground">
            {t("home.hiddenStatus")}
          </p>
        )}
      </div>
    </li>
  );
}
