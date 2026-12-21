import { BackgroundMuteSettings } from "./BackgroundMuteSettings";
import { SandboxieSettings } from "./SandboxieSettings";
import { ScreenshotSettings } from "./ScreenshotSettings";

export function GameLaunchSettings() {
  return (
    <div className="space-y-4">
      <BackgroundMuteSettings />
      <ScreenshotSettings />
      <SandboxieSettings />
    </div>
  );
}
