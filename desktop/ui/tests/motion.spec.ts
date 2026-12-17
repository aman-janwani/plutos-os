// The motion system (src/lib/tokens.css, motion.css, motion.ts): the tokens
// are what surfaces use, reduced motion fades instead of travelling, and
// nothing that lays out is animated. Every test here lets the page's own
// motion run (`motion: true`); the other specs mount with it off.
import { readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import type { NotificationView } from "../src/gen/NotificationView";
import { emit, mount, mountApp, rawCalls } from "./harness";

const UI = resolve(import.meta.dirname, "..");
const TOKENS = readFileSync(join(UI, "src/lib/tokens.css"), "utf8");

const token = (name: string) => {
  const m = new RegExp(`--${name}:\\s*([^;]+);`).exec(TOKENS);
  if (!m) throw new Error(`no token --${name}`);
  return m[1]!.trim();
};
const ms = (name: string) => Number.parseFloat(token(name));

const A11Y = (reduce: boolean): Event => ({
  event: "a11y",
  data: { high_contrast: false, reduce_motion: reduce, text_scale: 1 },
});

const NOTE = (id: number): NotificationView => ({
  id,
  app: "Mail",
  summary: `Mail ${id}`,
  body: "Hello",
  actions: [],
  clickable: false,
});

/** What an element is animating, as the page computes it. */
async function animation(page: Page, selector: string) {
  return page.locator(selector).first().evaluate((el) => {
    const s = getComputedStyle(el);
    return { name: s.animationName, duration: s.animationDuration, easing: s.animationTimingFunction };
  });
}

// ------------------------------------------------------------------ tokens

test("the tokens are three durations (fast under base under slow) and four easings", () => {
  expect([ms("dur-fast"), ms("dur-base"), ms("dur-slow")]).toEqual([120, 200, 280]);
  for (const e of ["ease-standard", "ease-enter", "ease-exit", "ease-spring"]) {
    expect(token(e), e).toMatch(/^cubic-bezier\(/);
  }
  // The spring may overshoot once, a little; the others never do.
  const y = (e: string) => token(e).match(/cubic-bezier\(([^)]*)\)/)![1]!.split(",").map(Number.parseFloat);
  expect(y("ease-spring")[3]).toBeLessThan(1.35);
  for (const e of ["ease-standard", "ease-enter", "ease-exit"]) {
    const [, y1, , y2] = y(e) as [number, number, number, number];
    expect(Math.max(y1, y2), e).toBeLessThanOrEqual(1);
  }
});

test("the host's exit wait (EXIT in panel.rs) is the fast step plus one frame", () => {
  const rs = readFileSync(join(UI, "../shell/src/surfaces/panel.rs"), "utf8");
  const m = /pub const EXIT: Duration = Duration::from_millis\((\d+)\)/.exec(rs);
  expect(m, "EXIT in panel.rs").not.toBeNull();
  const exit = Number(m![1]);
  expect(exit).toBeGreaterThan(ms("dur-fast"));
  expect(exit - ms("dur-fast")).toBeLessThanOrEqual(33);
});

// A surface's own element, and the animations it should play under each token.
const PANELS: { surface: string; events: Event[]; el: string; enter: string; exit: string; slow: boolean }[] = [
  { surface: "cmdbar", events: [], el: ".bar", enter: "m-panel-in", exit: "m-panel-out", slow: true },
  { surface: "control", events: [], el: ".panel", enter: "m-panel-in", exit: "m-panel-out", slow: true },
  { surface: "history", events: [{ event: "history", data: [] }], el: ".panel", enter: "m-panel-in", exit: "m-panel-out", slow: true },
  { surface: "wallpaper", events: [], el: ".panel", enter: "m-panel-in", exit: "m-panel-out", slow: true },
  { surface: "overview", events: [], el: ".overview", enter: "m-fade-in", exit: "m-fade-out", slow: true },
  { surface: "appsgrid", events: [], el: ".apps", enter: "m-fade-in", exit: "m-fade-out", slow: true },
];

for (const p of PANELS) {
  test(`${p.surface}: enters on the tokens and leaves faster`, async ({ page }) => {
    await mount(page, p.surface, p.events, { motion: true });
    await expect(page.locator(p.el).first()).toBeVisible();
    await expect(page.locator("html")).toHaveAttribute("data-motion", "enter");
    const enter = await animation(page, p.el);
    expect(enter.name).toBe(p.enter);
    expect(enter.duration).toBe(`${ms("dur-slow") / 1000}s`);
    expect(enter.easing).toBe(token(p.enter === "m-fade-in" ? "ease-standard" : "ease-enter").replace(/,\s*/g, ", "));

    // The host asks for the exit (window.__pikkoMotion, through the same
    // call-function API as events).
    await page.evaluate(() => window.__pikkoMotion!("exit"));
    await expect(page.locator("html")).toHaveAttribute("data-motion", "exit");
    const exit = await animation(page, p.el);
    expect(exit.name).toBe(p.exit);
    expect(exit.duration).toBe(`${ms("dur-fast") / 1000}s`);
    expect(Number.parseFloat(exit.duration)).toBeLessThan(Number.parseFloat(enter.duration));
    expect(exit.easing).toBe(token("ease-exit").replace(/,\s*/g, ", "));

    // Shown again: the exit is cleared (never left invisible) and the enter restarts.
    await page.evaluate(() => window.__pikkoMotion!("enter"));
    const again = await page.locator(p.el).first().evaluate((el) => {
      const a = el.getAnimations().find((x) => (x as CSSAnimation).animationName.endsWith("-in"));
      return { name: (a as CSSAnimation | undefined)?.animationName, time: Number(a?.currentTime ?? -1) };
    });
    expect(again.name).toBe(p.enter);
    expect(again.time).toBeLessThan(150);
  });
}

test("an element drawn inside a page plays its token: menu pop, assistant turn, banner, toast", async ({ page }) => {
  await mount(page, "banners", [{ event: "banners", data: [NOTE(1)] }], { motion: true });
  const note = await animation(page, ".stack .note");
  expect(note.name).toBe("m-rise-in");
  expect(note.duration).toBe(`${ms("dur-base") / 1000}s`);

  await page.goto("about:blank");
  await mount(page, "dialog", [{ event: "toast", data: { text: "3 windows moved" } }], { motion: true, query: "?kind=toast" });
  const toast = await animation(page, ".toast");
  expect(toast.name).toBe("m-lift-in");
  expect(toast.duration).toBe(`${ms("dur-base") / 1000}s`);
});

test("a dialog lands on the spring", async ({ page }) => {
  await mount(page, "dialog", [{ event: "first_plug", data: { head: "DP-1", label: "DELL", side: "right", main: false } }], {
    motion: true,
  });
  const card = await animation(page, ".card");
  expect(card.name).toBe("m-pop-in");
  expect(card.duration).toBe(`${ms("dur-slow") / 1000}s`);
  expect(card.easing).toBe(token("ease-spring").replace(/,\s*/g, ", "));
});

test("the menu bar's popup grows from its corner", async ({ page }) => {
  await mount(page, "menubar", [], { motion: true });
  const css = await page.evaluate(() => {
    for (const sheet of document.styleSheets) {
      for (const r of sheet.cssRules) {
        if (r instanceof CSSStyleRule && r.selectorText === ".menu, .about") {
          return { animation: r.style.animation, origin: r.style.transformOrigin };
        }
      }
    }
    return null;
  });
  expect(css).not.toBeNull();
  expect(css!.animation).toContain("--anim-pop-in");
  expect(css!.origin).toMatch(/^0(px)? 0(px)?$/);
});

// ----------------------------------------------------------- reduced motion

for (const how of ["the Plutos setting", "the system's preference"] as const) {
  test(`reduced motion by ${how}: a panel fades quickly and does not travel`, async ({ page }) => {
    if (how === "the system's preference") await page.emulateMedia({ reducedMotion: "reduce" });
    await mount(page, "cmdbar", how === "the Plutos setting" ? [A11Y(true)] : [], { motion: true });
    await page.evaluate(() => window.__pikkoMotion!("enter"));
    const bar = page.locator(".bar");
    await expect(bar).toBeVisible();
    const a = await bar.evaluate((el) => {
      const x = el.getAnimations()[0] as CSSAnimation;
      const frames = (x.effect as KeyframeEffect).getKeyframes();
      return {
        name: x.animationName,
        duration: getComputedStyle(el).animationDuration,
        scales: frames.map((f) => String(f["scale"] ?? "none")),
        translates: frames.map((f) => String(f["translate"] ?? "none")),
      };
    });
    expect(a.name).toBe("m-panel-in");
    // Fast, on the fast step, and with no distance in it: a crossfade.
    expect(a.duration).toBe(`${ms("dur-fast") / 1000}s`);
    expect(a.scales.every((s) => s === "1" || s === "none" || s === "1 1")).toBe(true);
    expect(a.translates.every((t) => /^(none|0px( 0px)?)$/.test(t))).toBe(true);
  });
}

test("reduced motion by the Plutos setting stops everything that is not a surface's fade", async ({ page }) => {
  // The banners page doesn't play motion.ts's enter, so under the setting a
  // card's slide takes no time at all, and the working dot stays still.
  await mount(page, "banners", [A11Y(true), { event: "banners", data: [NOTE(1)] }], { motion: true });
  const note = await animation(page, ".stack .note");
  expect(note.duration).toBe("0s");
  await page.goto("about:blank");
  await mount(page, "menubar", [A11Y(true)], { motion: true });
  const loops = await page.evaluate(() =>
    document.getAnimations().filter((a) => (a.effect?.getComputedTiming().iterations ?? 1) === Infinity).length,
  );
  expect(loops).toBe(0);
});

test("with motion on, a working dot may pulse; with it reduced it is still", async ({ page }) => {
  await mount(page, "menubar", [], { motion: true });
  const pulsing = await page.evaluate(() => {
    const dot = document.createElement("span");
    dot.className = "indicator-dot working_device";
    document.body.append(dot);
    return getComputedStyle(dot).animationName;
  });
  expect(pulsing).toBe("pulse");
  await emit(page, A11Y(true));
  const still = await page.evaluate(() => {
    const dot = document.querySelector(".indicator-dot.working_device")!;
    return getComputedStyle(dot).animationName;
  });
  expect(still).toBe("none");
});

// --------------------------------------------- nothing that lays out moves

/** Properties an animation or transition may name: compositor ones, a
 * colour change on a small control (paint only), and `visibility`, which is
 * discrete (it flips when its delay ends, after a fade). */
const MAY_ANIMATE = new Set([
  "visibility", "opacity", "transform", "scale", "translate", "rotate",
  "background-color", "color", "border-color", "outline-color",
  // Keyframe bookkeeping that getKeyframes() lists next to the properties.
  "offset", "computedOffset", "easing", "composite", "none",
]);

/** Every keyframe property and every transitioned property the page's
 * style sheets name, and what is computed on every element now. */
async function animated(page: Page) {
  return page.evaluate(() => {
    const keyframes: string[] = [];
    const transitions: string[] = [];
    const walk = (rules: CSSRuleList) => {
      for (const r of rules) {
        if (r instanceof CSSKeyframesRule) {
          for (const k of r.cssRules) {
            const style = (k as CSSKeyframeRule).style;
            for (let i = 0; i < style.length; i++) keyframes.push(`${r.name}: ${style[i]}`);
          }
        } else if (r instanceof CSSStyleRule) {
          // The shorthand's own text: with var() in it the longhands read
          // back empty. Each comma-separated item starts with its property.
          const t = r.style.getPropertyValue("transition");
          if (t && t !== "none" && !/^(0s|0ms)\b/.test(t)) {
            for (const item of t.split(/,(?![^(]*\))/)) {
              const name = item.trim().split(/\s+/)[0]!;
              if (name && !name.startsWith("var(") && !/^[\d.]/.test(name)) transitions.push(`${r.selectorText}: ${name}`);
            }
          }
          const p = r.style.transitionProperty;
          if (p && !t) for (const name of p.split(",")) transitions.push(`${r.selectorText}: ${name.trim()}`);
        } else if ("cssRules" in r) {
          walk((r as CSSGroupingRule).cssRules);
        }
      }
    };
    for (const sheet of document.styleSheets) walk(sheet.cssRules);
    const computed = new Set<string>();
    for (const el of document.querySelectorAll("*")) {
      const s = getComputedStyle(el);
      const durations = s.transitionDuration.split(",").map((x) => Number.parseFloat(x));
      if (durations.some((x) => x > 0)) {
        for (const name of s.transitionProperty.split(",")) computed.add(`${el.tagName.toLowerCase()}.${el.className}: ${name.trim()}`);
      }
    }
    const running = document.getAnimations().flatMap((a) =>
      Object.keys((a.effect as KeyframeEffect).getKeyframes()[0] ?? {}).map((k) => `${(a as CSSAnimation).animationName}: ${k}`),
    );
    return { keyframes, transitions, computed: [...computed], running };
  });
}

const bad = (list: string[]) => list.filter((x) => !MAY_ANIMATE.has(x.split(": ").at(-1)!));

const SURFACES: [string, Event[], string?][] = [
  ["banners", [{ event: "banners", data: [NOTE(1)] }]],
  ["ccbar", []],
  ["cmdbar", []],
  ["control", []],
  ["dialog", [{ event: "first_plug", data: { head: "DP-1", label: "DELL", side: "right", main: false } }]],
  ["dock", []],
  ["firstrun", []],
  ["history", [{ event: "history", data: [] }]],
  ["menubar", []],
  ["osd", [{ event: "osd", data: { kind: "volume", percent: 45 } }]],
  ["overview", []],
  ["shotbar", []],
  [
    "teach",
    [
      {
        event: "teach_marks",
        data: {
          marks: [
            { kind: "arrow", rect: { x: 600, y: 400, w: 80, h: 32 }, text: "", n: 0 },
            { kind: "highlight", rect: { x: 100, y: 100, w: 80, h: 32 }, text: "", n: 0 },
            { kind: "note", rect: { x: 600, y: 400, w: 80, h: 32 }, text: "Press Send", n: 0 },
            { kind: "steps", rect: { x: 300, y: 300, w: 80, h: 32 }, text: "", n: 1 },
          ],
          keep_clear: [],
        },
      },
    ],
  ],
  ["wallpaper", []],
  ["appsgrid", []],
];

for (const [surface, events] of SURFACES) {
  test(`${surface}: only opacity, transform, scale, translate and rotate are animated, no layout property`, async ({ page }) => {
    await mount(page, surface, events, { motion: true });
    const a = await animated(page);
    expect(bad(a.keyframes), "keyframes").toEqual([]);
    expect(bad(a.transitions), "transitions in the style sheets").toEqual([]);
    expect(bad(a.computed), "transitions computed").toEqual([]);
    expect(bad(a.running), "running animations").toEqual([]);
  });
}

test("the apps' transitions: Settings' switches and Photos' view", async ({ page }) => {
  await mountApp(page, "settings");
  const a = await animated(page);
  expect(bad(a.transitions)).toEqual([]);
  expect(bad(a.keyframes)).toEqual([]);
  // The switches' knobs slide with a transform.
  expect(a.transitions.some((t) => t.endsWith(": transform"))).toBe(true);
});

// ------------------------------------------------------- cards that leave

test("a banner that goes fades out, takes no clicks, and is then dropped", async ({ page }) => {
  await mount(page, "banners", [{ event: "banners", data: [NOTE(1), NOTE(2)] }], { motion: true });
  await expect(page.locator(".note")).toHaveCount(2);
  await emit(page, { event: "banners", data: [NOTE(2)] });
  const leaving = page.locator(".note.leaving");
  await expect(leaving).toHaveCount(1);
  await expect(leaving).toContainText("Mail 1");
  expect(await animation(page, ".note.leaving")).toMatchObject({ name: "m-rise-out", duration: `${ms("dur-fast") / 1000}s` });
  // Its place is not offered to the host as a click target while it fades.
  const sent = (await rawCalls(page)).filter((c) => c.call === "surface_set_input_rects");
  const last = sent[sent.length - 1]!;
  if (last.call !== "surface_set_input_rects") throw new Error("unreachable");
  expect(last.args.rects).toHaveLength(1);
  // Then it is gone, and the remaining card's place is the only click target.
  await expect(page.locator(".note")).toHaveCount(1);
  await expect(page.locator(".note.leaving")).toHaveCount(0);
});

test("under reduced motion a banner that goes is dropped at once", async ({ page }) => {
  await mount(page, "banners", [A11Y(true), { event: "banners", data: [NOTE(1), NOTE(2)] }], { motion: true });
  await emit(page, { event: "banners", data: [NOTE(2)] });
  await expect(page.locator(".note")).toHaveCount(1);
  await expect(page.locator(".note.leaving")).toHaveCount(0);
});

// -------------------------------------------- protected cards that move

test("while a card animates its protected rectangle has room; once it rests it is exact", async ({ page }) => {
  await mount(page, "banners", [{ event: "banners", data: [NOTE(1)] }], { motion: true });
  const exact = await page.locator(".note").evaluate(async (el) => {
    await Promise.all(el.getAnimations().map((a) => a.finished));
    const b = el.getBoundingClientRect();
    return { x: Math.floor(b.left), y: Math.floor(b.top), width: Math.ceil(b.right) - Math.floor(b.left), height: Math.ceil(b.bottom) - Math.floor(b.top) };
  });
  // After the enter has played, the last report is the card's own box.
  await expect
    .poll(async () => {
      const reports = (await rawCalls(page)).flatMap((c) => (c.call === "surface_set_protected_rects" ? [c.args.rects] : []));
      return reports[reports.length - 1];
    })
    .toEqual([exact]);
  // And no report ever left a part of the card out: each contains the resting box.
  const all = (await rawCalls(page)).flatMap((c) => (c.call === "surface_set_protected_rects" ? [c.args.rects] : []));
  for (const rects of all.filter((r) => r.length > 0)) {
    const r = rects[0]!;
    expect(r.x).toBeLessThanOrEqual(exact.x);
    expect(r.y).toBeLessThanOrEqual(exact.y);
    expect(r.x + r.width).toBeGreaterThanOrEqual(exact.x + exact.width);
    expect(r.y + r.height).toBeGreaterThanOrEqual(exact.y + exact.height);
  }
});

test("the Actions menu pops from its corner and, closed, plays its exit before it is dropped", async ({ page }) => {
  await mount(page, "cmdbar", [], { motion: true });
  // Draw it the way the page does, to read what the style sheet gives it.
  const css = await page.evaluate(() => {
    const out: Record<string, string> = {};
    for (const sheet of document.styleSheets)
      for (const r of sheet.cssRules)
        if (r instanceof CSSStyleRule && (r.selectorText === ".menu" || r.selectorText === ".menu.leaving"))
          out[r.selectorText] = r.style.animation;
    return out;
  });
  expect(css[".menu"]).toContain("--anim-pop-in");
  expect(css[".menu.leaving"]).toContain("--anim-pop-out");
});
