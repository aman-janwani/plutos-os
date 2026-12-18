// The teach layer (PAP Task 31): the marks Plutos draws over the screen to
// show a person where to click. One full-screen surface per screen, over
// everything, that never takes a click or the keyboard. The host sends
// `teach_marks` with rectangles in the surface's own points; an empty list
// clears them.
import { expect, test, type Page } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import { emit, mount, rawCalls } from "./harness";

type Kind = "arrow" | "highlight" | "note" | "steps";
interface Mark {
  kind: Kind;
  rect: { x: number; y: number; w: number; h: number };
  text: string;
  n: number;
}

const mark = (kind: Kind, x: number, y: number, w: number, h: number, text = "", n = 0): Mark => ({
  kind,
  rect: { x, y, w, h },
  text,
  n,
});

// The event is built loosely so this file runs before the type exists.
type Rect = { x: number; y: number; w: number; h: number };
const marks = (...m: Mark[]) => ({ event: "teach_marks", data: { marks: m, keep_clear: [] } }) as unknown as Event;
const marksClear = (keep: Rect[], ...m: Mark[]) =>
  ({ event: "teach_marks", data: { marks: m, keep_clear: keep } }) as unknown as Event;

const a11y = (high_contrast: boolean, reduce_motion: boolean): Event => ({
  event: "a11y",
  data: { high_contrast, reduce_motion, text_scale: 1 },
});

async function open(page: Page, ...events: Event[]) {
  await mount(page, "teach", events);
}

const SEND = mark("arrow", 600, 400, 80, 32);

test("marks_render_from_json", async ({ page }) => {
  await open(
    page,
    marks(
      SEND,
      mark("highlight", 100, 120, 200, 40),
      mark("note", 600, 400, 80, 32, "Press Send when the mail is ready"),
      mark("steps", 900, 200, 60, 30, "", 1),
      mark("steps", 900, 300, 60, 30, "", 2),
    ),
  );
  // A highlight rings its rectangle: the ring sits just outside it.
  const ring = await page.locator('[data-mark="highlight"]').boundingBox();
  expect(ring).not.toBeNull();
  expect(ring!.x).toBeLessThanOrEqual(100);
  expect(ring!.y).toBeLessThanOrEqual(120);
  expect(ring!.x + ring!.width).toBeGreaterThanOrEqual(300);
  expect(ring!.y + ring!.height).toBeGreaterThanOrEqual(160);
  expect(ring!.width).toBeLessThan(240);

  // An arrow points at its rectangle from outside it: its tip touches the
  // rectangle and the rest of it is off the control.
  const arrow = page.locator('[data-mark="arrow"]');
  await expect(arrow).toHaveCount(1);
  const tip = await arrow.getAttribute("data-tip");
  expect(tip).not.toBeNull();
  const [tx, ty] = tip!.split(",").map(Number);
  expect(tx).toBeGreaterThanOrEqual(600 - 1);
  expect(tx).toBeLessThanOrEqual(680 + 1);
  expect(ty).toBeGreaterThanOrEqual(400 - 1);
  expect(ty).toBeLessThanOrEqual(432 + 1);

  // A note is text near its rectangle, inside the screen.
  const note = page.getByText("Press Send when the mail is ready");
  await expect(note).toBeVisible();
  const nb = (await note.boundingBox())!;
  expect(nb.x).toBeGreaterThanOrEqual(0);
  expect(nb.x + nb.width).toBeLessThanOrEqual(1440);
  expect(Math.abs(nb.y - 432) < 120 || Math.abs(nb.y + nb.height - 400) < 120).toBe(true);

  // Steps are numbered.
  const steps = page.locator('[data-mark="steps"]');
  await expect(steps).toHaveCount(2);
  await expect(steps.nth(0)).toContainText("1");
  await expect(steps.nth(1)).toContainText("2");

  // A new list replaces the old one; an empty list clears.
  await emit(page, marks(mark("highlight", 10, 10, 50, 50)));
  await expect(page.locator("[data-mark]")).toHaveCount(1);
  await expect(page.getByText("Press Send when the mail is ready")).toHaveCount(0);
  await emit(page, marks());
  await expect(page.locator("[data-mark]")).toHaveCount(0);
});

test("notes_are_text_only", async ({ page }) => {
  const html = '<img src=x onerror="window.__hit=1"><b>bold</b> & <a href="https://example.com">a link</a>';
  await open(page, marks(mark("note", 200, 200, 100, 30, html)));
  await expect(page.getByText(html)).toBeVisible();
  // (The harness draws the wallpaper behind the page as an <img> of its own.)
  await expect(page.locator("#root img")).toHaveCount(0);
  await expect(page.locator("#root b")).toHaveCount(0);
  await expect(page.locator("#root a")).toHaveCount(0);
  expect(await page.evaluate(() => (window as unknown as { __hit?: number }).__hit)).toBeUndefined();
});

// Re-review: the page measures where it actually drew a note (shifted left
// near the right edge, taller with large text) and never shows one over a
// keep-clear rectangle (one of Plutos's own surfaces), before it is painted.
test("a note never covers a keep-clear rectangle", async ({ page }) => {
  const words = "Press Send when the mail is ready, then wait for the tick";
  // Near the right edge: the note is shifted left, under its target.
  await open(page, marksClear([{ x: 1150, y: 140, w: 100, h: 40 }], mark("note", 1400, 100, 30, 20, words)));
  await expect(page.locator('[data-mark="note"]')).toBeHidden();
  // Somewhere else, the same note shows.
  await emit(page, marksClear([{ x: 0, y: 800, w: 100, h: 40 }], mark("note", 1400, 100, 30, 20, words)));
  await expect(page.getByText(words)).toBeVisible();
  // Large text makes it taller: a card further down, clear of it at the
  // usual size, is reached and hides it.
  const below = { x: 1150, y: 300, w: 100, h: 40 };
  await emit(page, marksClear([below], mark("note", 1400, 100, 30, 20, words)));
  await expect(page.getByText(words)).toBeVisible();
  const short = (await page.getByText(words).boundingBox())!;
  expect(short.y + short.height).toBeLessThan(below.y);
  await emit(page, { event: "a11y", data: { high_contrast: false, reduce_motion: false, text_scale: 3 } } as Event);
  await expect.poll(() => page.evaluate(() => getComputedStyle(document.documentElement).fontSize)).toBe("48px");
  await expect(page.locator('[data-mark="note"]')).toBeHidden();
  // Other marks are the host's to keep clear; the page draws them as sent.
  await emit(page, marksClear([below], mark("highlight", 100, 100, 30, 20)));
  await expect(page.locator('[data-mark="highlight"]')).toBeVisible();
});

test("the layer never takes a click", async ({ page }) => {
  await open(page, marks(SEND, mark("note", 600, 400, 80, 32, "Here")));
  // The page asks for no clickable area at all, ever.
  const sent = (await rawCalls(page)).filter((c) => c.call === "surface_set_input_rects");
  for (const c of sent) {
    if (c.call !== "surface_set_input_rects") throw new Error("unreachable");
    expect(c.args.rects).toEqual([]);
  }
  // And nothing on it is a target: a click goes through every mark.
  const targets = await page.evaluate(() =>
    [...document.querySelectorAll("#root, #root *")].filter((e) => getComputedStyle(e).pointerEvents !== "none").length,
  );
  expect(targets).toBe(0);
  // Nothing on it can take the keyboard.
  const focusable = await page.evaluate(
    () => document.querySelectorAll("#root a, #root button, #root input, #root [tabindex]").length,
  );
  expect(focusable).toBe(0);
});

test("reduced motion keeps every mark still", async ({ page }) => {
  await mount(page, "teach", [a11y(false, true), marks(SEND, mark("highlight", 100, 100, 50, 50))], { motion: true });
  await expect(page.locator('[data-mark="arrow"]')).toHaveCount(1);
  const running = await page.evaluate(
    () => document.getAnimations().filter((a) => a.playState === "running" && (a.effect?.getTiming().iterations ?? 1) > 1).length,
  );
  expect(running).toBe(0);
  // Without it, the arrow nudges toward its target.
  await emit(page, a11y(false, false), marks(SEND));
  await expect
    .poll(() => page.evaluate(() => document.getAnimations().filter((a) => a.playState === "running").length))
    .toBeGreaterThan(0);
});

test("high contrast draws the marks in solid colours", async ({ page }) => {
  await open(page, marks(mark("highlight", 100, 100, 50, 50), mark("note", 300, 300, 50, 20, "Here")));
  const plain = await page.locator('[data-mark="highlight"]').evaluate((e) => getComputedStyle(e).borderTopWidth);
  await emit(page, a11y(true, false));
  await expect(page.locator("html")).toHaveAttribute("data-hc", "");
  const hc = await page.locator('[data-mark="highlight"]').evaluate((e) => getComputedStyle(e).borderTopWidth);
  expect(parseFloat(hc)).toBeGreaterThan(parseFloat(plain));
  const noteBg = await page.locator('[data-mark="note"]').evaluate((e) => getComputedStyle(e).backgroundColor);
  // Solid: no see-through tint behind the words.
  expect(noteBg).toMatch(/^rgb\(/);
});
