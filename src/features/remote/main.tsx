import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { I18nextProvider } from "react-i18next";
import { RemoteApp } from "./RemoteApp";
import { remoteI18n } from "./remoteI18n";
import "./remote.css";

const root = document.getElementById("root");
if (!root) throw new Error("Remote application root is missing");
createRoot(root).render(
  <StrictMode>
    <I18nextProvider i18n={remoteI18n}>
      <RemoteApp />
    </I18nextProvider>
  </StrictMode>,
);
