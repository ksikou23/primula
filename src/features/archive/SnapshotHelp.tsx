import { useRef, type ReactNode } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { ArrowLeft, ArrowRight, Camera, CircleHelp, Gamepad2, HardDrive, LogOut, Monitor, Save } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";

/** A button that opens how snapshots and the archive work, told in figures. */
export function SnapshotHelp() {
  const { t } = useTranslation();
  const popup = useRef<HTMLDivElement>(null);
  return (
    <Dialog.Root>
      <Dialog.Trigger render={<Button type="button" variant="outline" size="sm" />}>
        <CircleHelp aria-hidden="true" />
        {t("archive.help.open")}
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-50 bg-black/10 supports-backdrop-filter:backdrop-blur-xs" />
        {/* Focusing the button at the end would scroll a low window down to it. */}
        <Dialog.Popup
          ref={popup}
          initialFocus={popup}
          className="fixed top-1/2 left-1/2 z-50 flex max-h-[calc(100%-2rem)] w-[calc(100%-2rem)] max-w-3xl -translate-x-1/2 -translate-y-1/2 flex-col gap-4 overflow-y-auto rounded-lg border border-border bg-popover p-4 text-popover-foreground shadow-lg outline-none"
        >
          <Dialog.Title className="text-lg font-semibold">{t("archive.help.title")}</Dialog.Title>
          <div className="grid gap-4 sm:grid-cols-2">
            <div className="sm:col-span-2">
              <Topic name="box">
                <BoxFigure />
              </Topic>
            </div>
            <Topic name="save">
              <SaveFigure />
            </Topic>
            <Topic name="switch">
              <SwitchFigure />
            </Topic>
            <Topic name="keep">
              <KeepFigure />
            </Topic>
            <Topic name="move">
              <MoveFigure />
            </Topic>
          </div>
          <div className="flex justify-end">
            <Dialog.Close render={<Button type="button" variant="outline" />}>{t("common.close")}</Dialog.Close>
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function Topic({ name, children }: { name: "box" | "save" | "switch" | "keep" | "move"; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <section className="space-y-2 rounded-md border border-border p-3">
      <h3 className="text-sm font-semibold">{t(`archive.help.${name}.title`)}</h3>
      {/* The text below tells what the figure shows. */}
      <div aria-hidden="true" className="flex h-32 items-center justify-center rounded bg-muted/50">
        {children}
      </div>
      <p className="text-sm text-muted-foreground">{t(`archive.help.${name}.description`)}</p>
    </section>
  );
}

function Step({ icon: Icon, label }: { icon: LucideIcon; label: string }) {
  return (
    <div className="flex w-18 flex-col items-center gap-1 text-center text-xs">
      <Icon className="size-8 text-primary" strokeWidth={1.5} />
      {label}
    </div>
  );
}

function BoxFigure() {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-4 rounded-md border border-border px-4 py-2">
      <Step icon={Monitor} label={t("archive.help.box.pc")} />
      <div className="space-y-1 rounded-md border-2 border-dashed border-primary px-3 py-1.5">
        <p className="text-center text-xs font-semibold">{t("archive.help.box.box")}</p>
        <div className="flex items-center">
          <Step icon={Gamepad2} label={t("archive.help.box.game")} />
          <Step icon={Save} label={t("archive.help.box.saves")} />
        </div>
      </div>
    </div>
  );
}

function SaveFigure() {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-1">
      <Step icon={Gamepad2} label={t("archive.help.save.play")} />
      <ArrowRight className="size-4 text-muted-foreground" />
      <Step icon={LogOut} label={t("archive.help.save.exit")} />
      <ArrowRight className="size-4 text-muted-foreground" />
      <Step icon={Camera} label={t("archive.help.save.saved")} />
    </div>
  );
}

function MoveFigure() {
  const { t } = useTranslation();
  return (
    <div className="flex items-center gap-1">
      <Step icon={Monitor} label={t("archive.help.move.thisPc")} />
      <div className="flex shrink-0 flex-col items-center text-xs whitespace-nowrap text-muted-foreground">
        {t("archive.help.move.archive")}
        <ArrowRight className="size-4" />
        <ArrowLeft className="size-4" />
        {t("archive.help.move.retrieve")}
      </div>
      <Step icon={HardDrive} label={t("archive.help.move.folder")} />
      <div className="flex shrink-0 flex-col items-center text-xs whitespace-nowrap text-muted-foreground">
        {t("archive.help.move.retrieve")}
        <ArrowRight className="size-4" />
      </div>
      <Step icon={Monitor} label={t("archive.help.move.otherPc")} />
    </div>
  );
}

function SwitchFigure() {
  const { t } = useTranslation();
  return (
    <Graph>
      <path d="M40 48H220M130 48L175 92" />
      <Dot x={40} y={48} />
      <Dot x={130} y={48} />
      <Dot x={220} y={48} />
      <Dot x={175} y={92} current />
      <Name x={40} y={32} text={t("games.boxSnapshots.firstVersion")} />
      <Name x={220} y={32} text={t("archive.help.switch.before")} />
      <Name x={188} y={96} text={t("archive.help.switch.after")} start />
    </Graph>
  );
}

function KeepFigure() {
  const { t } = useTranslation();
  return (
    <Graph>
      <path d="M25 40H255M140 40L185 78H225" />
      <Dot x={25} y={40} />
      <Dot x={63} y={40} old />
      <Dot x={101} y={40} old />
      <Dot x={140} y={40} />
      <Dot x={198} y={40} />
      <Dot x={255} y={40} />
      <Dot x={185} y={78} old />
      <Dot x={225} y={78} current />
      <Name x={19} y={24} text={t("games.boxSnapshots.firstVersion")} start />
      <Name x={198} y={24} text={t("archive.help.keep.named")} />
      <Dot x={25} y={112} />
      <Name x={37} y={116} text={t("archive.help.keep.kept")} start />
      <Dot x={101} y={112} old />
      <Name x={113} y={116} text={t("archive.help.keep.deleted")} start />
    </Graph>
  );
}

function Graph({ children }: { children: ReactNode }) {
  return (
    <svg viewBox="0 0 280 128" className="h-32 stroke-muted-foreground" strokeWidth={1.5} fill="none">
      {children}
    </svg>
  );
}

/** A version: filled when the box is at it, dashed when it is an old one that may be deleted. */
function Dot({ x, y, current, old }: { x: number; y: number; current?: boolean; old?: boolean }) {
  return (
    <circle
      cx={x}
      cy={y}
      r={6}
      strokeDasharray={old ? "2.5 2" : undefined}
      className={current ? "fill-primary stroke-primary" : old ? "fill-popover" : "fill-popover stroke-foreground"}
    />
  );
}

function Name({ x, y, text, start }: { x: number; y: number; text: string; start?: boolean }) {
  return (
    <text x={x} y={y} textAnchor={start ? "start" : "middle"} className="fill-foreground text-xs" stroke="none">
      {text}
    </text>
  );
}
