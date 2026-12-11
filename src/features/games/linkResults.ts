export type SearchResult = {
  id: number | string;
  title: string;
  label: string | null;
  brand: string;
  releaseDate: string;
};

export type LinkInfo = {
  searchTitle: string;
  linked: SearchResult | null;
};

/** What `get_erogamescape_link` returns. */
export type ErogamescapeLinkInfo = {
  searchTitle: string;
  linkedTitle: string | null;
  linkedId: number | null;
  linkedBrand: string | null;
  linkedReleaseDate: string | null;
  linkedModel: string | null;
  linkedErogame: boolean | null;
};

/** A game as `search_vndb` and `get_vndb_link` return it. */
export type VndbGame = {
  id: string;
  title: string;
  originalTitle: string | null;
  englishTitle: string | null;
  brand: string | null;
  originalBrand: string | null;
  releaseDate: string | null;
};

export function erogamescapeGameUrl(id: number | string) {
  return `https://erogamescape.org/~ap2/ero/toukei_kaiseki/game.php?game=${id}`;
}

export function vndbGameUrl(id: number | string) {
  return `https://vndb.org/${id}`;
}

export function erogamescapeLinkInfo(info: ErogamescapeLinkInfo, unknownType: string): LinkInfo {
  if (info.linkedId === null) return { searchTitle: info.searchTitle, linked: null };
  const model = info.linkedModel?.trim();
  let label: string | null;
  if (!model || (model === "PC" && info.linkedErogame === null)) label = unknownType;
  else if (model !== "PC") label = `(${model})`;
  else label = info.linkedErogame ? null : "(非18禁)";
  return {
    searchTitle: info.searchTitle,
    linked: {
      id: info.linkedId,
      title: info.linkedTitle?.trim() || String(info.linkedId),
      label,
      brand: info.linkedBrand ?? "",
      releaseDate: info.linkedReleaseDate ?? "",
    },
  };
}

/** Shows the game in the script its reader uses, with a second title to tell it by when there is one. */
export function vndbResult(game: VndbGame, romanized: boolean): SearchResult {
  const title = (romanized ? null : game.originalTitle) ?? game.title;
  const others = romanized ? [game.englishTitle, game.originalTitle] : [game.title];
  return {
    id: game.id,
    title,
    label: others.find((other) => other && other !== title) ?? null,
    brand: (romanized ? null : game.originalBrand) ?? game.brand ?? "",
    releaseDate: game.releaseDate ?? "",
  };
}

export function retainUnlinkedResult(result: SearchResult | null, others: SearchResult[]) {
  return result ? others.filter((item) => item.id !== result.id) : others;
}

export function linkedMetadataChanged(previous: LinkInfo, next: LinkInfo) {
  return JSON.stringify(previous.linked) !== JSON.stringify(next.linked);
}

export function displaySearchResults(info: LinkInfo | null, results: SearchResult[] | null, preferSaved: boolean) {
  const saved = info?.linked;
  if (!saved) return { linked: null, others: results ?? [] };
  const matching = results?.find((result) => result.id === saved.id);
  return {
    linked: matching && !preferSaved ? matching : saved,
    others: results?.filter((result) => result.id !== saved.id) ?? [],
  };
}
