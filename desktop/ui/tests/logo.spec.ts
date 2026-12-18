// The Plutos logo and its motion (src/lib/components/Logo.tsx, logo.css): it
// writes itself once in 1.5 s where it plays (greeter, first run, About),
// rests everywhere else, writes itself again and again while the assistant
// works ("thinking"), and with reduced motion it is the finished logo, still.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import { emit, mount } from "./harness";

const TOKENS = readFileSync(join(resolve(import.meta.dirname, ".."), "src/lib/tokens.css"), "utf8");
const tokenMs = (name: string) => Number.parseFloat(new RegExp(`--${name}:\\s*([^;]+);`).exec(TOKENS)![1]!);

const A11Y = (reduce: boolean): Event => ({
  event: "a11y",
  data: { high_contrast: false, reduce_motion: reduce, text_scale: 1 },
});

const open = async (page: Page, reduce = false) => {
  await mount(page, "greeter", [A11Y(reduce)], { motion: true });
  await expect(page.locator(".brand .logo").first()).toBeVisible();
};

const anim = (page: Page, selector: string) =>
  page.locator(selector).first().evaluate((el) => {
    const s = getComputedStyle(el);
    return { name: s.animationName, duration: s.animationDuration, count: s.animationIterationCount, transform: s.transform };
  });

const offset = (page: Page, selector: string) =>
  page.locator(selector).first().evaluate((el) => Number.parseFloat(getComputedStyle(el).strokeDashoffset));

test("the greeter's logo writes itself once, in the token's 1.5 s, and holds", async ({ page }) => {
  await open(page);
  const stem = await anim(page, ".brand .logo .wr-stem");
  expect(stem).toMatchObject({ name: "logo-build-stem", count: "1", duration: `${tokenMs("dur-logo-build") / 1000}s` });
  expect(tokenMs("dur-logo-build")).toBeLessThanOrEqual(1600);
  // Every piece has finished within three seconds, with the whole p drawn.
  await page.waitForFunction(() => document.getAnimations().every((a) => a.playState === "finished"), undefined, { timeout: 3000 });
  expect(await offset(page, ".brand .logo .wr-stem")).toBe(0);
  expect(await offset(page, ".brand .logo .wr-bowl")).toBe(25);
  // The p is the first letter; five more follow, all in.
  const letters = page.locator(".brand .logo-word span");
  await expect(letters).toHaveText(["l", "u", "t", "o", "s"]);
  for (const l of await letters.all()) await expect(l).toHaveCSS("opacity", "1");
});

test("the logo only moves its stroke, opacity, scale and translate", async ({ page }) => {
  await open(page);
  const props = await page.evaluate(() =>
    document
      .getAnimations()
      .filter((a) => (a as CSSAnimation).animationName.startsWith("logo-"))
      .flatMap((a) => (a.effect as KeyframeEffect).getKeyframes().flatMap((k) => Object.keys(k)))
      .filter((k) => !["offset", "easing", "composite", "computedOffset"].includes(k)),
  );
  expect(new Set(props)).toEqual(new Set(["strokeDashoffset", "scale", "opacity", "translate"]));
});

test("with reduced motion the logo shows its finished frame and nothing plays", async ({ page }) => {
  await open(page, true);
  for (const part of [".wr-stem", ".wr-bowl", ".ht"]) expect((await anim(page, `.brand .logo ${part}`)).name, part).toBe("none");
  expect(await offset(page, ".brand .logo .wr-stem")).toBe(0);
  expect(await offset(page, ".brand .logo .wr-bowl")).toBe(25);
  expect(await anim(page, ".brand .logo-word span")).toMatchObject({ name: "none" });
  await expect(page.locator(".brand .logo-word span").first()).toHaveCSS("opacity", "1");
});

test("thinking: the p writes itself and the heart beats, forever; reduced motion shows it whole and still", async ({ page }) => {
  const bar: Event = { event: "cc_bar", data: { kind: "working", text: "Plutos is using your computer", step: "Opening Files" } };
  await mount(page, "ccbar", [A11Y(false), bar], { motion: true });
  const logo = page.locator(".logo.think");
  await expect(logo).toBeVisible();
  for (const [part, name] of [[".wr-stem", "logo-write-stem"], [".wr-bowl", "logo-write-bowl"], [".ht", "logo-beat"]] as const) {
    expect(await anim(page, `.logo.think ${part}`)).toMatchObject({ name, count: "infinite", duration: `${tokenMs("dur-logo-write") / 1000}s` });
  }
  // Never empty: a faint p stays behind the stroke. No moon, at rest or working.
  await expect(logo.locator(".rest")).toHaveCSS("opacity", "0.2");
  await expect(page.locator(".logo .mn")).toHaveCount(0);
  await emit(page, A11Y(true));
  for (const part of [".wr-stem", ".wr-bowl", ".ht"]) expect((await anim(page, `.logo.think ${part}`)).name, part).toBe("none");
  expect(await offset(page, ".logo.think .wr-stem")).toBe(0);
  expect(await offset(page, ".logo.think .wr-bowl")).toBe(25);
});

test("the logo is named once, and the lock screen's rests", async ({ page }) => {
  await open(page);
  await expect(page.getByRole("img", { name: "Plutos" })).toHaveCount(1);
  await page.goto("about:blank");
  await mount(page, "lock", [{ event: "lock_view", data: { time: "10:42", date: "Friday 27 November", cards: [], held: null } }], { motion: true });
  await expect(page.locator(".brand .logo-lockup")).toBeVisible();
  expect(await anim(page, ".brand .logo .ht")).toMatchObject({ name: "none" });
  await expect(page.locator(".brand .logo .wr")).toHaveCount(0);
});
