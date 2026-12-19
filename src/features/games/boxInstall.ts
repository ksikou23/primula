import type { Game } from "@/gameData";
import { japaneseReading } from "@/features/search/japaneseReading";

export type InstalledExecutable = {
  executablePath: string;
  virtualPath: string;
  title: string;
  likely: boolean;
};

const knownErrors: readonly string[] = [
  "network_file",
  "sandboxie_disabled",
  "sandboxie_reminder",
  "sandboxie_error",
  "sandboxie_launch_error",
  "box_snapshot_busy",
  "box_in_use",
  "box_not_found",
  "box_not_removed",
  "game_archived",
  "file_not_found",
  "unsupported_file",
  "duplicate",
  "disk_full",
  "copy_failed",
  "invalid_title",
  "too_many_files",
  "shared_box",
  "dialog_error",
];

/** The translation key for a command's error while installing in a box. */
export function boxInstallErrorKey(error: unknown) {
  return `games.boxInstall.errors.${typeof error === "string" && knownErrors.includes(error) ? error : "default"}`;
}

/** Whether a file is named as an installer, which is run rather than registered. */
export function isInstaller(path: string) {
  return /setup|install|インスト/i.test(path.slice(path.lastIndexOf("\\") + 1));
}

/**
 * The titles to name the box of a game after, best first. Sandboxie takes only ASCII names, so a
 * Japanese title is told as VNDB romanizes it, or as it is read.
 */
export async function boxNameTitles(game: Pick<Game, "title" | "romanizedTitle" | "furigana">) {
  // Full-width letters are told as ASCII ones.
  const title = game.title?.normalize("NFKC") ?? "";
  if (!/[\u3040-\u30ff\u3400-\u9fff]/u.test(title)) return [title];
  let romanized = game.romanizedTitle;
  if (!romanized) {
    try {
      // May be read wrong, but has its words told apart, which the stored reading often has not.
      romanized = await romaji(await japaneseReading.toHiragana(title, true));
    } catch (error) {
      console.error("Failed to read a title for a box name:", error);
    }
  }
  romanized ||= await romaji(game.furigana);
  // The marks of long vowels are left out.
  return [romanized?.normalize("NFD").replace(/[\u0300-\u036f]/g, ""), title].filter((value) => value != null);
}

async function romaji(reading: string | null) {
  // Takes katakana too, which a reading may be written in.
  return reading && japaneseReading.toRomaji(reading.normalize("NFKC"), "hepburn");
}
