// People's documents keep their colours when the desktop's look changes: a
// deck saved with the "Pikko" or "Dark" theme and a chart look the same as
// before. These are the values from 0.4.1; don't update them with the look.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, test } from "@playwright/test";
import { PALETTE } from "../src/apps/slides/types";

const SRC = join(resolve(import.meta.dirname, ".."), "src");

test("slide themes are what saved decks expect", () => {
  expect(PALETTE.Pikko).toEqual({ bg: "#ffffff", ink: "#16141a", accent: "#8e3b22" });
  expect(PALETTE.Dark).toEqual({ bg: "#16141a", ink: "#F4E6D2", accent: "#8ccbea" });
});

test("chart slices keep their order and colours", () => {
  const charts = readFileSync(join(SRC, "apps/sheets/Charts.tsx"), "utf8");
  expect(charts).toContain('const PALETTE = ["#8ccbea", "#c98e62", "#debea5", "#8E3B22", "#6B8FA8", "#f2e27a"]');
});

test("a text document's links, lines and header rows keep their colours", () => {
  const docs = readFileSync(join(SRC, "apps/docs/docs.css"), "utf8");
  expect(docs).toMatch(/\.paper \.ProseMirror a \{\s*color: #6B2A17;/);
  expect(docs).toMatch(/\.paper \.ProseMirror td \{\s*border: 1px solid #a8a2af;/);
  expect(docs).toMatch(/tr:first-child td \{[^}]*background: #f1e4d3;/);
});
