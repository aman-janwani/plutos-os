// The accessibility pass (Task 31, design 9.2.16) over every surface the
// shell shows:
// - axe finds nothing serious or critical, with high contrast off and on;
// - the host's `a11y` event sets `data-hc`, `data-reduce-motion` and the
//   root font scale, and takes them away again;
// - high contrast: every piece of text is at least 7:1 against the solid
//   colour behind it;
// - reduced motion: every transition and animation lasts 0s;
// - text scale: every piece of text grows with the scale;
// - each surface's main flow is done with keys only, and focus comes back
//   where it was after Esc.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Locator, type Page } from "@playwright/test";
import type { AppGroup } from "../src/gen/AppGroup";
import type { Call } from "../src/gen/Call";
import type { Event } from "../src/gen/Event";
import type { HomeChange } from "../src/gen/HomeChange";
import type { HomeReview } from "../src/gen/HomeReview";
import type { NotificationView } from "../src/gen/NotificationView";
import type { PowerView } from "../src/gen/PowerView";
import type { ResultGroup } from "../src/gen/ResultGroup";
import type { AboutInfoReply } from "../src/gen/apps/AboutInfoReply";
import type { AccountsListReply } from "../src/gen/apps/AccountsListReply";
import type { AppsDefaultsReply } from "../src/gen/apps/AppsDefaultsReply";
import type { AppsPermissionsReply } from "../src/gen/apps/AppsPermissionsReply";
import type { AppsStartupReply } from "../src/gen/apps/AppsStartupReply";
import type { BinInfoReply } from "../src/gen/apps/BinInfoReply";
import type { BtListReply } from "../src/gen/apps/BtListReply";
import type { DevInfoReply } from "../src/gen/apps/DevInfoReply";
import type { DisplaysReply } from "../src/gen/apps/DisplaysReply";
import type { InputShortcutsReply } from "../src/gen/apps/InputShortcutsReply";
import type { LangInfoReply } from "../src/gen/apps/LangInfoReply";
import type { NotifyRulesReply } from "../src/gen/apps/NotifyRulesReply";
import type { PowerReply } from "../src/gen/apps/PowerReply";
import type { PrintListReply } from "../src/gen/apps/PrintListReply";
import type { SecurityInfoReply } from "../src/gen/apps/SecurityInfoReply";
import type { SoundReply } from "../src/gen/apps/SoundReply";
import type { StorageInfoReply } from "../src/gen/apps/StorageInfoReply";
import type { TimeInfoReply } from "../src/gen/apps/TimeInfoReply";
import type { UpdatesReply } from "../src/gen/apps/UpdatesReply";
import type { WifiListReply } from "../src/gen/apps/WifiListReply";
import { PAGES, type PageId } from "../src/apps/settings/pages";
import { clockWith } from "./clock-view";
import { filesView, showDocuments, showZipLines } from "./files-view";
import { openMusic } from "./music-view";
import { openPhotos } from "./photos-view";
import { calls, clearCalls, emit, emitApp, mount, mountApp, type MountOptions } from "./harness";

// ---------------------------------------------------------------- fixtures

const ID = "6f1c2b9e-3d4a-4f5b-8c7d-9e0f1a2b3c4d";
const CHANGE = "0b7a3e21-5c4d-4e6f-9a8b-1c2d3e4f5a6b";

const BAR: Event = {
  event: "menu_bar",
  data: {
    front_app: "Firefox",
    front_detail: "firefox_firefox · Plutos OS",
    clock: "Fri 27 Nov  10:42",
    wifi: { ssid: "Home", strength: 74 },
    network: "wifi",
    battery: { percent: 82, charging: false },
  },
};
const INDICATOR: Event = { event: "indicator", data: { state: { kind: "device", label: "AI on device" } } };

const DOCK: Event = {
  event: "dock",
  data: {
    pinned: [
      { desktop_id: "firefox_firefox.desktop", name: "Firefox", detail: null, windows: [3], active_window: 3 },
      { desktop_id: "org.gnome.Nautilus.desktop", name: "Files", detail: null, windows: [], active_window: null },
    ],
    running: [],
  },
};
const APPROVAL: Event = {
  event: "agent_card",
  data: {
    kind: "needs_approval",
    id: ID,
    summary: "I'll free up 22 GB. This is exactly what goes.",
    details: ["Old installers in Downloads (14 files), 11.8 GB", "Browser cache, 6.1 GB"],
    not_run: ["Move old photos to the external drive"],
    approve_label: "Free up 22 GB",
    place: "device",
  },
};
const DONE: Event = {
  event: "agent_card",
  data: { kind: "done", message: "Done. 22 GB is free.", place: "device", change_id: CHANGE },
};

const CONTROL: Event = {
  event: "control",
  data: {
    opened: true,
    bluetooth: true,
    focus: false,
    night_light: false,
    brightness: 70,
    volume: 40,
    outputs: [
      { node: 57, name: "Speakers", default: true },
      { node: 61, name: "HDMI", default: false },
    ],
    device_only: false,
  },
};
const WIFI = {
  enabled: true,
  available: true,
  switched_off: false,
  networks: [
    { token: "w1-0", ssid: "Home-5G", strength: 74, secure: true, active: true },
    { token: "w1-1", ssid: "Library", strength: 40, secure: false, active: false },
  ],
};
const TIERS = [
  { kind: "just_does_it", label: "Just does it", actions: ["Volume and sound", "Wi-Fi"] },
  { kind: "asks_first", label: "Asks first", actions: ["Deleting files"] },
  { kind: "only_you", label: "Only you", actions: ["Passwords"] },
];

const MAIL: NotificationView = {
  id: 4,
  app: "Mail",
  summary: "New mail from Asha",
  body: "Lunch at 1?\nBring the slides.",
  actions: [
    { action: "archive", label: "Archive" },
    { action: "reply", label: "Reply" },
  ],
  clickable: true,
};
const FILES: NotificationView = {
  id: 5,
  app: "Files",
  summary: "Copied 3 files",
  body: "To Documents",
  actions: [],
  clickable: false,
};
const HISTORY: AppGroup[] = [
  { app: "Mail", notifications: [MAIL] },
  { app: "Files", notifications: [FILES] },
];

const GROUPS: ResultGroup[] = [
  {
    kind: "apps",
    items: [
      { token: "t-app", title: "TestApp", detail: "Application", open_with: [], copyable: false, pinnable: true },
      { token: "t-edit", title: "Text Editor", detail: "Application", open_with: [], copyable: false, pinnable: false },
    ],
  },
  {
    kind: "files",
    items: [
      {
        token: "t-notes",
        title: "test notes.txt",
        detail: "~/Documents",
        open_with: [{ desktop_id: "org.gnome.TextEditor.desktop", name: "Text Editor" }],
        copyable: true,
        pinnable: false,
      },
    ],
  },
];
const results = (groups: ResultGroup[], query_id: number): Event => ({ event: "results", data: { query_id, groups } });

const ASK_SHUT_DOWN: PowerView = { action: "shut_down", ask: true, apps: [], more: 0, busy: [], update: false };
const STILL_OPEN: PowerView = {
  action: "shut_down",
  ask: false,
  apps: ["TestApp", "Text Editor"],
  more: 0,
  busy: ["Firefox is downloading"],
  update: true,
};

const WALLPAPER: Event = {
  event: "wallpaper",
  data: {
    opened: true,
    choices: ["sunrise", "dawn", "night", "monsoon"],
    screens: [
      { output: "HEADLESS-1", label: "laptop screen", current: "dawn" },
      { output: "HEADLESS-2", label: "DELL U2720Q", current: "sunrise" },
    ],
  },
};

const LAUNCHPAD: Event = {
  event: "apps_grid",
  data: {
    builtin: ["Files", "Notes", "Camera", "Calculator", "Settings"].map((n) => ({
      desktop_id: `org.pikkoos.${n}.desktop`,
      name: n,
      pinned: n === "Files",
      kind: "builtin" as const,
    })),
    made: [{ desktop_id: "made-bread-timer", name: "Bread timer", pinned: false, kind: "made" }],
    web: [{ desktop_id: "web-maps", name: "Maps", pinned: true, kind: "web" }],
    can_make: false,
    store: true,
  },
};

const HOME_ASSISTANT: Event = {
  event: "home_assistant",
  data: { mode: "cloud", name: "Plutos", provider: "Aster", person: "Asha", cloud_configured: true, online: true },
};
const HOME_THREAD = {
  v: 1,
  items: [{ id: `review-${ID}`, at: 2, kind: "review", run: ID, job: CHANGE, name: "Downloads tidy-up", rev: 0 }],
};
/** A line of every kind: each has a badge in its own colours. */
const KINDS: HomeChange[] = ["created", "edited", "moved", "ran", "screen", "drafted", "scheduled", "trashed"];
const HOME_REVIEW: HomeReview = {
  run: ID,
  job: CHANGE,
  label: "Downloads tidy-up",
  state: "open",
  lines: KINDS.map((what, n) => ({
    id: `0000000${n}-0000-4000-8000-000000000000`,
    what,
    label: `file ${n}`,
    app: "Files",
    state: "kept",
    summary_line: "Changed",
    from_dir: "Downloads",
    to_dir: "Documents",
    size_kb: 12,
    preview: null,
  })),
  damaged: false,
  keep_until_unix: null,
  ask: null,
  notice: "",
};

type Fixture = {
  name: string;
  surface: string;
  events: Event[];
  opts?: MountOptions;
  /** Waits until the surface shows everything it will. */
  settle?: (page: Page) => Promise<void>;
};

const armed = (page: Page) => page.waitForTimeout(700);

/** Every surface the shell shows, as the host opens it. */
const FIXTURES: Fixture[] = [
  { name: "menu bar", surface: "menubar", events: [BAR, INDICATOR], opts: { query: "?output=HEADLESS-1" } },
  {
    name: "menu bar, menu open",
    surface: "menubar",
    events: [BAR, INDICATOR],
    settle: async (page) => {
      await emit(page, { event: "keyboard_focus" });
      await page.keyboard.press("ArrowDown");
      await expect(page.getByRole("menu", { name: "Plutos menu" })).toBeVisible();
    },
  },
  { name: "dock", surface: "dock", events: [DOCK, INDICATOR] },
  {
    name: "dock, approval",
    surface: "dock",
    events: [DOCK, INDICATOR, APPROVAL],
    settle: async (page) => {
      await expect(page.locator('[data-part="card"]')).toHaveAttribute("data-armed", "true");
    },
  },
  {
    name: "dock, done",
    surface: "dock",
    events: [DOCK, INDICATOR, DONE],
    settle: async (page) => {
      await expect(page.locator('[data-part="card"]')).toHaveAttribute("data-armed", "true");
    },
  },
  {
    name: "control centre",
    surface: "control",
    events: [CONTROL],
    opts: { replies: { net_wifi_list: { ok: WIFI }, agent_tiers: { ok: TIERS } } },
    settle: async (page) => {
      await expect(page.getByRole("region", { name: "What the AI does without asking" })).toContainText("Only you");
    },
  },
  { name: "banners", surface: "banners", events: [{ event: "banners", data: [MAIL, FILES] }] },
  { name: "notification history", surface: "history", events: [{ event: "history", data: HISTORY }] },
  { name: "osd", surface: "osd", events: [{ event: "osd", data: { kind: "volume", percent: 45 } }] },
  {
    name: "command bar",
    surface: "cmdbar",
    events: [results([], 0)],
    settle: async (page) => {
      await page.getByRole("combobox", { name: "Search" }).fill("te");
      await emit(page, results(GROUPS, 3));
      await expect(page.getByRole("option")).toHaveCount(3);
    },
  },
  {
    name: "power question",
    surface: "dialog",
    events: [{ event: "power", data: ASK_SHUT_DOWN }],
    opts: { query: "?kind=power" },
    settle: armed,
  },
  {
    name: "power, still open",
    surface: "dialog",
    events: [{ event: "power", data: STILL_OPEN }],
    opts: { query: "?kind=power" },
    settle: armed,
  },
  { name: "restart toast", surface: "dialog", events: [], opts: { query: "?kind=restart" } },
  {
    name: "first-plug card",
    surface: "dialog",
    events: [{ event: "first_plug", data: { head: "DP-1", label: "DELL U2720Q", side: "right", main: false } }],
  },
  {
    name: "unplug toast",
    surface: "dialog",
    events: [{ event: "toast", data: { text: "3 windows moved to the laptop screen" } }],
    opts: { query: "?kind=toast" },
  },
  { name: "wallpaper picker", surface: "wallpaper", events: [WALLPAPER] },
  { name: "launchpad", surface: "appsgrid", events: [LAUNCHPAD] },
  {
    name: "launchpad, finding",
    surface: "appsgrid",
    events: [LAUNCHPAD],
    settle: async (page) => {
      await page.getByRole("searchbox", { name: "Find an app" }).fill("ca");
      await expect(page.locator(".count")).toHaveText("2 apps. Press Return to open Calculator.");
    },
  },
  {
    name: "launchpad, the side panel with a card",
    surface: "appsgrid",
    events: [LAUNCHPAD],
    opts: { query: "?side=1" },
    settle: async (page) => {
      await page.locator(".side-row", { hasText: "Calculator" }).hover();
      await expect(page.locator(".side-card .card-line")).toHaveText("Do sums and convert units");
    },
  },
  {
    name: "teaching marks",
    surface: "teach",
    events: [
      {
        event: "teach_marks",
        data: {
          marks: [
            { kind: "arrow", rect: { x: 600, y: 400, w: 80, h: 32 }, text: "", n: 0 },
            { kind: "highlight", rect: { x: 600, y: 400, w: 80, h: 32 }, text: "", n: 0 },
            { kind: "note", rect: { x: 600, y: 400, w: 80, h: 32 }, text: "Press Send when the mail is ready", n: 0 },
            { kind: "steps", rect: { x: 300, y: 300, w: 80, h: 32 }, text: "", n: 1 },
            { kind: "steps", rect: { x: 300, y: 500, w: 80, h: 32 }, text: "", n: 2 },
          ],
          keep_clear: [],
        },
      },
    ],
  },
  {
    name: "home, with changes to check",
    surface: "home",
    events: [HOME_ASSISTANT, { event: "home_jobs", data: { jobs: [] } }],
    opts: {
      replies: {
        home_thread_load: { ok: { json: JSON.stringify(HOME_THREAD), damaged: false } },
        review_open: { ok: HOME_REVIEW },
      },
    },
    settle: (page) => expect(page.getByRole("region", { name: "Changes from Downloads tidy-up" })).toBeVisible(),
  },
  {
    name: "what rings",
    surface: "ringing",
    events: [
      {
        event: "ringing",
        data: {
          rings: [
            { id: 1, kind: "alarm", time: "13:45", label: "Alarm", name: "Call the bank" },
            { id: 2, kind: "timer", time: "13:44", label: "10 minute timer", name: null },
          ],
          missed: [{ id: 3, text: "You missed the 8:30 alarm." }],
        },
      },
    ],
    settle: async (page) => {
      await expect(page.locator(".btn[aria-disabled]")).toHaveCount(0);
    },
  },
];

async function open(page: Page, f: Fixture) {
  await mount(page, f.surface, f.events, f.opts);
  await f.settle?.(page);
}

const a11y = (high_contrast: boolean, reduce_motion: boolean, text_scale: number): Event => ({
  event: "a11y",
  data: { high_contrast, reduce_motion, text_scale },
});

async function serious(page: Page) {
  const r = await new AxeBuilder({ page }).analyze();
  return r.violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
}

async function made(page: Page, name: Call["call"]) {
  return (await calls(page)).filter((c) => c.call === name);
}

/** Presses Tab (at most `max` times) until `target` has the focus. */
async function tabTo(page: Page, target: Locator, max = 20) {
  for (let i = 0; i < max; i++) {
    if (await target.evaluate((el) => el === document.activeElement)) return;
    await page.keyboard.press("Tab");
  }
  await expect(target).toBeFocused();
}

/**
 * Text on the page that is too faint: every visible element with text of
 * its own (and every field with a value), its colour against the solid
 * colour behind it (translucent backgrounds laid over it), below `min`.
 * Text with no solid colour anywhere behind it fails too. Controls that
 * are unavailable (`disabled`, `aria-disabled`) are left out, as WCAG does.
 */
function faintText(page: Page, min: number) {
  return page.evaluate((min) => {
    type RGBA = [number, number, number, number];
    const parse = (c: string): RGBA | null => {
      const m = /rgba?\(([^)]+)\)/.exec(c);
      if (!m) return null;
      const p = m[1]!.split(/[ ,/]+/).filter(Boolean).map(Number);
      return [p[0]!, p[1]!, p[2]!, p.length > 3 ? p[3]! : 1];
    };
    const over = (top: RGBA, under: RGBA): RGBA => {
      const a = top[3];
      return [
        top[0] * a + under[0] * (1 - a),
        top[1] * a + under[1] * (1 - a),
        top[2] * a + under[2] * (1 - a),
        1,
      ];
    };
    const lum = (c: RGBA) => {
      const ch = (v: number) => {
        const s = v / 255;
        return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
      };
      return 0.2126 * ch(c[0]) + 0.7152 * ch(c[1]) + 0.0722 * ch(c[2]);
    };
    const ratio = (a: RGBA, b: RGBA) => {
      const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x) as [number, number];
      return (hi + 0.05) / (lo + 0.05);
    };
    /** The colour behind `el`: its own and its ancestors' backgrounds,
     * laid over the nearest solid one. */
    const behind = (el: Element): RGBA | null => {
      const layers: RGBA[] = [];
      for (let e: Element | null = el; e; e = e.parentElement) {
        const c = parse(getComputedStyle(e).backgroundColor);
        if (c && c[3] > 0) {
          layers.push(c);
          if (c[3] >= 1) {
            return layers.reduceRight<RGBA | null>((under, top) => (under ? over(top, under) : top), null);
          }
        }
      }
      return null;
    };
    const visible = (el: Element) => {
      const s = getComputedStyle(el);
      if (s.visibility !== "visible" || Number(s.opacity) === 0) return false;
      // Text for screen readers only (clipped to a pixel) isn't shown.
      const r = el.getBoundingClientRect();
      return r.width > 1 && r.height > 1 && !el.closest("[aria-hidden=true]");
    };
    const out: string[] = [];
    for (const el of Array.from(document.body.querySelectorAll("*"))) {
      const own = Array.from(el.childNodes).some((n) => n.nodeType === Node.TEXT_NODE && n.textContent!.trim() !== "");
      const field = (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) && el.value !== "";
      if (!(own || field) || !visible(el)) continue;
      if (el.closest("[disabled], [aria-disabled=true]")) continue;
      const fg = parse(getComputedStyle(el).color);
      const bg = behind(el);
      const what = `${el.tagName.toLowerCase()}${el.className ? `.${String(el.className).split(" ").join(".")}` : ""} "${(el.textContent ?? (el as HTMLInputElement).value).trim().slice(0, 30)}"`;
      if (!fg || !bg) {
        out.push(`${what}: no solid colour behind it`);
        continue;
      }
      const r = ratio(over(fg, bg), bg);
      if (r < min) out.push(`${what}: ${r.toFixed(2)}:1`);
    }
    return out;
  }, min);
}

/** Every element (and its ::before and ::after) whose transitions or
 * animations take time. */
function moving(page: Page) {
  return page.evaluate(() => {
    const out: string[] = [];
    const long = (v: string) => v.split(",").some((d) => Number.parseFloat(d) > 0);
    for (const el of Array.from(document.querySelectorAll("*"))) {
      for (const pseudo of [null, "::before", "::after"]) {
        const s = getComputedStyle(el, pseudo);
        if (long(s.transitionDuration) || (s.animationName !== "none" && long(s.animationDuration))) {
          out.push(`${el.tagName.toLowerCase()}.${String(el.className)}${pseudo ?? ""}`);
        }
      }
    }
    return out;
  });
}

/** The font size of every visible piece of text, in page order. The logo is a drawing, so its letters keep their size. */
function textSizes(page: Page) {
  return page.evaluate(() =>
    Array.from(document.body.querySelectorAll("*"))
      .filter(
        (el) =>
          Array.from(el.childNodes).some((n) => n.nodeType === Node.TEXT_NODE && n.textContent!.trim() !== "") &&
          el.getBoundingClientRect().width > 0 &&
          !el.closest(".logo-word"),
      )
      .map((el) => ({
        what: `${el.tagName.toLowerCase()} "${el.textContent!.trim().slice(0, 30)}"`,
        px: Number.parseFloat(getComputedStyle(el).fontSize),
      })),
  );
}

// --------------------------------------------------------- every surface

for (const f of FIXTURES) {
  test(`axe, plain and high contrast: ${f.name}`, async ({ page }) => {
    await open(page, f);
    expect(await serious(page)).toEqual([]);
    await emit(page, a11y(true, false, 1));
    expect(await serious(page)).toEqual([]);
  });

  test(`high contrast is at least 7:1: ${f.name}`, async ({ page }) => {
    await open(page, f);
    await emit(page, a11y(true, false, 1));
    await expect(page.locator("html")).toHaveAttribute("data-hc", "");
    expect(await faintText(page, 7)).toEqual([]);
  });

  test(`reduced motion stops every transition: ${f.name}`, async ({ page }) => {
    await open(page, f);
    await emit(page, a11y(false, true, 1));
    await expect(page.locator("html")).toHaveAttribute("data-reduce-motion", "");
    expect(await moving(page)).toEqual([]);
  });

  test(`text scale grows every piece of text: ${f.name}`, async ({ page }) => {
    await open(page, f);
    await emit(page, a11y(false, false, 1));
    const before = await textSizes(page);
    expect(before.length).toBeGreaterThan(0);
    await emit(page, a11y(false, false, 1.5));
    await expect.poll(() => page.evaluate(() => getComputedStyle(document.documentElement).fontSize)).toBe("24px");
    const after = await textSizes(page);
    const wrong = before
      .map((b, i) => ({ ...b, now: after[i]?.px ?? 0 }))
      .filter((b) => Math.abs(b.now - b.px * 1.5) > 0.05)
      .map((b) => `${b.what}: ${b.px}px -> ${b.now}px`);
    expect(wrong).toEqual([]);
  });
}

test("the a11y event sets the page's switches, and takes them away again", async ({ page }) => {
  await mount(page, "dock", [DOCK, INDICATOR]);
  const html = page.locator("html");
  await emit(page, a11y(true, true, 2));
  await expect(html).toHaveAttribute("data-hc", "");
  await expect(html).toHaveAttribute("data-reduce-motion", "");
  await expect.poll(() => page.evaluate(() => getComputedStyle(document.documentElement).fontSize)).toBe("32px");
  await emit(page, a11y(false, false, 1));
  await expect(html).not.toHaveAttribute("data-hc");
  await expect(html).not.toHaveAttribute("data-reduce-motion");
  await expect.poll(() => page.evaluate(() => getComputedStyle(document.documentElement).fontSize)).toBe("16px");
  // Out of range (the host clamps it too): never below 0.5 or above 3.
  await emit(page, a11y(false, false, 40));
  await expect.poll(() => page.evaluate(() => getComputedStyle(document.documentElement).fontSize)).toBe("48px");
});

// ------------------------------------------------- keyboard-only flows

test("keyboard only: the menu bar's menu, and focus back after Esc", async ({ page }) => {
  await mount(page, "menubar", [BAR, INDICATOR], {
    replies: { shell_open: { ok: { name: "Plutos OS preview on Ubuntu 26.04 LTS", version: "0.1.0" } } },
  });
  const mark = page.getByRole("button", { name: "Plutos menu" });
  await emit(page, { event: "keyboard_focus" });
  await expect(mark).toBeFocused();
  await page.keyboard.press("Enter");
  const menu = page.getByRole("menu", { name: "Plutos menu" });
  await expect(menu.getByRole("menuitem", { name: "About this computer" })).toBeFocused();
  await page.keyboard.press("Enter");
  const card = page.getByRole("dialog", { name: "About Plutos OS" });
  await expect(card).toBeVisible();
  // The bar holds the keyboard the host gave it (Super+M): Esc closes the
  // card and gives the keyboard back to the app it came from.
  await clearCalls(page);
  await page.keyboard.press("Escape");
  await expect(card).toBeHidden();
  expect(await made(page, "surface_release_keyboard")).toHaveLength(1);
  await expect(mark).not.toBeFocused();
  // Not held (Tab from the bar itself): Esc closes the card and the focus
  // is back on the Pikko menu.
  await page.keyboard.press("Tab");
  await expect(mark).toBeFocused();
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect(card).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(card).toBeHidden();
  await expect(mark).toBeFocused();
  // Restart from the keyboard asks the host once.
  await clearCalls(page);
  await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "About this computer" })).toBeFocused();
  // Settings, App store, Force quit, Sleep, then Restart.
  for (let i = 0; i < 5; i++) await page.keyboard.press("ArrowDown");
  await expect(menu.getByRole("menuitem", { name: "Restart" })).toBeFocused();
  await page.keyboard.press("Enter");
  expect(await made(page, "power_request")).toEqual([{ call: "power_request", args: { action: "restart" } }]);
});

test("keyboard only: the dock's ask, its approval, and focus back after Esc", async ({ page }) => {
  await mount(page, "dock", [DOCK, INDICATOR]);
  const ask = page.getByRole("textbox", { name: "Ask the computer" });
  await emit(page, { event: "ask_bar_focus", data: { placeholder: "Ask your computer anything" } });
  await expect(ask).toBeFocused();
  await page.keyboard.type("free up space");
  await page.keyboard.press("Enter");
  expect(await made(page, "agent_ask")).toEqual([{ call: "agent_ask", args: { text: "free up space" } }]);
  await emit(page, APPROVAL);
  const card = page.locator('[data-part="card"]');
  await expect(card).toHaveAttribute("data-armed", "true");
  const approve = page.getByRole("button", { name: "Free up 22 GB" });
  await tabTo(page, approve);
  await clearCalls(page);
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect.poll(() => made(page, "agent_approve")).toEqual([{ call: "agent_approve", args: { id: ID } }]);
  await emit(page, DONE);
  await expect(card).toContainText("Done. 22 GB is free.");
  await tabTo(page, card.getByRole("button", { name: "Undo" }));
  // The dock holds the keyboard the host gave it (Super): Esc closes the
  // card and gives the keyboard back to the app it came from.
  await clearCalls(page);
  await page.keyboard.press("Escape");
  await expect(card).toHaveCount(0);
  expect(await made(page, "surface_release_keyboard")).toHaveLength(1);
  // Not held (the card reached by Tab): Esc closes it and the focus is
  // back in the ask bar.
  await emit(page, { event: "keyboard_released" });
  await emit(page, DONE);
  await expect(card).toHaveAttribute("data-armed", "true");
  await ask.focus();
  await tabTo(page, card.getByRole("button", { name: "Undo" }));
  await page.keyboard.press("Escape");
  await expect(card).toHaveCount(0);
  await expect(ask).toBeFocused();
});

test("keyboard only: the control centre's slider, and Esc closes", async ({ page }) => {
  await mount(page, "control", [CONTROL], { replies: { net_wifi_list: { ok: WIFI }, agent_tiers: { ok: TIERS } } });
  const sound = page.getByRole("slider", { name: "Sound" });
  await tabTo(page, sound);
  await clearCalls(page);
  await page.keyboard.press("ArrowRight");
  await expect(sound).toHaveAttribute("aria-valuenow", "45");
  await expect(sound).toHaveAttribute("aria-valuetext", "45%");
  await expect.poll(async () => (await made(page, "sound_set_volume")).at(-1)).toEqual({
    call: "sound_set_volume",
    args: { percent: 45 },
  });
  await page.keyboard.press("Escape");
  expect(await made(page, "surface_close")).toEqual([{ call: "surface_close" }]);
});

test("keyboard only: a banner's action", async ({ page }) => {
  await mount(page, "banners", [{ event: "banners", data: [MAIL, FILES] }]);
  await tabTo(page, page.getByRole("button", { name: "Archive" }));
  await clearCalls(page);
  await page.keyboard.press("Enter");
  await expect.poll(() => made(page, "notify_action")).toEqual([
    { call: "notify_action", args: { id: 4, action: "archive" } },
  ]);
});

test("keyboard only: the command bar opens a result, and focus back after Esc", async ({ page }) => {
  await mount(page, "cmdbar", [results([], 0)]);
  const field = page.getByRole("combobox", { name: "Search" });
  await expect(field).toBeFocused();
  await page.keyboard.type("te");
  await emit(page, results(GROUPS, 3));
  await expect(page.getByRole("option")).toHaveCount(3);
  await page.keyboard.press("ArrowDown");
  await clearCalls(page);
  await page.keyboard.press("Enter");
  await expect.poll(() => made(page, "search_open")).toEqual([{ call: "search_open", args: { token: "t-edit" } }]);
  await page.keyboard.press("Control+k");
  await expect(page.getByRole("menu", { name: "Actions" }).getByRole("menuitem").first()).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(field).toBeFocused();
  await clearCalls(page);
  await page.keyboard.press("Escape");
  await expect.poll(() => made(page, "surface_close")).toEqual([{ call: "surface_close" }]);
});

// The still-open list takes the keyboard only when the question was
// answered from the keyboard (the host's rule, Task 29); this is that
// path: the question, then the list, keys only.
test("keyboard only: the power dialog, question then the apps still open", async ({ page }) => {
  await mount(page, "dialog", [{ event: "power", data: ASK_SHUT_DOWN }], { query: "?kind=power" });
  const dialog = page.getByRole("alertdialog");
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(dialog.getByRole("button", { name: "Shut down", exact: true })).toBeFocused();
  await armed(page);
  await clearCalls(page);
  await page.keyboard.press("Enter");
  expect(await made(page, "power_confirm")).toEqual([{ call: "power_confirm" }]);
  // Ten seconds on, the list: Cancel has the focus again.
  await emit(page, { event: "power", data: STILL_OPEN });
  await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(dialog.getByRole("button", { name: "Shut down anyway" })).toBeFocused();
  await armed(page);
  await clearCalls(page);
  await page.keyboard.press("Enter");
  expect(await made(page, "power_confirm")).toEqual([{ call: "power_confirm" }]);
});

// Fix round 1: what a screen reader is told stays the ARIA pattern's.
test("screen readers hear a combo box, menu buttons and the history's name", async ({ page }) => {
  await mount(page, "cmdbar", [results([], 0)]);
  const field = page.getByRole("combobox", { name: "Search" });
  await expect(field).toBeFocused();
  await expect(field).toHaveAttribute("aria-expanded", "false");
  await page.keyboard.type("te");
  await emit(page, results(GROUPS, 3));
  await expect(field).toHaveAttribute("aria-expanded", "true");
  await expect(field).toHaveAttribute("aria-controls", "results");
  const active = await field.getAttribute("aria-activedescendant");
  expect(active).toBeTruthy();
  await expect(page.locator(`#${active}`)).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("button", { name: /^Actions/ })).toHaveAttribute("aria-haspopup", "menu");

  await mount(page, "menubar", [BAR, INDICATOR]);
  await expect(page.getByRole("button", { name: "Plutos menu" })).toHaveAttribute("aria-haspopup", "menu");

  // The history says what it is as it opens: its heading has the focus.
  await mount(page, "history", [{ event: "history", data: HISTORY }]);
  await expect(page.getByRole("heading", { name: "Notifications" })).toBeFocused();
});

// ---------------------------------------------------------- an app's page

const CLOCK = {
  alarms: {},
  "a new alarm": { item: "file.new_alarm" },
  "a new timer": { item: "file.new_timer" },
  stopwatch: { item: "view.stopwatch" },
  "world clock": { item: "view.world" },
  "no ringer": { view: { ringer: "gone", warn: true, sentence: "Alarms aren't working right now." } },
  // Marked on the chosen fill, where the quiet colour is too faint.
  "a new alarm that is off": { off: true },
} as const;

for (const [name, shown] of Object.entries(CLOCK)) {
  // An app's page is sent no a11y event: it reads the system's settings itself.
  test(`Clock, ${name}: axe, high contrast, no motion`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await mountApp(page, "clock", { clock: clockWith("view" in shown ? shown.view : {}) });
    if ("item" in shown) await emitApp(page, { event: "menu", data: { item: shown.item } });
    if (name === "alarms") {
      // With one that was just added.
      await page.getByPlaceholder("Wake me at 8 tomorrow").fill("Wake me at 8 tomorrow");
      await page.keyboard.press("Enter");
      await expect(page.locator(".added")).toBeVisible();
    }
    if ("off" in shown) {
      await page.getByRole("button", { name: "New alarm", exact: true }).click();
      await page.getByRole("form").getByRole("switch").click();
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect(page.locator(".added.off")).toBeVisible();
    }
    if (name === "world clock") {
      await page.getByRole("combobox").fill("L");
      await expect(page.getByRole("option")).toHaveCount(4);
    }
    expect(await serious(page)).toEqual([]);
    expect(await faintText(page, 4.5)).toEqual([]);
    expect(await moving(page)).toEqual([]);
    await page.emulateMedia({ contrast: "more" });
    await expect(page.locator("html")).toHaveAttribute("data-hc", "");
    expect(await serious(page)).toEqual([]);
    expect(await faintText(page, 7)).toEqual([]);
    await page.emulateMedia({ contrast: "no-preference" });
    await expect(page.locator("html")).not.toHaveAttribute("data-hc");
  });
}

// Files, a white window (board PvFiles): the drawing's list with a file
// chosen, the More menu, and the lines of zip files.
const FILES_APP = {
  "a folder as a list, a file chosen": showDocuments,
  "the More menu": async (page: Page) => {
    await showDocuments(page);
    await page.getByRole("button", { name: "More", exact: true }).click();
    await expect(page.getByRole("menu", { name: "More" })).toBeVisible();
  },
  "a zip chosen, a job and a result": showZipLines,
} as const;

for (const [name, show] of Object.entries(FILES_APP)) {
  test(`Files, ${name}: axe, high contrast, no motion`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await mountApp(page, "files", { fs: filesView() });
    await expect(page.getByRole("option", { name: "Goa trip.zip," })).toBeVisible();
    await show(page);
    expect(await serious(page)).toEqual([]);
    expect(await faintText(page, 4.5)).toEqual([]);
    expect(await moving(page)).toEqual([]);
    await page.emulateMedia({ contrast: "more" });
    await expect(page.locator("html")).toHaveAttribute("data-hc", "");
    expect(await serious(page)).toEqual([]);
    expect(await faintText(page, 7)).toEqual([]);
    await page.emulateMedia({ contrast: "no-preference" });
    await expect(page.locator("html")).not.toHaveAttribute("data-hc");
  });
}

// Notes and the Viewer, white windows (boards PvNotes and PvViewer): a note
// chosen with its checklist and a summary, a recovery, the delete toast, and
// the Viewer's page of text with find and Show more open.
const A11Y_NOTES = [
  { id: "n-shop", body: "Shopping list\n- [ ] Milk\n- [x] Eggs\n- [ ] Bread", pinned: true, updated: 1_796_380_200 },
  { id: "n-trip", body: "Trip plan\nBook the train", pinned: false, updated: 1_796_376_600 },
];

const NOTES_APP = {
  "a note with its checklist and a summary": async (page: Page) => {
    await page.getByRole("button", { name: /^Shopping list/ }).click();
    await expect(page.getByRole("checkbox", { name: "Milk" })).toBeVisible();
    await page.getByRole("button", { name: "Note actions" }).click();
    await page.getByRole("menuitem", { name: "Summarise" }).click();
    await expect(page.getByRole("region", { name: "Summary" })).toBeVisible();
  },
  "a note's menu": async (page: Page) => {
    await page.getByRole("button", { name: /^Shopping list/ }).click();
    await page.getByRole("button", { name: "Note actions" }).click();
    await expect(page.getByRole("menu", { name: "Note actions" })).toBeVisible();
  },
  "a recovery and the earlier version": async (page: Page) => {
    await expect(page.getByRole("status", { name: "Recovery" })).toBeVisible();
    await page.getByRole("button", { name: "Trip plan (before recovery)" }).click();
    await expect(page.getByRole("textbox", { name: "Earlier version, read only" })).toBeVisible();
  },
  "a deleted note, with Undo": async (page: Page) => {
    await page.getByRole("button", { name: /^Trip plan/ }).first().click();
    await page.getByRole("button", { name: "Note actions" }).click();
    await page.getByRole("menuitem", { name: "Delete note" }).click();
    await expect(page.getByRole("status", { name: "Deleted" })).toBeVisible();
  },
} as const;

for (const [name, show] of Object.entries(NOTES_APP)) {
  test(`Notes, ${name}: axe, high contrast, no motion`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    const recovery = name.startsWith("a recovery");
    await mountApp(page, "notes", {
      notes: recovery ? [{ ...A11Y_NOTES[1]!, backup: "Trip plan\nBook the bus" }, A11Y_NOTES[0]!] : A11Y_NOTES,
      recovered: recovery ? [{ id: "n-trip", earlier_title: "Trip plan", has_backup: true }] : [],
    });
    await show(page);
    await page.mouse.move(0, 0);
    expect(await serious(page)).toEqual([]);
    expect(await faintText(page, 4.5)).toEqual([]);
    expect(await moving(page)).toEqual([]);
    await page.emulateMedia({ contrast: "more" });
    await expect(page.locator("html")).toHaveAttribute("data-hc", "");
    expect(await serious(page)).toEqual([]);
    expect(await faintText(page, 7)).toEqual([]);
    await page.emulateMedia({ contrast: "no-preference" });
    await expect(page.locator("html")).not.toHaveAttribute("data-hc");
  });
}

// Photos and Music, white windows (boards PvPhotos and PvMusic).
const LOOKED_AT = {
  "Photos, the library": async (page: Page) => {
    await openPhotos(page);
    await expect(page.getByRole("heading", { name: "December 2026" })).toBeVisible();
  },
  "Music, the mixes and the More menu": async (page: Page) => {
    await openMusic(page);
    await page.getByRole("button", { name: "More", exact: true }).click();
    await expect(page.getByRole("menuitem")).toBeVisible();
  },
  "Music, a song playing": async (page: Page) => {
    await openMusic(page);
    await page.getByRole("tab", { name: "Now playing" }).click();
    await expect(page.getByRole("button", { name: "Pause" })).toBeVisible();
  },
} as const;

for (const [name, show] of Object.entries(LOOKED_AT)) {
  test(`${name}: axe, high contrast, no motion`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await show(page);
    await page.mouse.move(0, 0);
    expect(await serious(page)).toEqual([]);
    expect(await faintText(page, 4.5)).toEqual([]);
    expect(await moving(page)).toEqual([]);
    await page.emulateMedia({ contrast: "more" });
    await expect(page.locator("html")).toHaveAttribute("data-hc", "");
    expect(await serious(page)).toEqual([]);
    expect(await faintText(page, 7)).toEqual([]);
  });
}

test("Viewer, a page of text with find and Show more: axe, high contrast, no motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const text = "Oven guide\n\nHeat the oven for 40 minutes before the first tray.\n\nLet the oven cool before you clean it.";
  await mountApp(page, "viewer", {
    replies: {
      viewer_info: { name: "Oven guide.txt", encoding: "UTF-8", binary: false, size: text.length },
      viewer_text: { text, next: 2 * 1024 * 1024, lossy: true },
    },
  });
  await expect(page.getByRole("region", { name: "File text" })).toContainText("Let the oven cool");
  await page.keyboard.press("Control+f");
  await page.getByLabel("Find in this page").fill("oven");
  await expect(page.getByRole("status").filter({ hasText: /^1 of 3$/ })).toBeVisible();
  expect(await serious(page)).toEqual([]);
  expect(await faintText(page, 4.5)).toEqual([]);
  expect(await moving(page)).toEqual([]);
  await page.emulateMedia({ contrast: "more" });
  await expect(page.locator("html")).toHaveAttribute("data-hc", "");
  expect(await serious(page)).toEqual([]);
  expect(await faintText(page, 7)).toEqual([]);
  await page.emulateMedia({ contrast: "no-preference" });
  await expect(page.locator("html")).not.toHaveAttribute("data-hc");
});

// ---------------------------------------------------------- Settings' pages

// Every page in pages.ts, each with what a computer with a little of
// everything answers: a laptop with Wi-Fi, a paired pair of headphones, a
// printer, two screens and an update that can be undone. The mock answers
// every setting alike (prefs_get), as one whole number. High contrast is
// checked on its own (see contrast.spec.ts), so it is left out here.
const SETTINGS_PAGES: Record<PageId, Record<string, unknown>> = {
  ai: {
    ai_overview: {
      status: { device_only: false, cloud_configured: false, local_model: false, safe_mode: null },
      prefs: {
        cloud_model: "model",
        tone: "brief",
        formality: "friendly",
        assistant_name: "Plutos",
        window_sort: false,
        show_me_how: false,
        notes_cloud: "ask",
        cloud_folders: [],
      },
      spend: { month_cents: 0, cap_usd: 10 },
      tiers: [],
    },
    ai_privacy_dashboard: { cloud_log: [], camera_in_use: [], mic_in_use: [] },
    ai_never_show_list: { defaults: [], mine: [], installed: [] },
    ai_pap_rights: { apps: [], sites: [], damaged: null },
    phone_info: { available: false, on: false, running: false, phones: [], pairing: { state: "idle" } },
  },
  accounts: {
    accounts_list: {
      users: [
        { name: "Asha", you: true, admin: true, picture: null },
        { name: "Ravi", you: false, admin: false, picture: null },
      ],
      sign_in: "Asha signs in with a password.",
    } satisfies AccountsListReply,
  },
  wifi: {
    net_wifi_list: {
      has_wifi: true,
      enabled: true,
      switched_off: false,
      networks: [
        { token: "n1", ssid: "Home", strength: 80, secure: true, active: true, saved: true, metered: false },
        { token: "n2", ssid: "Café", strength: 40, secure: false, active: false, saved: false, metered: false },
      ],
      saved: [{ token: "s1", name: "Office", on: false, metered: false }],
      hotspot_on: false,
    } satisfies WifiListReply,
    net_wired_list: [{ token: "w1", name: "Wired", on: true, metered: false }],
    net_vpn_list: [{ token: "v1", name: "Work VPN", on: false, metered: false }],
    net_proxy_get: { auto: { pac_config: "" } },
  },
  bluetooth: {
    bt_list: {
      has_adapter: true,
      powered: true,
      scanning: false,
      devices: [
        { token: "b1", name: "Headphones", kind: "headphones", paired: true, trusted: true, connected: true, battery: 70 },
        { token: "b2", name: "Speaker", kind: "speaker", paired: false, trusted: false, connected: false, battery: null },
      ],
    } satisfies BtListReply,
  },
  printers: {
    print_list: {
      available: true,
      printers: [
        {
          name: "Office laser",
          state: "idle",
          is_default: true,
          actionable: true,
          ink: [{ name: "Black", percent: 12, low: true }],
        },
        { name: "Kitchen inkjet", state: "offline", is_default: false, actionable: true, ink: [] },
      ],
    } satisfies PrintListReply,
    scan_list: { scanners: [{ token: "s1", name: "Desk scanner" }] },
  },
  displays: {
    displays_list: {
      heads: ["eDP-1", "HDMI-A-1"].map((name, i) => ({
        name,
        label: i === 0 ? "Built-in display" : "Dell U2720Q",
        internal: i === 0,
        enabled: true,
        main: i === 0,
        mirroring: false,
        x: i * 1920,
        y: 0,
        width: 1920,
        height: 1080,
        scale_milli: 1000,
        suggested_scale_milli: 1000,
        mode_id: "1920x1080@60000",
        modes: [{ id: "1920x1080@60000", width: 1920, height: 1080, refresh_mhz: 60000, current: true, preferred: true }],
      })),
      main: "eDP-1",
      arrangeable: true,
    } satisfies DisplaysReply,
  },
  sound: {
    sound_list: {
      outputs: [
        { node: 1, name: "Speakers", default: true },
        { node: 2, name: "Headphones", default: false },
      ],
      inputs: [{ node: 3, name: "Built-in microphone", default: true }],
      apps: [{ node: 4, name: "Music", percent: 60 }],
      volume: 50,
      muted: false,
    } satisfies SoundReply,
  },
  power: {
    power_info: {
      battery: { percent: 64, state: "discharging", health_percent: 91 },
      profile: "balanced",
      profiles: ["power-saver", "balanced", "performance"],
      windows_entry: true,
    } satisfies PowerReply,
  },
  input: {
    input_shortcuts: {
      shortcuts: [
        { id: "ask", label: "Ask Plutos", key_display: "Super+Space", is_default: true },
        { id: "shot", label: "Take a screenshot", key_display: "Print", is_default: false },
      ],
    } satisfies InputShortcutsReply,
  },
  storage: {
    storage_info: {
      used: 112e9,
      total: 256e9,
      plain_words: "You are using 112 of 256 GB.",
      low: false,
      low_words: "",
      drives: [{ label: "USB stick", used: 2e9, total: 16e9, removable: true }],
      old_desktop: null,
    } satisfies StorageInfoReply,
    storage_bin_info: { items: 3, size: 3000, size_words: "3 things, 3 KB", auto_delete_days: 30 } satisfies BinInfoReply,
  },
  appearance: { wallpaper_list: { photos: [] } },
  notifications: {
    notify_rules_list: {
      apps: [{ desktop_id: "org.example.Mail.desktop", name: "Mail", rule: { banners: true, sound: false } }],
    } satisfies NotifyRulesReply,
  },
  accessibility: { access_info: { sticky_keys: false } },
  language: {
    lang_info: {
      languages: [
        { code: "en_IN.UTF-8", endonym: "English (India)" },
        { code: "ta_IN.UTF-8", endonym: "தமிழ்" },
      ],
      language: "en_IN.UTF-8",
      regions: [{ code: "en_IN.UTF-8", endonym: "English (India) IN" }],
      region: "en_IN.UTF-8",
      formats_preview: { number: "1,23,456.78", money: "₹1,23,456.78", date: "25/12/2026", time: "3:30 pm" },
      layouts: [
        { kind: "xkb", id: "us" },
        { kind: "xkb", id: "in+tam" },
      ],
      available_layouts: [
        { id: "us", label: "English (US)" },
        { id: "in+tam", label: "Tamil" },
        { id: "fr", label: "French" },
      ],
      ims: [{ id: "pinyin", label: "Chinese (Pinyin)", on: false }],
      fcitx5_installed: true,
    } satisfies LangInfoReply,
  },
  time: {
    time_info: {
      ntp: true,
      can_ntp: true,
      zone: "Asia/Kolkata",
      zones: ["America/New_York", "Asia/Kolkata", "Europe/London"],
    } satisfies TimeInfoReply,
  },
  apps: {
    apps_defaults_list: {
      rows: [
        {
          kind: "browser",
          label: "Web browser",
          current: "firefox.desktop",
          candidates: [{ desktop_id: "firefox.desktop", name: "Firefox" }],
        },
      ],
    } satisfies AppsDefaultsReply,
    apps_startup_list: {
      apps: [{ desktop_id: "org.example.Chat.desktop", name: "Chat", on: true, locked: false }],
      addable: [{ desktop_id: "org.example.Notes.desktop", name: "Notes" }],
    } satisfies AppsStartupReply,
    apps_permissions: {
      apps: [{ app_id: "org.example.Maps", name: "Maps", grants: [{ table: "location", label: "Location" }] }],
    } satisfies AppsPermissionsReply,
  },
  updates: {
    updates_info: {
      available: true,
      words: "",
      mode: "manual",
      window_from_hour: 1,
      window_to_hour: 5,
      safety_kind: "",
      safety_words: "Each update can be undone.",
      pending: [{ id: "p1", name: "Firefox 141", size_words: "80 MB", whats_new: "Faster pages." }],
      history: [{ id: "u1", name: "Firefox 140", when: "Yesterday", can_go_back: true }],
      safe_steps: ["A copy is kept first."],
      major: null,
    } satisfies UpdatesReply,
    updates_channel_info: { available: true, channel: "stable", version: "0.4.0", words: "" },
  },
  security: {
    security_info: {
      rows: [{ name: "Firewall", state: "On", explanation: "Other computers can't reach this one uninvited." }],
    } satisfies SecurityInfoReply,
  },
  developers: { dev_info: { show_me_how: false, ssh: { enabled: false, active: false } } satisfies DevInfoReply },
  about: {
    about_info: {
      title: "Plutos OS 0.4.0",
      cpu: "8 cores",
      memory: "16 GB",
      model: "ThinkPad",
      memory_words: "16 GB of memory",
      disk: "256 GB",
    } satisfies AboutInfoReply,
  },
};

for (const p of PAGES) {
  test(`Settings, ${p.label}: axe finds nothing serious`, async ({ page }) => {
    const broke: string[] = [];
    page.on("pageerror", (e) => broke.push(e.message));
    await mountApp(page, "settings", {
      page: p.id,
      replies: { prefs_get: { int: 1 }, ...SETTINGS_PAGES[p.id] },
    });
    await expect(page.getByRole("heading", { level: 1, name: p.label })).toBeVisible();
    // The page has drawn what the host answered (each draws its sections then).
    await expect(page.getByRole("heading", { level: 2 }).first()).toBeVisible();
    expect(broke).toEqual([]);
    expect(await serious(page)).toEqual([]);
  });
}
