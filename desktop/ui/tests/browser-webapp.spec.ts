// A ready-made web app's window (pikko-browser --web-app): Plutos Browser's
// chrome with the app's name and the real site where the address bar would
// be. The host's side is tested in the rig
// (desktop/docker/cc-tests/t_browser_webapp.sh).
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { BrowserState } from "../src/gen/apps/BrowserState";
import type { BrowserTools } from "../src/gen/apps/BrowserTools";
import type { TabView } from "../src/gen/apps/TabView";
import type { WebAppView } from "../src/gen/apps/WebAppView";
import { appCalls, emitApp, mountApp } from "./harness";

const GMAIL: WebAppView = {
  name: "Gmail",
  notice: "Gmail is a website run by Google. Plutos didn't make it, and isn't a partner of Google.",
  sign_in_refused: false,
  problem: null,
};
const TOOLS: BrowserTools = {
  zoom: 1,
  find: null,
  ask: null,
  popover: null,
  downloads: [],
  bookmarks: [],
  bookmarked: false,
  reader: false,
};
const tab = (t: Partial<TabView> = {}): TabView => ({
  id: 1,
  title: "Inbox (3)",
  url: "https://mail.google.com/mail/u/0/",
  loading: false,
  security: "secure",
  can_back: false,
  can_forward: false,
  pinned: false,
  muted: false,
  group: null,
  note: null,
  needs_firefox: null,
  ...t,
});
const state = (tabs: TabView[], app: Partial<WebAppView> = {}, tools: Partial<BrowserTools> = {}): BrowserState => ({
  window: 0,
  private: false,
  tabs,
  front: tabs.at(-1)!.id,
  refused: false,
  web_app: { ...GMAIL, ...app },
  tools: { ...TOOLS, ...tools },
});

async function open(page: Page, first: BrowserState) {
  await mountApp(page, "browser", { replies: { browser_ready: first } });
  await page.waitForFunction(() => window.__mockApp!.calls.some((c) => c.call === "browser_ready"));
}

test("the bar names the app and the real site, with nothing to type in", async ({ page }) => {
  await open(page, state([tab()]));
  const bar = page.getByRole("toolbar", { name: "Gmail" });
  await expect(bar.getByText("Gmail", { exact: true })).toBeVisible();
  await expect(bar.getByRole("group", { name: "Site" })).toContainText("mail.google.com");
  await expect(page.getByTestId("security")).toHaveAccessibleName("Secure connection");
  await expect(page.getByRole("combobox")).toHaveCount(0);
  await expect(page.getByRole("tab")).toHaveCount(0);
  for (const name of ["New tab", "Bookmark this page"]) {
    await expect(page.getByRole("button", { name })).toHaveCount(0);
  }
  // A sign-in that passes through another site says so.
  await emitApp(page, { event: "browser_state", data: state([tab({ url: "https://login.example.com/saml", title: "Gmail" })]) });
  await expect(bar.getByRole("group", { name: "Site" })).toContainText("login.example.com");
  await expect(page).toHaveScreenshot("browser-webapp.png");
  const r = await new AxeBuilder({ page }).analyze();
  expect(r.violations.filter((v) => v.impact === "serious" || v.impact === "critical")).toEqual([]);
});

test("the browser's keys for tabs and the address do nothing, and closing the page closes the window", async ({ page }) => {
  await open(page, state([tab()]));
  for (const keys of ["Control+t", "Control+Shift+t", "Control+l", "Control+w"]) await page.keyboard.press(keys);
  await expect
    .poll(async () => (await appCalls(page)).map((c) => c.call).filter((c) => c === "browser_tab" || c === "app_request_close"))
    .toEqual(["app_request_close"]);
});

test("a page the site opened in a new window shows the strip, and can be closed", async ({ page }) => {
  await open(page, state([tab(), tab({ id: 2, title: "A message" })]));
  await expect(page.getByRole("tab")).toHaveCount(2);
  await expect(page.getByRole("button", { name: "New tab" })).toHaveCount(0);
  await page.keyboard.press("Control+w");
  await expect
    .poll(async () => (await appCalls(page)).filter((c) => c.call === "browser_tab"))
    .toEqual([{ call: "browser_tab", args: { op: { op: "close", id: 2 } } }]);
});

test("when Google refuses the sign-in, the app says so and offers Firefox", async ({ page }) => {
  await open(page, state([tab({ url: "https://accounts.google.com/v3/signin/rejected" })], { sign_in_refused: true }));
  const bar = page.getByRole("region", { name: "Site compatibility" });
  await expect(bar).toContainText("Google didn't accept the sign-in here. You can use Gmail in Firefox instead.");
  await bar.getByRole("button", { name: "Open in Firefox" }).click();
  await expect
    .poll(async () => (await appCalls(page)).filter((c) => c.call === "browser_menu"))
    .toEqual([{ call: "browser_menu", args: { item: "open_in_firefox" } }]);
});

test("a link that couldn't open in the web browser says why", async ({ page }) => {
  await open(page, state([tab()], { problem: "Firefox isn't installed." }));
  await expect(page.getByRole("alert")).toHaveText("That link opens in your web browser. Firefox isn't installed.");
});

test("the menu and About are the app's own", async ({ page }) => {
  await mountApp(page, "browser/popover", { replies: { browser_ready: state([tab()], {}, { popover: "menu" }) } });
  const menu = page.getByRole("menu", { name: "Gmail menu" });
  await expect(menu.getByRole("menuitem", { name: "Open in Firefox" })).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "New private window" })).toHaveCount(0);
  await expect(menu.getByRole("menuitem", { name: "Bookmarks" })).toHaveCount(0);
  await expect(menu.getByRole("menuitem", { name: "About Gmail" })).toBeVisible();
  await emitApp(page, { event: "browser_state", data: state([tab()], {}, { popover: "about" }) });
  await expect(page.getByRole("heading", { name: "Gmail" })).toBeVisible();
  await expect(page.getByText(GMAIL.notice)).toBeVisible();
});
