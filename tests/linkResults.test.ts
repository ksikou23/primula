import assert from "node:assert/strict";
import test from "node:test";
import {
  displaySearchResults,
  erogamescapeLinkInfo,
  linkedMetadataChanged,
  retainUnlinkedResult,
  vndbResult,
  type ErogamescapeLinkInfo,
  type SearchResult,
  type VndbGame,
} from "../src/features/games/linkResults.ts";

const saved: ErogamescapeLinkInfo = {
  searchTitle: "Saved",
  linkedTitle: "Saved",
  linkedId: 5,
  linkedBrand: "Brand",
  linkedReleaseDate: "2020-01-02",
  linkedModel: "PC",
  linkedErogame: false,
};

const info = erogamescapeLinkInfo(saved, "Unknown");

function result(id: number): SearchResult {
  return { id, title: `Title ${id}`, label: null, brand: "", releaseDate: "" };
}

test("pins the matching search result without duplicates and preserves other results", () => {
  const found = Array.from({ length: 102 }, (_, index) => result(index + 1));
  const { linked, others } = displaySearchResults(info, found, false);
  assert.equal(linked, found[4]);
  assert.equal(others.length, 101);
  assert.deepEqual(
    others.map((item) => item.id),
    found.filter((item) => item.id !== 5).map((item) => item.id),
  );
});

test("uses saved metadata when linked data changes after the search", () => {
  const found = [result(5), result(6)];
  const updated = erogamescapeLinkInfo({ ...saved, linkedTitle: "Updated", linkedBrand: "Updated brand" }, "Unknown");
  assert.equal(linkedMetadataChanged(info, updated), true);
  assert.deepEqual(displaySearchResults(updated, found, true), {
    linked: { id: 5, title: "Updated", label: "(非18禁)", brand: "Updated brand", releaseDate: "2020-01-02" },
    others: [found[1]],
  });
  assert.equal(linkedMetadataChanged(info, { ...info, searchTitle: "Other" }), false);
});

test("uses saved metadata when linked game is absent, including loading and zero results", () => {
  const expected = { id: 5, title: "Saved", label: "(非18禁)", brand: "Brand", releaseDate: "2020-01-02" };
  for (const found of [null, [], [result(9)]]) {
    const displayed = displaySearchResults(info, found, false);
    assert.deepEqual(displayed.linked, expected);
    assert.deepEqual(displayed.others, found ?? []);
  }
});

test("distinguishes known, absent and unknown platform labels", () => {
  const cases: Array<[Partial<ErogamescapeLinkInfo>, string | null]> = [
    [{ linkedModel: "PS5", linkedErogame: true }, "(PS5)"],
    [{ linkedModel: "PS4", linkedErogame: null }, "(PS4)"],
    [{ linkedModel: "PC", linkedErogame: true }, null],
    [{ linkedModel: "PC", linkedErogame: false }, "(非18禁)"],
    [{ linkedModel: "PC", linkedErogame: null }, "Unknown"],
    [{ linkedModel: null }, "Unknown"],
  ];
  for (const [changes, expected] of cases) {
    assert.equal(erogamescapeLinkInfo({ ...saved, ...changes }, "Unknown").linked?.label, expected);
  }
  assert.equal(erogamescapeLinkInfo({ ...saved, linkedTitle: "　" }, "Unknown").linked?.title, "5");
});

test("leaves results unchanged when no game is linked", () => {
  const found = [result(5), result(6)];
  assert.deepEqual(displaySearchResults(erogamescapeLinkInfo({ ...saved, linkedId: null }, "Unknown"), found, false), {
    linked: null,
    others: found,
  });
  assert.deepEqual(displaySearchResults(null, found, false), { linked: null, others: found });
});

test("keeps the unlinked result first without duplicates or changing other results", () => {
  const found = Array.from({ length: 102 }, (_, index) => result(index + 1));
  for (const retained of [found[4], result(200)]) {
    const others = retainUnlinkedResult(retained, found);
    assert.deepEqual(
      [retained, ...others].map((item) => item.id),
      [retained.id, ...found.filter((item) => item.id !== retained.id).map((item) => item.id)],
    );
    assert.equal([retained, ...others.slice(0, 100)].length, 101);
  }
  assert.equal(retainUnlinkedResult(null, found), found);
});

test("shows VNDB games in the reader's script with another title to tell them by", () => {
  const game: VndbGame = {
    id: "v1",
    title: "Taitoru",
    originalTitle: "タイトル",
    englishTitle: "The Title",
    brand: "Brand",
    originalBrand: "ブランド",
    releaseDate: null,
  };
  assert.deepEqual(vndbResult(game, false), {
    id: "v1",
    title: "タイトル",
    label: "Taitoru",
    brand: "ブランド",
    releaseDate: "",
  });
  assert.deepEqual(vndbResult(game, true), {
    id: "v1",
    title: "Taitoru",
    label: "The Title",
    brand: "Brand",
    releaseDate: "",
  });
  assert.equal(vndbResult({ ...game, englishTitle: "Taitoru" }, true).label, "タイトル");
  const plain = { ...game, originalTitle: null, englishTitle: null, originalBrand: null };
  assert.equal(vndbResult(plain, false).title, "Taitoru");
  assert.equal(vndbResult(plain, false).label, null);
  assert.equal(vndbResult(plain, false).brand, "Brand");
});
