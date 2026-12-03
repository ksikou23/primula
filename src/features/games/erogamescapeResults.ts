export type LinkInfo = {
  searchTitle: string;
  linkedTitle: string | null;
  linkedId: number | null;
  linkedBrand: string | null;
  linkedReleaseDate: string | null;
  linkedModel: string | null;
  linkedErogame: boolean | null;
};

export type SearchResult = {
  id: number;
  title: string;
  label: string | null;
  brand: string;
  releaseDate: string;
};

export function erogamescapeGameUrl(id: number) {
  return `https://erogamescape.dyndns.org/~ap2/ero/toukei_kaiseki/game.php?game=${id}`;
}

export function retainUnlinkedResult(result: SearchResult | null, others: SearchResult[]) {
  return result ? others.filter((item) => item.id !== result.id) : others;
}

export function linkedMetadataChanged(previous: LinkInfo, next: LinkInfo) {
  return (
    previous.linkedId !== next.linkedId ||
    previous.linkedTitle !== next.linkedTitle ||
    previous.linkedBrand !== next.linkedBrand ||
    previous.linkedReleaseDate !== next.linkedReleaseDate ||
    previous.linkedModel !== next.linkedModel ||
    previous.linkedErogame !== next.linkedErogame
  );
}

export function displaySearchResults(
  info: LinkInfo | null,
  results: SearchResult[] | null,
  unknownType: string,
  preferSaved: boolean,
) {
  const linkedId = info?.linkedId;
  if (!info || linkedId == null) return { linked: null, others: results ?? [] };

  const matching = results?.find((result) => result.id === linkedId);
  const model = info.linkedModel?.trim();
  let label: string | null;
  if (!model || (model === "PC" && info.linkedErogame === null)) label = unknownType;
  else if (model !== "PC") label = `(${model})`;
  else label = info.linkedErogame ? null : "(非18禁)";

  return {
    linked:
      matching && !preferSaved
        ? matching
        : {
            id: linkedId,
            title: info.linkedTitle?.trim() || String(linkedId),
            label,
            brand: info.linkedBrand ?? "",
            releaseDate: info.linkedReleaseDate ?? "",
          },
    others: results?.filter((result) => result.id !== linkedId) ?? [],
  };
}
