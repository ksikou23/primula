import { japaneseReading } from "@/features/search/japaneseReading";

export type InstalledExecutable = {
  executablePath: string;
  virtualPath: string;
  title: string;
  likely: boolean;
};

const knownErrors: readonly string[] = [
  "invalid_box_name",
  "box_name_used",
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
 * The titles to name a box after, best first. Sandboxie takes only ASCII names, so a Japanese
 * title comes first as it is read.
 */
export async function boxNameTitles(title: string) {
  try {
    const hiragana = await japaneseReading.toHiragana(title);
    const romaji = hiragana && (await japaneseReading.toRomaji(hiragana, "hepburn"));
    // The marks of long vowels are left out.
    if (romaji) return [romaji.normalize("NFD").replace(/[\u0300-\u036f]/g, ""), title];
  } catch (error) {
    console.error("Failed to read a title for a box name:", error);
  }
  return [title];
}
