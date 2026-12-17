import { invoke } from "@tauri-apps/api/core";
import { showsRomanized } from "./gameLanguage";
import {
  erogamescapeGameUrl,
  erogamescapeLinkInfo,
  vndbGameUrl,
  vndbResult,
  type ErogamescapeLinkInfo,
  type LinkInfo,
  type SearchResult,
  type VndbGame,
} from "./linkResults";

export type LinkNotice = "not_found" | "invalid_id" | "failed";

/** A site that has information about games, which a game can be linked to. */
export type LinkSite = {
  name: string;
  gameUrl: (id: SearchResult["id"]) => string;
  getLink: (gameId: string) => Promise<LinkInfo>;
  /** With a game's ID, the games its executable points to come first. */
  search: (query: string, gameId: string | null) => Promise<SearchResult[]>;
  /** Resolves to what went wrong besides the link itself, if anything did. */
  link: (gameId: string, id: SearchResult["id"]) => Promise<LinkNotice | null>;
  unlink: (gameId: string, expectedId: SearchResult["id"]) => Promise<void>;
};

export type LinkSiteKind = "erogamescape" | "vndb";

/** The site to start linking on: the one chosen in the settings, or else the one that suits the language. */
export function mainLinkSite(chosen: LinkSiteKind | null, language: string): LinkSiteKind {
  return chosen ?? (showsRomanized(language) ? "vndb" : "erogamescape");
}

export function linkSite(kind: LinkSiteKind, language: string, unknownType: string): LinkSite {
  if (kind === "erogamescape") {
    return {
      name: "ErogameScape",
      gameUrl: erogamescapeGameUrl,
      getLink: async (gameId) =>
        erogamescapeLinkInfo(await invoke<ErogamescapeLinkInfo>("get_erogamescape_link", { gameId }), unknownType),
      search: (query, gameId) => invoke<SearchResult[]>("search_erogamescape", { query, gameId }),
      link: async (gameId, id) => {
        const result = await invoke<"success" | "no_id" | LinkNotice>("link_erogamescape", { gameId, id });
        return result === "success" || result === "no_id" ? null : result;
      },
      unlink: (gameId, expectedId) => invoke("unlink_erogamescape", { gameId, expectedId }),
    };
  }
  const romanized = showsRomanized(language);
  return {
    name: "VNDB",
    gameUrl: vndbGameUrl,
    getLink: async (gameId) => {
      const info = await invoke<{ searchTitle: string; linked: VndbGame | null }>("get_vndb_link", { gameId });
      return { searchTitle: info.searchTitle, linked: info.linked && vndbResult(info.linked, romanized) };
    },
    search: async (query, gameId) =>
      (await invoke<VndbGame[]>("search_vndb", { query, gameId })).map((game) => vndbResult(game, romanized)),
    link: async (gameId, id) => {
      await invoke("link_vndb", { gameId, id });
      return null;
    },
    unlink: (gameId, expectedId) => invoke("unlink_vndb", { gameId, expectedId }),
  };
}
