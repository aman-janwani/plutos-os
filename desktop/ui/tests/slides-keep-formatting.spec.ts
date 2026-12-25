// Slides: adding or removing a line in a slide's text keeps the bold and the
// links of the lines that did not change.
import { expect, test } from "@playwright/test";
import { paragraphsFrom } from "../src/apps/slides/types";

const run = (text: string, extra: Record<string, unknown> = {}) => ({
  text,
  bold: false,
  italic: false,
  underline: false,
  font: null,
  size_pt: null,
  color: null,
  link: null,
  ...extra,
});
const PLAIN = [run("plain line")];
const BOLD = [run("bold line", { bold: true })];
const LINKED = [run("link line", { link: "https://example.org/" })];
const BEFORE = [PLAIN, BOLD, LINKED];

test("a line added at the top leaves the lines below as they were", () => {
  const after = paragraphsFrom("new line\nplain line\nbold line\nlink line", BEFORE);
  expect(after).toHaveLength(4);
  expect(after[0]).toEqual([run("new line")]);
  expect(after.slice(1)).toEqual(BEFORE);
});

test("a line added in the middle keeps the ones above and below", () => {
  const after = paragraphsFrom("plain line\nextra\nbold line\nlink line", BEFORE);
  expect(after[0]).toEqual(PLAIN);
  expect(after[1]).toEqual([run("extra")]);
  expect(after.slice(2)).toEqual([BOLD, LINKED]);
});

test("a line removed from the top leaves the lines below as they were", () => {
  expect(paragraphsFrom("bold line\nlink line", BEFORE)).toEqual([BOLD, LINKED]);
});

test("a changed line becomes plain, and an empty line has no runs", () => {
  const after = paragraphsFrom("plain line\nbold line!\n", BEFORE);
  expect(after[0]).toEqual(PLAIN);
  expect(after[1]).toEqual([run("bold line!")]);
  expect(after[2]).toEqual([]);
});

test("the same text keeps everything", () => {
  expect(paragraphsFrom("plain line\nbold line\nlink line", BEFORE)).toEqual(BEFORE);
});
