import { ArrowRight, Monitor, Server, Smartphone, type LucideIcon } from "lucide-react";
import { useTranslation } from "react-i18next";

const diagrams = {
  ownHub: { hub: "remoteAdmin.diagram.thisPc", game: "remoteAdmin.diagram.otherPc", marked: "hub" },
  otherHub: { hub: "remoteAdmin.diagram.hub", game: "remoteAdmin.diagram.thisPc", marked: "game" },
  relay: { hub: "relayAdmin.title", game: "relayAdmin.gamePcs", marked: "hub" },
} as const;

/**
 * How a device, the hub whose address it opens, and the PC that runs the game work together, with
 * the one that is being set up marked: this PC, or the relay.
 */
export function HubDiagram({ kind }: { kind: keyof typeof diagrams }) {
  const { t } = useTranslation();
  const { hub, game, marked } = diagrams[kind];

  function node(Icon: LucideIcon, title: string, role: string, highlighted: boolean) {
    return (
      <div
        className={`flex w-36 shrink-0 flex-col items-center gap-0.5 rounded-md border px-2 py-2 text-center ${highlighted ? "border-primary bg-primary/15" : "bg-background/40"}`}
      >
        <Icon aria-hidden="true" className={`size-5 ${highlighted ? "text-primary" : "text-muted-foreground"}`} />
        <span className="font-medium">{title}</span>
        <span className="text-xs text-muted-foreground">{role}</span>
      </div>
    );
  }

  function arrow(label: string) {
    return (
      <div className="flex min-w-0 flex-1 flex-col items-center justify-center px-1 text-center text-xs text-muted-foreground">
        <span>{label}</span>
        <span className="flex w-full items-center">
          <span className="h-px flex-1 bg-foreground/40" />
          <ArrowRight aria-hidden="true" className="-ml-2 size-4 shrink-0" />
        </span>
      </div>
    );
  }

  return (
    <div className="overflow-x-auto rounded-md border p-4">
      <div className="min-w-[34rem]">
        <div className="flex items-stretch">
          {node(Smartphone, t("remoteAdmin.diagram.device"), t("remoteAdmin.diagram.deviceRole"), false)}
          {arrow(t("remoteAdmin.diagram.open"))}
          {node(Server, t(hub), t("remoteAdmin.diagram.hubRole"), marked === "hub")}
          {arrow(t("remoteAdmin.diagram.launch"))}
          {node(Monitor, t(game), t("remoteAdmin.diagram.gameRole"), marked === "game")}
        </div>
        {/* From the middle of the PC with the game back to the middle of the device. */}
        <div className="mx-[4.5rem] h-3 rounded-b-md border-x border-b border-primary" />
        <p className="pt-1 text-center text-xs">{t("remoteAdmin.diagram.direct")}</p>
      </div>
    </div>
  );
}
