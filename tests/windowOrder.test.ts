import assert from "node:assert/strict";
import test from "node:test";
import { compareWindowOrder } from "../src/features/window/windowOrder.ts";

test("sorts normal windows by activity and hidden windows by executable then activity", () => {
  const hidden = ["first.exe", "second.exe"];
  const windows = [
    { title: "unknown", exeName: "normal.exe", lastActive: null },
    { title: "hidden newest", exeName: "second.exe", lastActive: 8 },
    { title: "normal older", exeName: "normal.exe", lastActive: 2 },
    { title: "normal newest", exeName: "normal.exe", lastActive: 5 },
    { title: "hidden first older", exeName: "first.exe", lastActive: 1 },
    { title: "hidden first newer", exeName: "first.exe", lastActive: 3 },
    { title: "hidden unknown second", exeName: "second.exe", lastActive: null },
    { title: "hidden unknown first", exeName: "first.exe", lastActive: null },
    { title: "hidden unknown first again", exeName: "first.exe", lastActive: null },
  ];
  windows.sort((a, b) => compareWindowOrder(a, b, (name) => hidden.indexOf(name)));
  assert.deepEqual(
    windows.map((window) => window.title),
    [
      "normal newest",
      "normal older",
      "unknown",
      "hidden first newer",
      "hidden first older",
      "hidden unknown first",
      "hidden unknown first again",
      "hidden newest",
      "hidden unknown second",
    ],
  );
});
