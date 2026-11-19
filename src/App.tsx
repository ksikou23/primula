import { useState } from "react";
import {
  SidebarInset,
  SidebarProvider,
} from "@/components/ui/sidebar";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Sidebar } from "./components/Sidebar";
import { featureRegistry, type FeatureId } from "./features/featureRegistry";
import "./App.css";

function App() {
  const [activeFeature, setActiveFeature] = useState<FeatureId>("greeting");

  return (
    <TooltipProvider>
      <SidebarProvider>
        <Sidebar
          activeFeature={activeFeature}
          onFeatureSelect={setActiveFeature}
        />

        <SidebarInset className="main-content">
          {featureRegistry.map((feature) => {
            const FeatureComponent = feature.component;

            return activeFeature === feature.id ? (
              <FeatureComponent key={feature.id} />
            ) : null;
          })}
        </SidebarInset>
      </SidebarProvider>
    </TooltipProvider>
  );
}

export default App;
