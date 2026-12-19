import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { runBoxOperation } from "./boxOperation";
import { boxSnapshotErrorKey, type BoxSnapshot } from "./boxSnapshotProgress";

/** A version of a game's box, saved on another PC, newer than the one the box is at here. */
export type BoxSync = {
  boxName: string;
  current: BoxSnapshot;
  newer: BoxSnapshot;
  /** Whether the newer one follows the current one and the box has not changed since. */
  fastForward: boolean;
  /** All versions of the box, newest first, to show where the two are in its tree. */
  snapshots: BoxSnapshot[];
};

/** Which version a box goes on from, or null to start nothing. */
export type BoxSyncChoice = "newer" | "current" | null;

type Question = { sync: BoxSync; answer: (choice: BoxSyncChoice) => void };

let question: Question | null = null;
const listeners = new Set<() => void>();

function setQuestion(next: Question | null) {
  question = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The versions the player is being asked to choose between, if any. */
export function useBoxSyncQuestion() {
  return useSyncExternalStore(subscribe, () => question);
}

export function answerBoxSync(choice: BoxSyncChoice) {
  const current = question;
  if (!current) return;
  setQuestion(null);
  current.answer(choice);
}

function ask(sync: BoxSync) {
  // A question left open by another launch is answered as cancelled.
  answerBoxSync(null);
  return new Promise<BoxSyncChoice>((resolve) => setQuestion({ sync, answer: resolve }));
}

/**
 * Brings a game's box up to a version another PC saved since it was last saved here, as a save
 * synced before the game starts, asking which to use when both PCs went on from the same one.
 * Returns whether the game may start. A box that cannot be checked is left as it is.
 */
export async function syncBoxBeforeLaunch(gameId: string, t: TFunction) {
  let sync: BoxSync | null;
  try {
    sync = await invoke<BoxSync | null>("check_box_sync", { gameId });
  } catch (reason) {
    console.error("Failed to check the versions of a game's box:", reason);
    return true;
  }
  if (!sync) return true;
  const choice = sync.fastForward ? "newer" : await ask(sync);
  if (!choice) return false;
  const request = { gameId, snapshotId: sync.newer.id, useNewer: choice === "newer" };
  if (choice === "current") {
    await invoke("sync_box", request);
    return true;
  }
  const boxName = sync.boxName;
  const status = await runBoxOperation(
    boxName,
    "sync",
    async () => {
      await invoke("sync_box", request);
      return "games.boxSnapshots.synced";
    },
    (reason) => boxSnapshotErrorKey(reason, "games.boxSnapshots.syncError"),
    (message) => ({ title: t("games.boxSnapshots.notificationTitle", { box: boxName }), body: t(message) }),
  );
  if (status === null) throw "box_snapshot_busy";
  return status === "done";
}
