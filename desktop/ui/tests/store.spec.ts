// The App store, a white window (board: PvAppStore). An app's page is white:
// its icon, name and one quiet line, Install the one --brand button, "What it
// can do" and "Where to get it" as rows, the chosen source on --chosen-fill,
// and a verified publisher a --working dot beside the words. Every answer
// comes from the host, here src/lib/mock-appbridge.ts with canned replies
// (the real one is Rust, desktop/apps/store). 1000 x 680 is the window's size.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { appCalls, emitApp, mountApp } from "./harness";

const REACH = { offline: false, snap_down: false, failed: [], offline_line: null, snap_line: null };
const ICON = "pikko://app/store/generic.svg";
const PHOTO = {
  source: "flatpak",
  source_label: "Flathub",
  id: "org.example.PhotoEditor",
  name: "Photo editor",
  summary: "Crop, colour and fix photos",
  icon: ICON,
  verified: true,
  size_text: "96 MB",
};
const PHOTO_APT = { ...PHOTO, source: "apt", source_label: "Ubuntu", id: "photo-editor", verified: false, size_text: "" };
const VIEWER = {
  source: "snap",
  source_label: "Snap Store",
  id: "picture-viewer",
  name: "Picture viewer",
  summary: "Look through your pictures",
  icon: ICON,
  verified: false,
  size_text: "41 MB",
};
const DETAIL = {
  source: "flatpak",
  source_label: "Flathub",
  id: "org.example.PhotoEditor",
  name: "Photo editor",
  download_text: "96 MB",
  installed_text: "310 MB",
  permissions: [
    { words: "Can see and change the files in your Pictures folder", level: "notice" },
    { words: "Can use the internet", level: "info" },
  ],
  // As the helper answers a Flatpak (pikko_appsrc::answers_in_words).
  answers: [
    { what: "See your files", answer: "Some of your folders", level: "notice" },
    { what: "Use the internet", answer: "Yes", level: "info" },
    { what: "Use your camera", answer: "Asks each time", level: "info" },
    { what: "Use your microphone", answer: "No", level: "info" },
    { what: "See your other windows", answer: "No", level: "info" },
    { what: "Run programs outside its sandbox", answer: "No", level: "info" },
  ],
  needs_snap_service: false,
  steps: [],
};
const REPLIES = {
  store_refresh: REACH,
  store_installed: { apps: [], web_apps: [], ready_apps: [], failed: [] },
  store_made_apps: { apps: [] },
  store_search: { ...REACH, rows: [{ default: PHOTO, others: [PHOTO_APT] }, { default: VIEWER, others: [] }] },
  store_detail: DETAIL,
  store_install: { state: "waiting", message: "" },
};

const WHITE = "rgb(255, 255, 255)";
const INK = "rgb(18, 21, 28)";
const BRAND = "rgb(31, 79, 196)";
const CHOSEN = "rgb(231, 238, 252)";
const WORKING = "rgb(23, 138, 108)";
const NEEDS_YOU = "rgb(229, 72, 77)";

async function serious(page: Page) {
  const r = await new AxeBuilder({ page }).analyze();
  return r.violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
}

const style = (page: Page, selector: string, prop: string, pseudo?: string) =>
  page.locator(selector).first().evaluate((el, [p, ps]) => getComputedStyle(el, ps ?? null).getPropertyValue(p!), [prop, pseudo] as const);

async function results(page: Page, replies: Record<string, unknown> = REPLIES) {
  await mountApp(page, "store", { replies });
  await page.getByRole("searchbox", { name: "Search for apps" }).fill("photo");
  await page.getByRole("button", { name: "Search" }).click();
  await expect(page.getByRole("list", { name: "Results" }).getByRole("listitem")).toHaveCount(2);
  // No hover over what is checked or drawn.
  await page.mouse.move(0, 0);
}

async function photoPage(page: Page) {
  await results(page);
  await page.getByRole("button", { name: /^Photo editor/ }).click();
  await expect(page.getByRole("heading", { name: "What it can do" })).toBeVisible();
  await page.mouse.move(0, 0);
}

test("the store is a white window, and a search lists apps as rows", async ({ page }) => {
  await results(page);
  expect(await style(page, ".app-frame", "background-color")).toBe(WHITE);
  expect(await style(page, ".app-frame", "color")).toBe(INK);
  // Search is the page's one main action.
  expect(await style(page, ".searchbar .go", "background-color")).toBe(BRAND);
  expect(await style(page, ".searchbar .go", "color")).toBe(WHITE);
  // The chosen section on the chosen fill.
  expect(await style(page, '.seg[aria-checked="true"]', "background-color")).toBe(CHOSEN);
  // A verified publisher: ink words with a --working dot, not coloured text.
  const verified = page.getByText("Verified publisher");
  await expect(verified).toHaveCount(1);
  expect(await style(page, ".row .verified", "color")).not.toBe(WORKING);
  expect(await style(page, ".row .verified", "background-color", "::before")).toBe(WORKING);
  expect(await serious(page)).toEqual([]);
  await expect(page).toHaveScreenshot("store-results.png");
});

test("a source that can't answer shows what it knows, as lines", async ({ page }) => {
  await results(page, { ...REPLIES, store_detail: { ...DETAIL, answers: [] } });
  await page.getByRole("button", { name: /^Photo editor/ }).click();
  await expect(page.getByRole("list", { name: "What it can do" }).getByRole("listitem")).toHaveText([
    "Can see and change the files in your Pictures folder",
    "Can use the internet",
  ]);
});

test("an app's page: Install the one blue button, what it can do and where to get it as rows", async ({ page }) => {
  await photoPage(page);
  await expect(page.getByRole("heading", { level: 2, name: "Photo editor" })).toBeVisible();
  await expect(page.getByText("Crop, colour and fix photos")).toBeVisible();
  const install = page.getByRole("button", { name: "Install" });
  expect(await install.evaluate((el) => getComputedStyle(el).backgroundColor)).toBe(BRAND);
  expect(await install.evaluate((el) => getComputedStyle(el).color)).toBe(WHITE);
  // The only --brand fill on the page is Install.
  const blue = await page.evaluate(
    (b) => [...document.querySelectorAll("button")].filter((el) => getComputedStyle(el).backgroundColor === b).map((el) => el.textContent),
    BRAND,
  );
  expect(blue).toEqual(["Install"]);

  // As drawn (PvAppStore): each question with its answer, quiet, at the end.
  const can = page.getByRole("list", { name: "What it can do" }).getByRole("listitem");
  await expect(can).toHaveText([
    "See your filesSome of your folders",
    "Use the internetYes",
    "Use your cameraAsks each time",
    "Use your microphoneNo",
    "See your other windowsNo",
    "Run programs outside its sandboxNo",
  ]);
  expect(await can.nth(2).locator(".line-answer").evaluate((el) => getComputedStyle(el).color)).toBe("rgb(102, 109, 124)");

  const where = page.getByRole("radiogroup", { name: "Where to get it" });
  await expect(where.getByRole("radio")).toHaveCount(2);
  const flathub = where.getByRole("radio", { name: /^Flathub/ });
  await expect(flathub).toHaveAttribute("aria-checked", "true");
  await expect(flathub).toContainText("96 MB");
  await expect(flathub).toContainText("Verified publisher");
  expect(await flathub.evaluate((el) => getComputedStyle(el).backgroundColor)).toBe(CHOSEN);
  // On the chosen fill the answer is ink (--quiet there is 4.46:1).
  expect(await flathub.locator(".line-answer").evaluate((el) => getComputedStyle(el).color)).toBe(INK);
  const ubuntu = where.getByRole("radio", { name: /^Ubuntu/ });
  await expect(ubuntu).toHaveAttribute("aria-checked", "false");
  expect(await ubuntu.evaluate((el) => getComputedStyle(el).backgroundColor)).not.toBe(CHOSEN);

  expect(await serious(page)).toEqual([]);
  await expect(page).toHaveScreenshot("store-app.png");

  // The arrows move the choice, and the page asks for that source's details.
  await flathub.focus();
  await page.keyboard.press("ArrowDown");
  await expect(where.getByRole("radio", { name: /^Ubuntu/ })).toHaveAttribute("aria-checked", "true");
  await expect(where.getByRole("radio", { name: /^Ubuntu/ })).toBeFocused();
  await expect
    .poll(async () => (await appCalls(page)).filter((c) => c.call === "store_detail").map((c) => (c as { args: { source: string } }).args.source))
    .toEqual(["flatpak", "apt"]);
});

test("installing: one call, the wait a --needs-you dot beside the words, then how it ended", async ({ page }) => {
  await photoPage(page);
  const install = page.getByRole("button", { name: "Install" });
  await install.click();
  // The second click lands on a button that is now busy (aria-disabled).
  await install.click({ force: true });
  const waiting = page.getByRole("status").filter({ hasText: "Waiting for your OK in the dock" });
  await expect(waiting).toBeVisible();
  expect(await waiting.evaluate((el) => getComputedStyle(el).color)).toBe(INK);
  expect(await waiting.evaluate((el) => getComputedStyle(el, "::before").backgroundColor)).toBe(NEEDS_YOU);
  expect((await appCalls(page)).filter((c) => c.call === "store_install")).toHaveLength(1);

  await emitApp(page, {
    event: "settled",
    data: {
      action: "install",
      source: "flatpak",
      id: PHOTO.id,
      how: "approved",
      message: "Photo editor is installed.",
      installed: { apps: [{ source: "flatpak", source_label: "Flathub", id: PHOTO.id, name: "Photo editor", icon: ICON }], web_apps: [], ready_apps: [], failed: [] },
    },
  });
  await expect(page.locator('[data-part="notice"]')).toHaveText("Photo editor is installed.");
  const mark = page.locator(".installed-mark");
  await expect(mark).toHaveText("Installed");
  await expect(mark).toBeVisible();
  expect(await mark.evaluate((el) => getComputedStyle(el).color)).toBe(INK);
  expect(await mark.evaluate((el) => getComputedStyle(el, "::before").backgroundColor)).toBe(WORKING);
  await expect(page.getByRole("button", { name: "Remove" })).toBeVisible();
});

const ready = (here: boolean) => [
  { id: "org.pikkoos.WebApp.GitHub", name: "GitHub", site: "https://github.com/", shown_site: "github.com", owner: "GitHub", here },
  { id: "org.pikkoos.WebApp.Gmail", name: "Gmail", site: "https://mail.google.com/", shown_site: "mail.google.com", owner: "Google", here: true },
];

test("websites: a ready-made app is removed and added back, and says whose website it is", async ({ page }) => {
  await mountApp(page, "store", {
    replies: {
      ...REPLIES,
      store_installed: { apps: [], web_apps: [], ready_apps: ready(true), failed: [] },
      store_web_app_remove: { web_apps: [], ready_apps: ready(false) },
      store_web_app_add: { web_apps: [], ready_apps: ready(true) },
    },
  });
  await page.getByRole("radio", { name: "Websites" }).click();
  const list = page.getByRole("list", { name: "Ready-made apps" });
  await expect(list.locator(".row-sum")).toHaveText(["github.com, run by GitHub", "mail.google.com, run by Google"]);
  await expect(list.locator(".web-icon.art > svg")).toHaveCount(2);
  await expect(page.locator(".web-note")).toContainText("Plutos didn't make them");
  await page.mouse.move(0, 0);
  await expect(page.locator(".app-frame")).toHaveScreenshot("store-websites.png");
  expect(await serious(page)).toEqual([]);

  await page.getByRole("button", { name: "Remove GitHub" }).click();
  await page.getByRole("button", { name: "Add GitHub" }).click();
  await expect(page.getByRole("button", { name: "Remove GitHub" })).toBeVisible();
  const asked = (await appCalls(page)).filter((c) => c.call.startsWith("store_web_app"));
  expect(asked).toEqual([
    { call: "store_web_app_remove", args: { id: "org.pikkoos.WebApp.GitHub" } },
    { call: "store_web_app_add", args: { name: "GitHub", site: "https://github.com/" } },
  ]);
});

test("an error says so in ink with a --needs-you dot", async ({ page }) => {
  await results(page);
  await page.evaluate(() => {
    window.__mockApp!.replies.store_detail = { err: "The app's details couldn't be read." };
  });
  await page.getByRole("button", { name: /^Picture viewer/ }).click();
  const alert = page.getByRole("alert");
  await expect(alert).toHaveText("The app's details couldn't be read.");
  expect(await alert.evaluate((el) => getComputedStyle(el).color)).toBe(INK);
  expect(await alert.evaluate((el) => getComputedStyle(el, "::before").backgroundColor)).toBe(NEEDS_YOU);
  expect(await serious(page)).toEqual([]);
});

test("high contrast: the chosen source keeps an ink ring and quiet text deepens", async ({ page }) => {
  await photoPage(page);
  await page.evaluate(() => document.documentElement.setAttribute("data-hc", ""));
  const chosen = page.getByRole("radio", { name: /^Flathub/ });
  expect(await chosen.evaluate((el) => getComputedStyle(el).boxShadow)).toContain(INK);
  expect(await style(page, ".detail-sum", "color")).toBe("rgb(74, 80, 96)");
  // Lines turn ink.
  expect(await style(page, ".perm + .perm", "border-top-color")).toBe(INK);
  expect(await serious(page)).toEqual([]);
});
