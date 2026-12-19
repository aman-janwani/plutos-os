// Type: the rules the scale in src/lib/tokens.css sets, checked on the pages
// as drawn (computed styles), plus goldens of two pages whose type matters
// most: Settings (the Wi-Fi page) and first run.
//   - every text size is one of the seven steps (or the lock/greeter clock);
//   - Unbounded only in the logo;
//   - weights are 300 (the clocks), 400, 500, 600 or 700 (800 only for the
//     logo's wordmark);
//   - IBM Plex Mono only where there is code or typed text to line up;
//   - the page turns Inter 4's features on, and --text-scale moves every step.
import { expect, test, type Page } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import type { FirstRunView } from "../src/gen/FirstRunView";
import { clockWith } from "./clock-view";
import { emitApp, mount, mountApp } from "./harness";

const STEPS_PX = [12, 13, 14, 17, 20, 28, 34];
const WEIGHTS = [300, 400, 500, 600, 700, 800];
// Where mono is right: code and text previews, formulas, typed keys.
const CODE = ".p-text, .pane-body, .editor textarea, .formula-input, .input-keys, pre, code, textarea, .text";

interface Offender {
  where: string;
  why: string;
}

/** Every element that draws text, checked against the rules. `also` has the sizes a page has for a
 * reason of its own. */
function audit(page: Page, scale = 1, also: number[] = []): Promise<Offender[]> {
  return page.evaluate(
    ({ steps, weights, code, scale }) => {
      const out: { where: string; why: string }[] = [];
      const name = (el: Element) => el.tagName.toLowerCase() + (el.className && typeof el.className === "string" ? "." + el.className.trim().replace(/\s+/g, ".") : "");
      for (const el of document.body.querySelectorAll("*")) {
        const own = [...el.childNodes].some((n) => n.nodeType === Node.TEXT_NODE && (n.textContent ?? "").trim() !== "");
        const field = el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement;
        if (!own && !field) continue;
        if (el.closest(".logo-word")) continue; // drawn to the mark's size
        const cs = getComputedStyle(el);
        const px = parseFloat(cs.fontSize) / scale;
        const first = cs.fontFamily.split(",")[0]!.replace(/["']/g, "").trim();
        if (!steps.some((s: number) => Math.abs(s - px) < 0.05) && px < 100) out.push({ where: name(el), why: `size ${px}px is not a step` });
        if (!weights.includes(Number(cs.fontWeight))) out.push({ where: name(el), why: `weight ${cs.fontWeight}` });
        if (/^Unbounded/.test(first) && px < 19.95) out.push({ where: name(el), why: `Unbounded at ${px}px` });
        if (/Plex Mono|monospace/.test(first) && !el.matches(code)) out.push({ where: name(el), why: "mono outside code" });
      }
      return out;
    },
    { steps: [...STEPS_PX, ...also], weights: WEIGHTS, code: CODE, scale },
  );
}

const firstRun = (): Event => {
  const data: FirstRunView = {
    step: "where",
    steps: ["where", "model", "privacy"],
    index: 0,
    places: "device_and_cloud",
    key_saved: false,
    cap_usd: null,
    model_note: "",
    location: null,
    time_zone: "Asia/Kolkata",
    importer: false,
    bring: { state: "idle", bundles: [], locked: 0, done_files: 0, total_files: 0, renamed: 0, left_out: 0, words: null },
    error: null,
  };
  return { event: "first_run", data } as Event;
};

const WIFI = {
  has_wifi: true,
  enabled: true,
  switched_off: false,
  networks: [
    { token: "n1", ssid: "Home", strength: 80, secure: true, active: true, saved: true, metered: false },
    { token: "n2", ssid: "Café", strength: 40, secure: false, active: false, saved: false, metered: false },
  ],
  saved: [{ token: "s1", name: "Office", on: false, metered: false }],
  hotspot_on: false,
};
const SETTINGS = { net_wired_list: [], net_vpn_list: [], net_proxy_get: { kind: "none" }, net_wifi_list: WIFI };

test("the page turns Inter 4's features on, and digits line up where they change", async ({ page }) => {
  await mountApp(page, "calculator");
  const html = await page.evaluate(() => {
    const cs = getComputedStyle(document.body);
    return { features: cs.fontFeatureSettings, optical: cs.fontOpticalSizing, kerning: cs.fontKerning, family: cs.fontFamily };
  });
  expect(html.features).toContain("ss03");
  expect(html.features).toContain("calt");
  expect(html.optical).toBe("auto");
  expect(html.kerning).toBe("normal");
  expect(html.family.startsWith("Inter")).toBe(true);
  const answer = await page.locator(".answer").first().evaluate((el) => getComputedStyle(el).fontVariantNumeric);
  expect(answer).toContain("tabular-nums");
});

test("--text-scale moves every step together", async ({ page }) => {
  await mountApp(page, "calculator");
  await page.evaluate(() => document.documentElement.style.setProperty("--text-scale", "1.25"));
  expect(await audit(page, 1.25)).toEqual([]);
  const body = await page.evaluate(() => getComputedStyle(document.body).fontSize);
  expect(body).toBe("17.5px");
});

test("calculator: sizes, weights, fonts", async ({ page }) => {
  await mountApp(page, "calculator");
  expect(await audit(page)).toEqual([]);
});

test("settings: sizes, weights, fonts", async ({ page }) => {
  await mountApp(page, "settings", { page: "wifi", replies: SETTINGS });
  await expect(page.getByRole("list", { name: "Wi-Fi networks" })).toBeVisible();
  expect(await audit(page)).toEqual([]);
});

test("clock: sizes, weights, fonts", async ({ page }) => {
  await mountApp(page, "clock", { clock: clockWith() });
  // The time itself, and the one that is being set.
  const own = [72, 40];
  expect(await audit(page, 1, own)).toEqual([]);
  for (const item of ["file.new_alarm", "view.stopwatch", "view.world"]) {
    await emitApp(page, { event: "menu", data: { item } });
    await expect(page.getByRole(item === "file.new_alarm" ? "form" : "list").first()).toBeVisible();
    expect(await audit(page, 1, own)).toEqual([]);
  }
});

test("Apps grid and command bar: sizes, weights, fonts", async ({ page }) => {
  await mount(page, "appsgrid");
  expect(await audit(page)).toEqual([]);
  await mount(page, "cmdbar", [{ event: "results", data: { items: [], groups: [], selected: 0 } } as unknown as Event]);
  expect(await audit(page)).toEqual([]);
});

test("Apps side panel and its card: sizes, weights, fonts", async ({ page }) => {
  const app = (n: string) => ({ desktop_id: `org.pikkoos.${n}.desktop`, name: n, pinned: false, kind: "builtin" as const });
  await mount(page, "appsgrid", [{ event: "apps_grid", data: { builtin: ["Files", "Calculator", "Clock"].map(app), made: [], web: [], can_make: false, store: true } }], { query: "?side=1" });
  await page.locator(".side-row", { hasText: "Calculator" }).hover();
  await expect(page.locator(".side-card")).toBeVisible();
  expect(await audit(page)).toEqual([]);
  await page.getByRole("searchbox", { name: "Find an app" }).fill("ca");
  await expect(page.locator(".side-count")).toHaveText("1 app. Press Return to open Calculator.");
  expect(await audit(page)).toEqual([]);
});

test("first run: sizes, weights, fonts, and the body keeps to a readable line", async ({ page }) => {
  await mount(page, "firstrun", [firstRun()]);
  await expect(page.getByRole("heading", { name: "Where may Plutos's AI run?" })).toBeVisible();
  expect(await audit(page)).toEqual([]);
  const note = page.locator(".choice-note").first();
  // 65ch of 14px Inter is under 600px; the note never runs wider than a book's line.
  expect((await note.boundingBox())!.width).toBeLessThanOrEqual(600);
});

test("headings are Inter; Unbounded is only the logo's letters", async ({ page }) => {
  await mount(page, "firstrun", [firstRun()]);
  const title = page.getByRole("heading", { name: "Where may Plutos's AI run?" });
  await expect(title).toBeVisible();
  const family = (l: typeof title) => l.evaluate((el) => getComputedStyle(el).fontFamily);
  expect(await family(title)).toMatch(/^"?Inter/);
  const word = page.locator(".logo-word");
  expect(await family(word)).toMatch(/^"?Unbounded/);
  const others = await page.evaluate(() =>
    [...document.querySelectorAll("body *")].filter((el) => !el.closest(".logo-word") && getComputedStyle(el).fontFamily.includes("Unbounded")).length,
  );
  expect(others).toBe(0);
  // The font is there, and its one file draws every weight.
  const w = await word.evaluate((el) => {
    const width = (f: string, weight: string) => {
      const span = document.createElement("span");
      span.textContent = "plutos";
      span.style.cssText = `position:absolute;white-space:nowrap;font-size:40px;font-family:${f};font-weight:${weight}`;
      el.ownerDocument.body.append(span);
      const px = span.getBoundingClientRect().width;
      span.remove();
      return px;
    };
    return { w300: width("Unbounded", "300"), w500: width("Unbounded", "500"), inter: width("Inter", "500") };
  });
  expect(w.w300).toBeLessThan(w.w500 - 2);
  expect(w.w500).toBeGreaterThan(w.inter + 10);
});

test("golden settings-wifi", async ({ page }) => {
  await mountApp(page, "settings", { page: "wifi", replies: SETTINGS });
  await expect(page.getByRole("list", { name: "Wi-Fi networks" })).toBeVisible();
  await expect(page).toHaveScreenshot("settings-wifi.png");
});

test("golden firstrun-where", async ({ page }) => {
  await mount(page, "firstrun", [firstRun()]);
  await expect(page.getByRole("heading", { name: "Where may Plutos's AI run?" })).toBeVisible();
  await expect(page).toHaveScreenshot("firstrun-where.png");
});
