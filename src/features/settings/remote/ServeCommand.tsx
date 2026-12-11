import { useTranslation } from "react-i18next";
import { CopyableCommand } from "./CopyableCommand";

function serveHttpsPort(origin: string): number | null {
  if (!origin) return 443;
  try {
    const url = new URL(origin);
    if (
      url.protocol !== "https:" ||
      !url.hostname.endsWith(".ts.net") ||
      url.hostname === ".ts.net" ||
      url.username ||
      url.password ||
      url.pathname !== "/" ||
      url.search ||
      url.hash ||
      url.port === "0"
    )
      return null;
    return url.port ? Number(url.port) : 443;
  } catch {
    return null;
  }
}

/** The command that makes Tailscale Serve forward the HTTPS address to the remote's port. */
export function ServeCommand({ origin, port }: { origin: string; port: number }) {
  const { t } = useTranslation();
  const httpsPort = serveHttpsPort(origin);
  if (httpsPort === null) {
    return (
      <p role="alert" className="text-destructive">
        {t("remoteAdmin.serveCommandUnavailable")}
      </p>
    );
  }
  const command = `tailscale serve --bg --https=${httpsPort} http://127.0.0.1:${port}`;
  return (
    <>
      <p className="text-muted-foreground">{t("remoteAdmin.serveCommandDescription")}</p>
      {/* A command that has changed has not been copied yet. */}
      <CopyableCommand key={command} command={command} />
      <p className="text-muted-foreground">{t("remoteAdmin.serve")}</p>
    </>
  );
}
