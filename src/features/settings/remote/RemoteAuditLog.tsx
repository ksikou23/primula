import { useEffect, useId, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronRight, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useGameData } from "@/gameData";

/** An entry of the remote audit log. `occurredAt` is Unix time in seconds. */
export type RemoteEvent = {
  id: number;
  occurredAt: number;
  severity: "info" | "warning";
  kind: string;
  deviceId: string | null;
  deviceName: string | null;
  source: string;
  detail: Record<string, unknown> | null;
  count: number;
};

const kinds = new Set([
  "pin_issued",
  "paired",
  "pair_failed",
  "revoked",
  "connected",
  "invalid_credential",
  "outside_tailnet",
  "node_mismatch",
  "node_lookup_failed",
  "unlock_changed",
  "background_lock_changed",
  "passkey_registration_opened",
  "passkey_registered",
  "passkey_registration_failed",
  "passkey_deleted",
  "unlocked",
  "unlock_failed",
  "stream_connected",
  "stream_ended",
  "operation",
  "peer_added",
  "peer_removed",
  "admin_command",
]);
const actions = new Set([
  "launch",
  "terminate_game",
  "prepare_stream",
  "start_stream",
  "stop_stream",
  "terminate",
  "close_game",
  "set_game_isolation",
  "continue_sandboxie_reminder",
  "take_control",
]);
/** The commands a PC that manages a relay sends it that change the relay. */
const adminActions = new Set([
  "begin",
  "revoke",
  "set_unlock",
  "set_background_lock",
  "accept_passkey",
  "delete_passkey",
  "add_peer",
  "remove_peer",
]);
const pairFailures = new Set(["not_active", "expired", "too_many_attempts", "incorrect_pin", "invalid_name"]);
const passkeyFailures = new Set([
  "challenge_expired",
  "unknown_passkey",
  "invalid_signature",
  "user_not_verified",
  "already_registered",
  "unsupported_algorithm",
]);
const unlockMethods = new Set(["none", "passkey"]);
const streamEndReasons = new Set(["window_closed", "stopped", "failed", "switched"]);
const sources = new Set(["pc", "local", "webrtc", "unknown"]);

/** How many events are shown before and after a warning. */
const CONTEXT_EVENTS = 5;

/** Events newest first, and whether older ones remain. */
type Page = { events: RemoteEvent[]; more: boolean };
type Day = { key: string; occurredAt: number; events: RemoteEvent[] };

function dayKey(event: RemoteEvent): string {
  const date = new Date(event.occurredAt * 1000);
  return `${date.getFullYear()}-${date.getMonth() + 1}-${date.getDate()}`;
}

/** Groups events by their local date, keeping their order. */
function byDay(events: RemoteEvent[]): Day[] {
  const days: Day[] = [];
  for (const event of events) {
    const key = dayKey(event);
    const last = days[days.length - 1];
    if (last?.key === key) last.events.push(event);
    else days.push({ key, occurredAt: event.occurredAt, events: [event] });
  }
  return days;
}

function text(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

/**
 * The audit log of this PC's remote, or, with `relay`, of the relay this PC manages, which has a tab
 * of its own and so needs no card and no limit on its height.
 */
export function RemoteAuditLog({ relay }: { relay: boolean }) {
  const { t, i18n } = useTranslation();
  const warningsOnlyId = useId();
  const games = useGameData().data?.gamesById;
  const [warningsOnly, setWarningsOnly] = useState(false);
  const [page, setPage] = useState<Page | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState(false);
  // The events around the warnings opened in the filtered list, by the warning's ID.
  const [contexts, setContexts] = useState<Record<number, RemoteEvent[] | "loading" | "error">>({});
  // Only the latest request is shown, so switching the filter drops pages still loading.
  const request = useRef(0);
  const locale = i18n.resolvedLanguage ?? i18n.language;
  const dateFormat = new Intl.DateTimeFormat(locale, { dateStyle: "full" });
  const timeFormat = new Intl.DateTimeFormat(locale, { timeStyle: "medium" });
  const dateTimeFormat = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "medium" });

  /** Loads the newest events, or the next older page when `beforeId` is given. */
  async function load(warnings: boolean, beforeId?: number) {
    const current = ++request.current;
    if (beforeId === undefined) setContexts({});
    setLoading(true);
    try {
      const next = await invoke<Page>("list_remote_events", {
        warningsOnly: warnings,
        beforeId: beforeId ?? null,
        relay,
      });
      if (current !== request.current) return;
      setPage((previous) =>
        beforeId !== undefined && previous ? { events: [...previous.events, ...next.events], more: next.more } : next,
      );
      setError(false);
    } catch (reason) {
      console.error("Failed to load remote events:", reason);
      if (current === request.current) setError(true);
    } finally {
      if (current === request.current) setLoading(false);
    }
  }

  /** Shows or hides what was recorded just before and after a warning. */
  async function toggleContext(id: number) {
    if (contexts[id] !== undefined) {
      setContexts(({ [id]: _, ...others }) => others);
      return;
    }
    setContexts((current) => ({ ...current, [id]: "loading" }));
    let result: RemoteEvent[] | "error";
    try {
      // IDs follow the order of recording, so the page that starts this far above the warning
      // holds the events on both sides of it.
      const { events } = await invoke<Page>("list_remote_events", {
        warningsOnly: false,
        beforeId: id + CONTEXT_EVENTS + 1,
        relay,
      });
      const older = events.filter((event) => event.id < id).slice(0, CONTEXT_EVENTS);
      result = [...events.filter((event) => event.id >= id), ...older];
    } catch (reason) {
      console.error("Failed to load the events around a warning:", reason);
      result = "error";
    }
    // Closed or reloaded meanwhile, it stays closed.
    setContexts((current) => (current[id] === "loading" ? { ...current, [id]: result } : current));
  }

  useEffect(() => {
    void load(warningsOnly);
  }, [warningsOnly]);

  function title(event: RemoteEvent): string {
    const action = text(event.detail?.action);
    if (event.kind === "operation" && action) {
      return actions.has(action) ? t(`remoteAdmin.auditLog.actions.${action}`) : action;
    }
    return kinds.has(event.kind) ? t(`remoteAdmin.auditLog.kinds.${event.kind}`) : event.kind;
  }

  function source(event: RemoteEvent): string {
    const port = event.detail?.port;
    if (event.kind === "stream_connected" && typeof port === "number") {
      return t("remoteAdmin.auditLog.route", {
        address: event.source,
        port,
        type: text(event.detail?.candidate_type) ?? "",
        protocol: text(event.detail?.protocol) ?? "",
      });
    }
    // On a relay, what the log records as the PC's own actions are the relay's.
    if (relay && event.source === "pc") return t("relayAdmin.relaySource");
    return sources.has(event.source) ? t(`remoteAdmin.auditLog.sources.${event.source}`) : event.source;
  }

  function details(event: RemoteEvent): string[] {
    const items: string[] = [];
    const gameId = text(event.detail?.game_id);
    if (gameId) {
      const game = games?.get(gameId);
      items.push(t("remoteAdmin.auditLog.game", { title: game?.title ?? t("remoteAdmin.auditLog.unknownGame") }));
    }
    const adminAction = text(event.detail?.action);
    if (event.kind === "admin_command" && adminAction) {
      items.push(adminActions.has(adminAction) ? t(`relayAdmin.adminActions.${adminAction}`) : adminAction);
      if (event.detail?.ok === false) items.push(t("relayAdmin.adminActionFailed"));
    }
    const pc = text(event.detail?.pc);
    if (pc) items.push(t("remoteAdmin.auditLog.pc", { name: pc }));
    if (typeof event.detail?.enabled === "boolean") {
      items.push(t(event.detail.enabled ? "remoteAdmin.auditLog.enabled" : "remoteAdmin.auditLog.disabled"));
    }
    const result = text(event.detail?.result);
    if (result && result !== "ok") items.push(t("remoteAdmin.auditLog.failed", { reason: result }));
    const method = text(event.detail?.method);
    if (method && event.kind === "unlock_changed") {
      items.push(unlockMethods.has(method) ? t(`remoteAdmin.auditLog.unlockMethods.${method}`) : method);
    }
    if (typeof event.detail?.seconds === "number" && event.kind === "background_lock_changed") {
      const seconds = event.detail.seconds;
      items.push(
        seconds === 0
          ? t("remoteAdmin.backgroundLockNow")
          : t("remoteAdmin.backgroundLockMinutes", { count: seconds / 60 }),
      );
    }
    const reason = text(event.detail?.reason);
    if (reason && (event.kind === "unlock_failed" || event.kind === "passkey_registration_failed")) {
      items.push(passkeyFailures.has(reason) ? t(`remoteAdmin.auditLog.passkeyFailures.${reason}`) : reason);
    } else if (reason && event.kind === "stream_ended") {
      items.push(streamEndReasons.has(reason) ? t(`remoteAdmin.auditLog.streamEndReasons.${reason}`) : reason);
    } else if (reason) {
      items.push(pairFailures.has(reason) ? t(`remoteAdmin.auditLog.pairFailures.${reason}`) : reason);
    }
    return items;
  }

  function describe(event: RemoteEvent, withDate = false) {
    const device = event.deviceId ? (event.deviceName ?? t("remoteAdmin.auditLog.unknownDevice")) : null;
    return (
      <>
        <div className="flex flex-wrap items-center gap-x-2">
          <span className="text-muted-foreground tabular-nums">
            {(withDate ? dateTimeFormat : timeFormat).format(event.occurredAt * 1000)}
          </span>
          {event.severity === "warning" && (
            <span className="rounded bg-destructive/10 px-1.5 text-xs font-medium text-destructive">
              {t("remoteAdmin.auditLog.warning")}
            </span>
          )}
          <span className="font-medium">{title(event)}</span>
          {event.count > 1 && (
            <span className="text-muted-foreground">{t("remoteAdmin.auditLog.repeated", { count: event.count })}</span>
          )}
        </div>
        <p className="break-all text-xs text-muted-foreground">
          {[device, source(event), ...details(event)].filter(Boolean).join(" · ")}
        </p>
      </>
    );
  }

  /** The button that opens the events around a warning, and those events. */
  function context(warning: RemoteEvent) {
    const around = contexts[warning.id];
    return (
      <>
        <button
          type="button"
          aria-expanded={around !== undefined}
          className="flex items-center gap-1 rounded-md text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-3 focus-visible:ring-ring/50"
          onClick={() => void toggleContext(warning.id)}
        >
          <ChevronRight
            aria-hidden="true"
            className={`size-3.5 transition-transform ${around === undefined ? "" : "rotate-90"}`}
          />
          {t("remoteAdmin.auditLog.context")}
        </button>
        {around === "error" && (
          <p role="alert" className="text-xs text-destructive">
            {t("remoteAdmin.auditLog.loadError")}
          </p>
        )}
        {Array.isArray(around) &&
          (around.some((event) => event.id !== warning.id) ? (
            <ul className="mt-1 ml-1.5 divide-y border-l-2 border-foreground/20">
              {around.map((event) => (
                <li
                  key={event.id}
                  aria-current={event.id === warning.id || undefined}
                  className={`space-y-0.5 px-3 py-1.5 ${event.id === warning.id ? "bg-destructive/10" : ""}`}
                >
                  {describe(event, dayKey(event) !== dayKey(warning))}
                </li>
              ))}
            </ul>
          ) : (
            <p className="text-xs text-muted-foreground">{t("remoteAdmin.auditLog.contextEmpty")}</p>
          ))}
      </>
    );
  }

  return (
    <section
      className={
        relay
          ? "space-y-3"
          : "space-y-3 rounded-xl border border-foreground/30 bg-card p-6 text-card-foreground shadow-sm"
      }
    >
      <div className="flex items-start justify-between gap-4">
        <div className="space-y-1">
          <h3 className="text-base font-semibold">{t("remoteAdmin.auditLog.title")}</h3>
          <p className="text-sm text-muted-foreground">{t("remoteAdmin.auditLog.description")}</p>
        </div>
        <Button type="button" variant="outline" size="sm" disabled={loading} onClick={() => void load(warningsOnly)}>
          <RefreshCw aria-hidden="true" />
          {t("remoteAdmin.auditLog.refresh")}
        </Button>
      </div>
      <label htmlFor={warningsOnlyId} className="flex items-center gap-2 text-sm">
        <input
          id={warningsOnlyId}
          type="checkbox"
          checked={warningsOnly}
          onChange={(event) => setWarningsOnly(event.target.checked)}
        />
        {t("remoteAdmin.auditLog.warningsOnly")}
      </label>
      {error && (
        <p role="alert" className="text-sm text-destructive">
          {t("remoteAdmin.auditLog.loadError")}
        </p>
      )}
      {page?.events.length === 0 && <p className="text-sm text-muted-foreground">{t("remoteAdmin.auditLog.empty")}</p>}
      {page && page.events.length > 0 && (
        <div className={relay ? "overflow-hidden rounded-md border" : "max-h-96 overflow-y-auto rounded-md border"}>
          {byDay(page.events).map((day) => (
            <section key={day.key}>
              <h4 className="sticky top-0 border-b bg-muted px-3 py-1 text-xs font-semibold">
                {dateFormat.format(day.occurredAt * 1000)}
              </h4>
              <ul className="divide-y">
                {day.events.map((event) => (
                  <li key={event.id} className="space-y-0.5 px-3 py-2 text-sm">
                    {describe(event)}
                    {warningsOnly && context(event)}
                  </li>
                ))}
              </ul>
            </section>
          ))}
          {page.more && (
            <div className="border-t p-2 text-center">
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={loading}
                onClick={() => void load(warningsOnly, page.events[page.events.length - 1]?.id)}
              >
                {t("remoteAdmin.auditLog.loadMore")}
              </Button>
            </div>
          )}
        </div>
      )}
    </section>
  );
}
