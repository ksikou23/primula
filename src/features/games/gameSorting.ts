import type { GameSort } from "@/settings";

export type SortableGame = {
  gameId: string;
  title: string | null;
  furigana: string | null;
  releaseDate: string | null;
  lastPlayedAt: string | null;
  totalPlaytimeSeconds: number;
};

export function prioritizeRunningGames<T extends { gameId: string }>(games: T[], running: ReadonlySet<string>): T[] {
  return [...games.filter((game) => running.has(game.gameId)), ...games.filter((game) => !running.has(game.gameId))];
}

function compareByTitle(
  left: SortableGame,
  right: SortableGame,
  collator: Intl.Collator,
  unknownTitle: string,
): number {
  return (
    collator.compare(left.title ?? unknownTitle, right.title ?? unknownTitle) || left.gameId.localeCompare(right.gameId)
  );
}

export function sortGames<T extends SortableGame>(
  games: T[],
  sort: GameSort,
  locale: string,
  reversed: boolean,
  unknownTitle = "",
): T[] {
  if (sort === "recently_registered") return reversed ? [...games].reverse() : [...games];
  const collator = new Intl.Collator(locale, { numeric: true, sensitivity: "accent" });
  const furiganaCollator = new Intl.Collator("ja", { numeric: true, sensitivity: "accent" });
  return [...games].sort((left, right) => {
    if (sort === "recently_played") {
      const leftPlayedAt = left.lastPlayedAt;
      const rightPlayedAt = right.lastPlayedAt;
      if (leftPlayedAt === null && rightPlayedAt !== null) return 1;
      if (leftPlayedAt !== null && rightPlayedAt === null) return -1;
      if (leftPlayedAt !== null && rightPlayedAt !== null && leftPlayedAt !== rightPlayedAt) {
        // Stored timestamps use a fixed-width UTC format.
        const difference = leftPlayedAt < rightPlayedAt ? 1 : -1;
        return reversed ? -difference : difference;
      }
    } else if (sort === "release_date_descending") {
      const leftDate = left.releaseDate;
      const rightDate = right.releaseDate;
      if (leftDate === null && rightDate !== null) return 1;
      if (leftDate !== null && rightDate === null) return -1;
      if (leftDate !== null && rightDate !== null && leftDate !== rightDate) {
        const difference = leftDate < rightDate ? 1 : -1;
        return reversed ? -difference : difference;
      }
    } else if (sort === "total_playtime_descending") {
      const playtimeDifference = right.totalPlaytimeSeconds - left.totalPlaytimeSeconds;
      if (playtimeDifference !== 0) return reversed ? -playtimeDifference : playtimeDifference;
    } else if (sort === "furigana") {
      const leftReading = left.furigana?.trim() || left.title || unknownTitle;
      const rightReading = right.furigana?.trim() || right.title || unknownTitle;
      const readingDifference = furiganaCollator.compare(leftReading, rightReading);
      if (readingDifference !== 0) return reversed ? -readingDifference : readingDifference;
    } else {
      const titleDifference = compareByTitle(left, right, collator, unknownTitle);
      if (titleDifference !== 0) return reversed ? -titleDifference : titleDifference;
    }
    return compareByTitle(left, right, collator, unknownTitle);
  });
}
