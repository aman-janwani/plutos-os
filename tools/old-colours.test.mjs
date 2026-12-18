// Run: node --test tools/old-colours.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { findOld, parseAllow } from "./old-colours.mjs";

test("finds an old colour as hex, in any case, with its line", () => {
  assert.deepEqual(findOld("a\ncolor: #8e3b22;"), [{ line: 2, colour: "#8E3B22" }]);
  assert.deepEqual(findOld("#C98E62ff"), [{ line: 1, colour: "#C98E62" }]);
});

test("finds an old colour as rgb() and rgba(), with commas or spaces", () => {
  assert.equal(findOld("rgba(201,142,98,.2) rgb(140 203 234)").length, 2);
  assert.equal(findOld("rgba(201, 142, 98, 0.2)")[0].colour, "#C98E62");
});

test("leaves the new colours, and near misses, alone", () => {
  assert.equal(findOld("#1F4FC4 rgba(1, 142, 98, 1)").length, 0);
  assert.equal(findOld("abc16141A 0x16141A7 #16141A7").length, 0);
});

test("finds an old colour written without a hash, as Plymouth and GRUB settings do", () => {
  assert.deepEqual(findOld("bgcolor=0x16141A"), [{ line: 1, colour: "#16141A" }]);
});

test("every exception has a reason", () => {
  assert.deepEqual(parseAllow("# note\n\na/b.ts: people's documents\nc/: old pictures\n"), ["a/b.ts", "c/"]);
  assert.throws(() => parseAllow("a/b.ts\n"), /a\/b\.ts.*reason/);
});
