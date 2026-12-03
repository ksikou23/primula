import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { dismissSettingsNotice, useSettingsNotices } from "@/settings";

export function SettingsNotifications() {
  const { t } = useTranslation();
  const notices = useSettingsNotices();

  if (notices.length === 0) return null;

  return (
    <div className="space-y-2 px-4 pt-4">
      {notices.map((notice) => (
        <div
          key={notice.id}
          role="alert"
          className="flex items-center justify-between gap-4 rounded-lg border border-border bg-card p-3 text-sm"
        >
          <span>{t(notice.message)}</span>
          <Button type="button" variant="outline" size="sm" onClick={() => dismissSettingsNotice(notice.id)}>
            {t("common.close")}
          </Button>
        </div>
      ))}
    </div>
  );
}
