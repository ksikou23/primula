import { BackgroundMuteSettings } from "./BackgroundMuteSettings";
import { SandboxieSettings } from "./SandboxieSettings";

export function GameLaunchSettings() {
  return (
    <div className="space-y-4">
      <BackgroundMuteSettings />
      <SandboxieSettings />
    </div>
  );
}
