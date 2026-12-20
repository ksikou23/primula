import type { Game, GameData } from "../../gameData";
import { brandKey } from "../brands/brands";
import type { PeerGame } from "../games/peerGames";

export type RomanizationSystem = "hepburn" | "nippon";

export interface JapaneseReading {
  /** `spaced` puts spaces between the words of a value with kanji. */
  toHiragana(value: string, spaced?: boolean): Promise<string | null>;
  toRomaji(value: string, system: RomanizationSystem): Promise<string | null>;
}

export type SearchTerm = { value: string; priority: number };
type Searchable = { id: string; title: string | null; terms: SearchTerm[] };

export type SearchCandidate =
  | { kind: "game"; id: string; title: string | null; game: Game; terms: SearchTerm[] }
  /** A game in the archive that is not registered on this PC. */
  | { kind: "archived"; id: string; title: string | null; terms: SearchTerm[] }
  /** A game on another PC that this PC is the hub of. */
  | { kind: "peer"; id: string; title: string | null; game: PeerGame; terms: SearchTerm[] }
  | { kind: "brand"; id: string; title: string | null; brandKey: string; terms: SearchTerm[] };

export type SearchIndexResult = {
  candidates: SearchCandidate[];
  readingError: boolean;
};

const romanizationSystems: RomanizationSystem[] = ["hepburn", "nippon"];
const resultLimit = 10;

export function normalizeSearchText(value: string): string {
  return value.normalize("NFKC").trim().toLowerCase();
}

/**
 * The text as it is compared: Katakana as Hiragana, and without spaces and symbols, which are easily
 * left out or typed differently.
 */
function matchText(value: string): string {
  return normalizeSearchText(value)
    .replace(/[\u30a1-\u30f6]/gu, (kana) => String.fromCharCode(kana.charCodeAt(0) - 0x60))
    .replace(/[^\p{L}\p{N}\p{M}]/gu, "");
}

// Terms are compared at every key press, but only change when the index is built again.
const matchTexts = new WeakMap<SearchTerm, string>();

function termMatchText(term: SearchTerm): string {
  let text = matchTexts.get(term);
  if (text === undefined) {
    text = matchText(term.value);
    matchTexts.set(term, text);
  }
  return text;
}

type Match = { priority: number; atStart: boolean };

/** The best term holding the word. A word of symbols alone is looked for as it is. */
function matchWord(terms: SearchTerm[], word: string): Match | null {
  const text = matchText(word);
  let best: Match | null = null;
  for (const term of terms) {
    const index = text ? termMatchText(term).indexOf(text) : term.value.indexOf(word);
    if (index < 0) continue;
    const atStart = index === 0;
    if (!best || term.priority < best.priority || (term.priority === best.priority && atStart && !best.atStart))
      best = { priority: term.priority, atStart };
  }
  return best;
}

/** How a candidate holds every word, in any order, or null when one is missing. */
function matchWords(terms: SearchTerm[], words: string[]): Match | null {
  const matches = words.map((word) => matchWord(terms, word));
  if (!matches.every((match) => match !== null)) return null;
  return { priority: Math.max(...matches.map((match) => match.priority)), atStart: matches[0].atStart };
}

function addTerm(
  terms: SearchTerm[],
  bestPriorities: Map<string, number>,
  value: string | null | undefined,
  priority: number,
) {
  if (!value) return;
  const normalized = normalizeSearchText(value);
  if (!normalized) return;
  const currentPriority = bestPriorities.get(normalized);
  if (currentPriority !== undefined) {
    if (priority < currentPriority) {
      const current = terms.find((term) => term.value === normalized);
      if (current) current.priority = priority;
      bestPriorities.set(normalized, priority);
    }
    return;
  }
  bestPriorities.set(normalized, priority);
  terms.push({ value: normalized, priority });
}

export function peerSearchCandidate(game: PeerGame): SearchCandidate {
  let terms = game.searchTerms;
  if (!terms) {
    terms = [];
    const priorities = new Map<string, number>();
    addTerm(terms, priorities, game.title, 0);
    addTerm(terms, priorities, game.furigana, 1);
    addTerm(terms, priorities, game.romanizedTitle, 3);
  }
  return { kind: "peer", id: game.gameId, title: game.title, game, terms };
}

export async function buildSearchIndex(
  data: Pick<GameData, "games" | "brands">,
  reading: JapaneseReading,
): Promise<SearchIndexResult> {
  let hasReadingError = false;

  async function getReading(value: string): Promise<string | null> {
    try {
      return await reading.toHiragana(value);
    } catch (error) {
      if (!hasReadingError) {
        hasReadingError = true;
        console.error("Failed to generate a Japanese search reading:", error);
      }
      return null;
    }
  }

  async function addRomanizations(terms: SearchTerm[], priorities: Map<string, number>, value: string) {
    for (const system of romanizationSystems) {
      try {
        addTerm(terms, priorities, await reading.toRomaji(value, system), 3);
      } catch (error) {
        if (!hasReadingError) {
          hasReadingError = true;
          console.error("Failed to romanize a Japanese search reading:", error);
        }
      }
    }
  }

  const candidates: SearchCandidate[] = [];

  for (const game of data.games) {
    const terms: SearchTerm[] = [];
    const priorities = new Map<string, number>();
    addTerm(terms, priorities, game.title, 0);

    const readingText = game.furigana?.trim() || (game.title ? await getReading(game.title) : null);
    if (readingText) {
      addTerm(terms, priorities, readingText, 1);
      await addRomanizations(terms, priorities, readingText);
    }

    for (const alias of game.vndbAliases) {
      addTerm(terms, priorities, alias, 2);
      const aliasReading = await getReading(alias);
      if (aliasReading) {
        addTerm(terms, priorities, aliasReading, 2);
        await addRomanizations(terms, priorities, aliasReading);
      } else {
        await addRomanizations(terms, priorities, alias);
      }
    }

    candidates.push({ kind: "game", id: game.gameId, title: game.title, game, terms });
  }

  const usedBrands = new Set(data.brands.games.flatMap((game) => (game.effective ? [brandKey(game.effective)] : [])));
  for (const brand of data.brands.brands) {
    // The brand screen leaves out the same brands.
    if (brand.kind !== "local" && !usedBrands.has(brandKey(brand))) continue;
    const terms: SearchTerm[] = [];
    const priorities = new Map<string, number>();
    addTerm(terms, priorities, brand.name, 0);

    const readingText = brand.furigana?.trim() || (brand.name ? await getReading(brand.name) : null);
    if (readingText) {
      addTerm(terms, priorities, readingText, 1);
      await addRomanizations(terms, priorities, readingText);
    }

    candidates.push({
      kind: "brand",
      id: brandKey(brand),
      title: brand.name,
      brandKey: brandKey(brand),
      terms,
    });
  }

  return { candidates, readingError: hasReadingError };
}

/** The candidates with every word of the query, the closest matches first. */
export function searchIndex<T extends Searchable>(
  candidates: T[],
  query: string,
  locale: string,
  limit = resultLimit,
): T[] {
  const normalizedQuery = normalizeSearchText(query);
  if (!normalizedQuery) return [];

  const words = normalizedQuery.split(/\s+/u);
  const collator = new Intl.Collator(locale, { sensitivity: "base", numeric: true });

  return candidates
    .flatMap((candidate) => {
      const match = matchWords(candidate.terms, words);
      return match ? [{ candidate, match }] : [];
    })
    .sort(
      (left, right) =>
        left.match.priority - right.match.priority ||
        Number(right.match.atStart) - Number(left.match.atStart) ||
        collator.compare(left.candidate.title ?? "", right.candidate.title ?? "") ||
        left.candidate.id.localeCompare(right.candidate.id),
    )
    .slice(0, limit)
    .map(({ candidate }) => candidate);
}
