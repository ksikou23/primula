import { useEffect, useState } from "react";
import { Camera } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { screenshotErrorKey, takeScreenshot } from "./screenshots";

const resultShownMs = 4000;

export function TakeScreenshotButton({ gameId, title }: { gameId: string; title: string }) {
  const { t } = useTranslation();
  const [taking, setTaking] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; message: string } | null>(null);

  useEffect(() => {
    if (!result) return;
    const timer = window.setTimeout(() => setResult(null), resultShownMs);
    return () => window.clearTimeout(timer);
  }, [result]);

  async function take() {
    setTaking(true);
    setResult(null);
    try {
      await takeScreenshot(gameId);
      setResult({ ok: true, message: "screenshots.saved" });
    } catch (error) {
      console.error("Failed to take a screenshot:", error);
      setResult({ ok: false, message: screenshotErrorKey(error) });
    } finally {
      setTaking(false);
    }
  }

  return (
    <div className="flex flex-col items-end gap-1">
      <Button
        type="button"
        variant="outline"
        size="sm"
        disabled={taking}
        onClick={() => void take()}
        aria-label={t("screenshots.takeFor", { title })}
      >
        <Camera aria-hidden="true" />
        {t("screenshots.take")}
      </Button>
      {result && (
        <p
          role={result.ok ? "status" : "alert"}
          className={result.ok ? "text-xs text-muted-foreground" : "max-w-56 text-right text-xs text-destructive"}
        >
          {t(result.message)}
        </p>
      )}
    </div>
  );
}
