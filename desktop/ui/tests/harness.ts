// Mounts a built surface (dist/<surface>/) the way the shell shows it, for
// Playwright: served from a local static server whose every response carries
// `Content-Security-Policy: default-src 'self'; connect-src 'none'` (the
// shell's own policy with 'self' for pikko:), with src/lib/mock-bridge.ts in
// place of the host and the sunrise wallpaper drawn behind at 1440x900.
import { createServer, type Server } from "node:http";
import { readFileSync, statSync } from "node:fs";
import { extname, join, normalize, resolve } from "node:path";
import type { AddressInfo } from "node:net";
import * as esbuild from "esbuild";
import type { Page } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import type { MockReply } from "../src/lib/mock-bridge";
import type { MockBook, MockFs, MockNote } from "../src/lib/mock-appbridge";
import type { MacCall } from "../src/gen/mac/MacCall";
import type { MacEvent } from "../src/gen/mac/MacEvent";
export type { MockApp, MockBook, MockFs, MockItem, MockNote } from "../src/lib/mock-appbridge";

const UI = resolve(import.meta.dirname, "..");
const DIST = join(UI, "dist");
const WALLPAPERS = resolve(UI, "../session/data/wallpapers");
const WALLPAPER = join(WALLPAPERS, "sunrise.svg");
// The host serves the bundled wallpapers to the picker as
// pikko://shell/wallpaper/thumbs/<name>.svg; so does the harness.
const THUMB = /^\/wallpaper\/thumbs\/(sunrise|dawn|night|monsoon)\.svg$/;
export const CSP = "default-src 'self'; connect-src 'none'";

const TYPES: Record<string, string> = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".css": "text/css",
  ".svg": "image/svg+xml",
  ".png": "image/png",
};

let server: Promise<string> | undefined;

/** The static server's base URL (one per worker). */
function serve(): Promise<string> {
  server ??= new Promise((done) => {
    const s: Server = createServer((req, res) => {
      const path = decodeURIComponent((req.url ?? "/").split("?")[0] ?? "/");
      let file: string | undefined;
      const thumb = THUMB.exec(path);
      if (path === "/__harness/wallpaper.svg") {
        file = WALLPAPER;
      } else if (thumb) {
        file = join(WALLPAPERS, `${thumb[1]}.svg`);
      } else {
        const p = normalize(join(DIST, path));
        if (p.startsWith(DIST + "/")) {
          file = p.endsWith("/") ? join(p, "index.html") : p;
        }
      }
      res.setHeader("Content-Security-Policy", CSP);
      res.setHeader("Cache-Control", "no-store");
      try {
        if (!file || !statSync(file).isFile()) throw new Error("not found");
        res.setHeader("Content-Type", TYPES[extname(file)] ?? "application/octet-stream");
        res.end(readFileSync(file));
      } catch {
        res.statusCode = 404;
        res.end();
      }
    });
    s.listen(0, "127.0.0.1", () => done(`http://127.0.0.1:${(s.address() as AddressInfo).port}`));
  });
  return server;
}

let mockScript: string | undefined;

/** mock-bridge.ts, bundled for the page, plus the wallpaper behind it. */
function initScript(): string {
  mockScript ??= esbuild.buildSync({
    entryPoints: [join(UI, "src/lib/mock-bridge.ts")],
    bundle: true,
    write: false,
    format: "iife",
    target: "es2023",
  }).outputFiles[0]!.text;
  return `${mockScript}\n${WALLPAPER_SCRIPT}`;
}

// The wallpaper is an <img> from 'self', styled through the CSSOM (which
// the CSP allows), under everything the surface draws.
const WALLPAPER_SCRIPT = `
  document.addEventListener("DOMContentLoaded", () => {
    const img = document.createElement("img");
    img.src = "/__harness/wallpaper.svg";
    img.alt = "";
    img.setAttribute("aria-hidden", "true");
    Object.assign(img.style, {
      position: "fixed", inset: "0", width: "100vw", height: "100vh",
      objectFit: "cover", zIndex: "-1", pointerEvents: "none",
    });
    document.body.prepend(img);
  });`;

/** Every animation and transition takes no time (a constructed style sheet,
 * which the CSP allows: it is the CSSOM, not markup). Animations still start
 * and end, and show their last frame. */
const NO_MOTION = `
  document.addEventListener("DOMContentLoaded", () => {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync("*, *::before, *::after { animation-duration: 0s !important; animation-delay: 0s !important; transition-duration: 0s !important; transition-delay: 0s !important; }");
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  });`;

export interface MountOptions {
  /** Canned answers by call name (see MockReply). */
  replies?: Record<string, MockReply>;
  /** Query string for the page, e.g. "?output=HEADLESS-1". */
  query?: string;
  /** Let the page's own motion run (tests/motion.spec.ts). By default every
   * animation and transition is made instant, so a test never measures or
   * screenshots a surface half way through its enter. */
  motion?: boolean;
}

/**
 * Opens `surface` at 1440x900, waits until its first `surface_ready` call,
 * then sends `events` in order, as the host does when a surface is ready.
 */
export async function mount(page: Page, surface: string, events: Event[] = [], opts: MountOptions = {}) {
  const base = await serve();
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.addInitScript({ content: initScript() });
  if (!opts.motion) await page.addInitScript({ content: NO_MOTION });
  // Answers a page asks for as it starts (the home reads its thread first).
  if (opts.replies) {
    await page.addInitScript((r) => Object.assign(window.__mockBridge!.replies, r), opts.replies);
  }
  await page.goto(`${base}/${surface}/index.html${opts.query ?? ""}`);
  await page.evaluate((replies) => {
    Object.assign(window.__mockBridge!.replies, replies);
  }, opts.replies ?? {});
  await page.waitForFunction(() => window.__mockBridge!.calls.some((c) => c.call === "surface_ready"));
  await emit(page, ...events);
}

/** Sends host events to the page. */
export async function emit(page: Page, ...events: Event[]) {
  await page.evaluate((evs) => {
    for (const e of evs) window.__mockBridge!.emit(e);
  }, events);
}

/** Every call the page made so far (bodies, in order). */
export function rawCalls(page: Page) {
  return page.evaluate(() => [...window.__mockBridge!.calls]);
}

/** The calls the page made on purpose: every surface also reports its
 * protected rectangles once it is ready, which protect.spec.ts reads through
 * [`rawCalls`]. */
export async function calls(page: Page) {
  return (await rawCalls(page)).filter((c) => c.call !== "surface_set_protected_rects");
}

export function clearCalls(page: Page) {
  return page.evaluate(() => window.__mockBridge!.clear());
}

/** A token's value from src/lib/tokens.css, as `rgb(r, g, b)`. */
export function tokenRgb(name: string): string {
  const css = readFileSync(join(UI, "src/lib/tokens.css"), "utf8");
  const m = new RegExp(`--${name}:\\s*#([0-9a-fA-F]{6})`).exec(css);
  if (!m) throw new Error(`no colour token --${name}`);
  const n = Number.parseInt(m[1]!, 16);
  return `rgb(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255})`;
}

let appMockScript: string | undefined;

export interface MountAppOptions {
  /** "indian" (the default: the founder's locale) or "western". */
  grouping?: "western" | "indian";
  /** What the host kept from the last run (calc_load_state's state). */
  saved?: unknown;
  /** Notes: the files the host has. */
  notes?: MockNote[];
  /** Notes: what start-up recovery kept. */
  recovered?: unknown[];
  /** Canned host answers by call name (Settings' pages); `{ err }` refuses. */
  replies?: Record<string, unknown>;
  /** Settings: the page the host launches it on (`app_ready`'s `launch.page`). */
  page?: string;
  /** Settings: a fragment already in the URL ("sound" for `#sound`). */
  hash?: string;
  /** Settings: the window's size; the default is 900x900. */
  size?: { width: number; height: number };
  /** Sheets: the workbook the host holds (every `sheets_*` call uses it). */
  book?: MockBook;
  /** Files: the folders and files the host has (every `files_*` call uses it). */
  fs?: MockFs;
}

/**
 * Opens a built app page (dist/apps/<app>/) at its window size (380x600 for
 * the Calculator) with src/lib/mock-appbridge.ts in place of the app host,
 * under the same CSP as the surfaces, and waits until the page has drawn its
 * first frame and the host has answered `app_ready`.
 */
export async function mountApp(page: Page, app: string, opts: MountAppOptions = {}) {
  const base = await serve();
  appMockScript ??= esbuild.buildSync({
    entryPoints: [join(UI, "src/lib/mock-appbridge.ts")],
    bundle: true,
    write: false,
    format: "iife",
    target: "es2023",
  }).outputFiles[0]!.text;
  await page.setViewportSize(
    app === "notes"
      ? { width: 960, height: 640 }
      : app === "office" || app === "files"
        ? { width: 1200, height: 720 }
        : app === "settings"
          ? (opts.size ?? { width: 900, height: 900 })
          : { width: 380, height: 600 },
  );
  await page.addInitScript({ content: appMockScript });
  await page.addInitScript(
    (o) => {
      window.__mockApp!.grouping = o.grouping;
      window.__mockApp!.saved = o.saved as never;
      window.__mockApp!.notes = o.notes as never;
      window.__mockApp!.recovered = o.recovered as never;
      window.__mockApp!.replies = o.replies;
      window.__mockApp!.book = o.book as never;
      window.__mockApp!.fs = o.fs as never;
    },
    {
      grouping: opts.grouping ?? "indian",
      saved: opts.saved ?? null,
      notes: opts.notes ?? [],
      recovered: opts.recovered ?? [],
      replies: opts.page ? { app_ready: { state: null, launch: { page: opts.page } }, ...opts.replies } : (opts.replies ?? {}),
      book: opts.book ?? null,
      fs: opts.fs ?? null,
    },
  );
  await page.goto(`${base}/apps/${app}/index.html${opts.hash ? `#${opts.hash}` : ""}`);
  await page.waitForFunction(() => window.__mockApp!.calls.some((c) => c.call === "app_ready"));
  if (app === "notes") {
    await page.getByRole("button", { name: "New note" }).waitFor();
    await page.evaluate(
      () => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done, 50)))),
    );
  }
  if (app === "calculator") {
    // The page draws only after the host has answered its two load calls, and
    // registers its keyboard handler in an effect after that first draw.
    await page.getByRole("radiogroup", { name: "Calculator mode" }).waitFor();
    await page.evaluate(
      () => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done, 50)))),
    );
  }
}

/** Changes one canned host answer on a mounted app page (the next call sees it). */
export function setReply(page: Page, call: string, value: unknown) {
  return page.evaluate(([c, v]) => {
    window.__mockApp!.replies[c as string] = v;
  }, [call, value] as const);
}

/** Sends an event to an app page, as the host does (the event's JSON text). */
export function emitApp(page: Page, event: unknown) {
  return page.evaluate((e) => window.__pikko!.onEvent(JSON.stringify(e)), event);
}

/** The calls an app page made so far (bodies, in order). */
export function appCalls(page: Page) {
  return page.evaluate(() => [...window.__mockApp!.calls]);
}

/** The tab each call named (Office), in the order the page made the calls. */
export function appCallTabs(page: Page) {
  return page.evaluate(() => [...window.__mockApp!.tabs]);
}

let macMockScript: string | undefined;

/** The Mac bar's window: as wide as the app makes its panel, and tall enough
 * for the longest list (the page tells the app its height with `resize`). */
export const MAC_BAR = { width: 680, height: 520 };

export interface MountMacOptions {
  /** Let the page's own motion run. By default it is made instant. */
  motion?: boolean;
}

/**
 * Opens the Mac app's bar (dist/macbar/) in its window, under the same CSP
 * as the surfaces and over the sunrise wallpaper, with
 * src/lib/mock-machost.ts in place of the app; waits until the page has said
 * `ready`, then sends `events` in order, as the app does.
 */
export async function mountMac(page: Page, events: MacEvent[] = [], opts: MountMacOptions = {}) {
  const base = await serve();
  macMockScript ??= esbuild.buildSync({
    entryPoints: [join(UI, "src/lib/mock-machost.ts")],
    bundle: true,
    write: false,
    format: "iife",
    target: "es2023",
  }).outputFiles[0]!.text;
  await page.setViewportSize(MAC_BAR);
  await page.addInitScript({ content: `${macMockScript}\n${WALLPAPER_SCRIPT}` });
  if (!opts.motion) await page.addInitScript({ content: NO_MOTION });
  await page.goto(`${base}/macbar/index.html`);
  await page.waitForFunction(() => window.__mockMac!.calls.some((c) => c.call === "ready"));
  await macEmit(page, ...events);
}

/** Sends the app's events to the bar. */
export async function macEmit(page: Page, ...events: MacEvent[]) {
  await page.evaluate((evs) => {
    for (const e of evs) window.__mockMac!.emit(e);
  }, events);
}

/** Every call the bar made so far, in order. */
export function macCalls(page: Page): Promise<MacCall[]> {
  return page.evaluate(() => [...window.__mockMac!.calls]);
}

/** Every event the bar was sent so far, in order. */
export function macEvents(page: Page): Promise<MacEvent[]> {
  return page.evaluate(() => [...window.__mockMac!.events]);
}

export function macClear(page: Page) {
  return page.evaluate(() => window.__mockMac!.clear());
}
