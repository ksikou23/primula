import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { I18nextProvider } from "react-i18next";
import { RemoteApp } from "./RemoteApp";
import { hideWhileLaunchStretched } from "./launchStretch";
import { launchRequest } from "./launchRequest";
import { remoteI18n } from "./remoteI18n";
import "./remote.css";

const url = new URL(window.location.href);
const launch = launchRequest(url);
// The ticket is used once, so it is not left in the address or the history.
if (launch) window.history.replaceState(null, "", url.pathname);

const root = document.getElementById("root");
if (!root) throw new Error("Remote application root is missing");
hideWhileLaunchStretched(root);
createRoot(root).render(
  <StrictMode>
    <I18nextProvider i18n={remoteI18n}>
      <RemoteApp launch={launch} />
    </I18nextProvider>
  </StrictMode>,
);
