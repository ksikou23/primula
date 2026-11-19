import { MainColorSettings } from "./MainColorSettings";
import { SubColorSettings } from "./SubColorSettings";

export function AppearanceSettings() {
  return (
    <div className="space-y-5">
      <MainColorSettings />
      <SubColorSettings />
    </div>
  );
}
