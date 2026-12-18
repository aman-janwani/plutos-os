// Things that animate in animate out too: the menu bar's app menus and
// keyboard layout picker, the Apps grid's remove question, and the dialog
// surface's card and toasts. A thing drawn inside a page (usePresence) is
// kept for its exit, plays it on the tokens (`--anim-*-out`: the fast step,
// the exit easing), takes no clicks meanwhile and is then removed. A window
// the host closes (the dialog surface) plays the same exit when the host
// asks for it (`window.__pikkoMotion("exit")`). Under reduced motion a thing
// inside a page is dropped at once; a window's exit is a plain fade.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import type { AppGridItem } from "../src/gen/AppGridItem";
import type { Event } from "../src/gen/Event";
import { mount } from "./harness";

const UI = resolve(import.meta.dirname, "..");
const TOKENS = readFileSync(join(UI, "src/lib/tokens.css"), "utf8");
const token = (name: string) => new RegExp(`--${name}:\\s*([^;]+);`).exec(TOKENS)![1]!.trim();
const FAST = `${Number.parseFloat(token("dur-fast")) / 1000}s`;
const EXIT_EASING = token("ease-exit").replace(/,\s*/g, ", ");

const A11Y = (reduce: boolean): Event => ({
  event: "a11y",
  data: { high_contrast: false, reduce_motion: reduce, text_scale: 1 },
});

/** What an element is animating, as the page computes it. */
async function animation(page: Page, selector: string) {
  return page.locator(selector).first().evaluate((el) => {
    const s = getComputedStyle(el);
    return { name: s.animationName, duration: s.animationDuration, easing: s.animationTimingFunction };
  });
}

/** The same for something that is leaving, noted the moment the page marks it: an exit is too short
 * to find it first and read it after, and a busy computer can draw it in one frame or none. Await
 * this before the thing is closed, and call what it gives back after. */
async function watchLeaving(page: Page, selector: string) {
  await page.evaluate((sel) => {
    const w = window as unknown as { __leaving?: object };
    delete w.__leaving;
    new MutationObserver((_, seen) => {
      const el = document.querySelector(sel);
      if (!el) return;
      seen.disconnect();
      const s = getComputedStyle(el);
      w.__leaving = { name: s.animationName, duration: s.animationDuration, easing: s.animationTimingFunction, inert: el.hasAttribute("inert") };
    }).observe(document.documentElement, { subtree: true, childList: true, attributes: true });
  }, selector);
  return async () => {
    const h = await page.waitForFunction(() => (window as unknown as { __leaving?: object }).__leaving);
    return (await h.jsonValue()) as { name: string; duration: string; easing: string; inert: boolean };
  };
}

const exitsOnTokens = (a: { name: string; duration: string; easing: string }, name: string) => {
  expect(a.name).toBe(name);
  expect(a.duration).toBe(FAST);
  expect(a.easing).toBe(EXIT_EASING);
};

// ------------------------------------------------------------ menu bar

const GROUPS = [
  {
    label: "File",
    items: [{ id: "new", label: "New", shortcut: null, enabled: true, checked: null, separator: false }],
  },
];
const APP_MENU: Event = { event: "app_menu", data: { app_id: "notes", groups: GROUPS } };
const LAYOUTS: Event = { event: "keyboard_layout", data: { names: ["us", "in"], labels: ["English", "Tamil"], current: 0 } };

test("an app's menu pops out when it closes, takes no clicks meanwhile, and is then removed", async ({ page }) => {
  await mount(page, "menubar", [APP_MENU], { motion: true });
  await page.getByRole("button", { name: "File" }).click();
  const menu = page.getByRole("menu", { name: "File" });
  await expect(menu).toBeVisible();
  const leaving = await watchLeaving(page, ".menu.app-menu.leaving");
  await page.keyboard.press("Escape");
  const seen = await leaving();
  exitsOnTokens(seen, "m-pop-out");
  expect(seen.inert).toBe(true);
  await expect(page.getByRole("menu", { name: "File" })).toHaveCount(0);
  await expect(page.locator(".menu")).toHaveCount(0);
});

test("the keyboard layout picker pops out when it closes, and is then removed", async ({ page }) => {
  await mount(page, "menubar", [LAYOUTS], { motion: true });
  await page.locator('[data-part="layout"]').click();
  await expect(page.getByRole("menu", { name: "Keyboard layout" })).toBeVisible();
  const leaving = await watchLeaving(page, ".menu.leaving");
  await page.keyboard.press("Escape");
  exitsOnTokens(await leaving(), "m-pop-out");
  await expect(page.locator(".menu")).toHaveCount(0);
});

test("under reduced motion an app's menu is dropped at once", async ({ page }) => {
  await mount(page, "menubar", [A11Y(true), APP_MENU], { motion: true });
  await page.getByRole("button", { name: "File" }).click();
  await expect(page.getByRole("menu", { name: "File" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator(".menu")).toHaveCount(0);
  await expect(page.locator(".menu.leaving")).toHaveCount(0);
});

// ------------------------------------------------------------ Apps grid

const MADE: AppGridItem = { desktop_id: "made-habits", name: "Habits", pinned: false, kind: "made" };
const GRID: Event = { event: "apps_grid", data: { builtin: [], made: [MADE], web: [], can_make: false, store: true } };

test("the remove question fades and shrinks out, takes no clicks, and is then removed", async ({ page }) => {
  await mount(page, "appsgrid", [GRID], { motion: true });
  // Remove shows on the tile's card while the tile is pointed at.
  await page.locator(".open", { hasText: "Habits" }).hover();
  await page.locator('[data-remove="made-habits"]').click();
  const ask = page.getByRole("alertdialog");
  await expect(ask).toBeVisible();
  // The exit is short, so everything is read in one go, in the first frame that has it.
  const leaving = page.waitForFunction(() => {
    const veil = document.querySelector(".veil.leaving");
    const card = veil?.querySelector(".ask");
    if (!veil || !card) return null;
    const of = (el: Element) => {
      const s = getComputedStyle(el);
      return { name: s.animationName, duration: s.animationDuration, easing: s.animationTimingFunction };
    };
    return { veil: of(veil), card: of(card), clicks: getComputedStyle(veil).pointerEvents };
  });
  await ask.getByRole("button", { name: "Not now" }).click();
  const seen = (await (await leaving).jsonValue())!;
  exitsOnTokens(seen.veil, "m-fade-out");
  exitsOnTokens(seen.card, "m-pop-out");
  expect(seen.clicks).toBe("none");
  await expect(page.locator(".veil")).toHaveCount(0);
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
});

test("under reduced motion the remove question is dropped at once", async ({ page }) => {
  await mount(page, "appsgrid", [A11Y(true), GRID], { motion: true });
  await page.locator(".open", { hasText: "Habits" }).hover();
  await page.locator('[data-remove="made-habits"]').click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Not now" }).click();
  await expect(page.locator(".veil")).toHaveCount(0);
  await expect(page.locator(".veil.leaving")).toHaveCount(0);
});

// ------------------------------------------------- dialogs and toasts

const PLUG: Event = { event: "first_plug", data: { head: "DP-1", label: "DELL", side: "right", main: false } };

const WINDOWS = [
  { name: "the first-plug card", events: [PLUG], query: "", el: ".card", exit: "m-pop-out" },
  { name: "the unplug toast", events: [{ event: "toast", data: { text: "3 windows moved" } } as Event], query: "?kind=toast", el: ".toast", exit: "m-lift-out" },
  { name: "the restart toast", events: [], query: "?kind=restart", el: ".toast.top", exit: "m-rise-out" },
  {
    name: "the card about what rings",
    surface: "ringing",
    events: [{ event: "ringing", data: { rings: [], missed: [{ id: 1, text: "You missed the 7:00 alarm." }] } } as Event],
    query: "",
    el: ".card",
    exit: "m-rise-out",
  },
];

for (const w of WINDOWS) {
  test(`${w.name} plays an exit when the host asks, on the tokens`, async ({ page }) => {
    await mount(page, w.surface ?? "dialog", w.events, { motion: true, query: w.query });
    await expect(page.locator(w.el)).toBeVisible();
    await page.evaluate(() => window.__pikkoMotion!("exit"));
    await expect(page.locator("html")).toHaveAttribute("data-motion", "exit");
    exitsOnTokens(await animation(page, w.el), w.exit);
    // It really runs, and ends invisible (the host closes the window then).
    const faded = await page.locator(w.el).evaluate(async (el) => {
      await Promise.all(el.getAnimations().map((a) => a.finished));
      return getComputedStyle(el).opacity;
    });
    expect(faded).toBe("0");
  });
}

test("under reduced motion a dialog's exit is a fade with no distance", async ({ page }) => {
  await mount(page, "dialog", [A11Y(true), PLUG], { motion: true });
  await expect(page.locator(".card")).toBeVisible();
  await page.evaluate(() => window.__pikkoMotion!("exit"));
  const a = await page.locator(".card").evaluate((el) => {
    const x = el.getAnimations()[0] as CSSAnimation;
    const frames = (x.effect as KeyframeEffect).getKeyframes();
    return {
      name: x.animationName,
      scales: frames.map((f) => String(f["scale"] ?? "none")),
      opacity: frames.map((f) => String(f["opacity"] ?? "")),
    };
  });
  expect(a.name).toBe("m-pop-out");
  expect(a.scales.every((s) => s === "1" || s === "none" || s === "1 1")).toBe(true);
  expect(a.opacity).toContain("0");
});
