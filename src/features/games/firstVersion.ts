import { useSyncExternalStore } from "react";
import { invoke } from "@tauri-apps/api/core";

type Question = { boxName: string; answer: (save: boolean) => void };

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

/** The box of a newly registered game the player is being asked about saving, if any. */
export function useFirstVersionQuestion() {
  return useSyncExternalStore(subscribe, () => question);
}

export function answerFirstVersion(save: boolean) {
  const current = question;
  if (!current) return;
  setQuestion(null);
  current.answer(save);
}

/**
 * Asks whether to save the box of a newly registered Sandboxie game from when the game first
 * ends, unless every new game is saved or the box needs no first version. Resolves once answered.
 */
export async function askFirstVersion(gameId: string) {
  try {
    const boxName = await invoke<string | null>("first_version_question", { gameId });
    if (!boxName) return;
    answerFirstVersion(false);
    const save = await new Promise<boolean>((resolve) => setQuestion({ boxName, answer: resolve }));
    if (save) await invoke("plan_first_version", { gameId });
  } catch (reason) {
    console.error("Failed to plan the first version of a box:", reason);
  }
}
