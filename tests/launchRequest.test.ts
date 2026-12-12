import assert from "node:assert/strict";
import test from "node:test";
import { launchRequest } from "../src/features/remote/launchRequest.ts";

test("reads the request that Primula puts in the fragment", () => {
  assert.deepEqual(launchRequest(new URL("https://pc.example.ts.net/#ticket=abc&name=PC&game=peer%3Apc-b%3Agame-1")), {
    ticket: "abc",
    name: "PC",
    gameId: "peer:pc-b:game-1",
  });
});

test("reads the request that the installed app receives through its protocol", () => {
  const launch = encodeURIComponent("web+primula:play?ticket=abc&name=PC&game=peer%3Apc-b%3Agame-1");
  assert.deepEqual(launchRequest(new URL(`https://pc.example.ts.net/?launch=${launch}`)), {
    ticket: "abc",
    name: "PC",
    gameId: "peer:pc-b:game-1",
  });
});

test("ignores pages opened without a request and other protocols", () => {
  assert.equal(launchRequest(new URL("https://pc.example.ts.net/")), null);
  assert.equal(launchRequest(new URL("https://pc.example.ts.net/#name=PC")), null);
  const other = encodeURIComponent("web+other:play?ticket=abc");
  assert.equal(launchRequest(new URL(`https://pc.example.ts.net/?launch=${other}`)), null);
});
