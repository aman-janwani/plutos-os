// Plutos Browser's chrome, Task 45c: the tab strip, the address bar's
// suggestions (from this computer's history and bookmarks, answered by the
// host's browser_suggest), the first-run search engine choice and the restart
// bar. The page keeps nothing itself: every tab change is a browser_tab call
// and the host's browser_state event says what is shown.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { appCalls, emitApp, mountApp } from "./harness";

const tab = (id: number, title: string, url: string) => ({
  id,
  title,
  url,
  loading: false,
  security: "secure",
  can_back: false,
  can_forward: false,
  pinned: false,
  muted: false,
  group: null,
});

const THREE = {
  event: "browser_state",
  data: {
    window: 1,
    tabs: [
      tab(1, "Plutos docs", "https://plutos.example/docs"),
      tab(2, "Weather", "https://weather.example/"),
      tab(3, "", "https://empty-title.example/"),
    ],
    front: 2,
    refused: false,
  },
};

const strip = (page: Page) => page.getByRole("tablist", { name: "Tabs" });
const bar = (page: Page) => page.getByRole("combobox", { name: "Address" });
const tabCalls = async (page: Page) =>
  (await appCalls(page)).filter((c) => c.call === "browser_tab").map((c) => ("args" in c ? c.args : null));

/** Opens the chrome and waits until it listens for the host's events. */
async function mountBrowser(page: Page, opts: Parameters<typeof mountApp>[2] = {}) {
  await mountApp(page, "browser", opts);
  await page.getByRole("button", { name: "New tab" }).waitFor();
  await page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => setTimeout(done, 50))));
}

async function serious(page: Page) {
  const r = await new AxeBuilder({ page }).analyze();
  return r.violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
}

test("the tab strip shows the host's tabs and sends every change", async ({ page }) => {
  await mountBrowser(page);
  await emitApp(page, THREE);
  const tabs = strip(page).getByRole("tab");
  await expect(tabs).toHaveCount(3);
  await expect(tabs.nth(0)).toHaveText("Plutos docs");
  await expect(tabs.nth(2)).toHaveText("empty-title.example", { useInnerText: true });
  await expect(tabs.nth(1)).toHaveAttribute("aria-selected", "true");
  await expect(tabs.nth(0)).toHaveAttribute("aria-selected", "false");

  await tabs.nth(0).click();
  // The close mark is for the pointer; the keyboard closes with Delete or Ctrl+W.
  await page.getByTitle("Close Weather").click();
  await page.getByRole("button", { name: "New tab" }).click();
  expect(await tabCalls(page)).toEqual([
    { op: { op: "switch", id: 1 } },
    { op: { op: "close", id: 2 } },
    { op: { op: "new" } },
  ]);

  // The keyboard: arrows move along the strip, Ctrl+Shift+arrow moves a tab,
  // Ctrl+T, Ctrl+W and Ctrl+Shift+T as in every browser.
  await tabs.nth(1).focus();
  await page.keyboard.press("ArrowRight");
  await expect(tabs.nth(2)).toBeFocused();
  await page.keyboard.press("Control+Shift+ArrowLeft");
  await page.keyboard.press("Control+t");
  await page.keyboard.press("Control+w");
  await page.keyboard.press("Control+Shift+T");
  expect((await tabCalls(page)).slice(3)).toEqual([
    { op: { op: "move", id: 3, to: 1 } },
    { op: { op: "new" } },
    { op: { op: "close", id: 2 } },
    { op: { op: "reopen" } },
  ]);

  // The window title follows the front tab.
  const titles = (await appCalls(page)).filter((c) => c.call === "app_set_title");
  expect(titles.at(-1)).toEqual({ call: "app_set_title", args: { title: "Weather" } });
  expect(await serious(page)).toEqual([]);
});

test("suggestions come from the host and pick a page or a search", async ({ page }) => {
  await mountBrowser(page, {
    replies: {
      browser_suggest: [
        { kind: "search", words: "plutos" },
        { kind: "open", url: "https://plutos.example/blog", title: "Plutos blog" },
        { kind: "open", url: "https://plutos.example/docs", title: "Plutos docs" },
      ],
    },
  });
  await emitApp(page, THREE);
  await bar(page).fill("plutos");
  const list = page.getByRole("listbox", { name: "Suggestions" });
  const options = list.getByRole("option");
  await expect(options).toHaveCount(3);
  await expect(options.nth(0)).toContainText("Search for “plutos”");
  await expect(options.nth(1)).toContainText("Plutos blog");
  await expect(options.nth(1)).toContainText("plutos.example/blog");
  const asked = (await appCalls(page)).filter((c) => c.call === "browser_suggest");
  expect(asked.at(-1)).toEqual({ call: "browser_suggest", args: { text: "plutos" } });

  // Arrow down twice and Enter opens the second page.
  await bar(page).press("ArrowDown");
  await bar(page).press("ArrowDown");
  await expect(options.nth(1)).toHaveAttribute("aria-selected", "true");
  await expect(bar(page)).toHaveAttribute("aria-activedescendant", (await options.nth(1).getAttribute("id"))!);
  await bar(page).press("Enter");
  await expect(list).toBeHidden();
  let nav = (await appCalls(page)).filter((c) => c.call === "browser_navigate");
  expect(nav.at(-1)).toEqual({ call: "browser_navigate", args: { input: "https://plutos.example/blog" } });

  // Picking the search always searches, even for words that look like an address.
  await bar(page).fill("plutos");
  await options.nth(0).click();
  nav = (await appCalls(page)).filter((c) => c.call === "browser_navigate");
  expect(nav.at(-1)).toEqual({ call: "browser_navigate", args: { input: "? plutos" } });

  // Escape closes the list and puts the front tab's address back.
  await bar(page).fill("plu");
  await expect(list).toBeVisible();
  await bar(page).press("Escape");
  await expect(list).toBeHidden();
  await expect(bar(page)).toHaveValue("https://weather.example/");
  expect(await serious(page)).toEqual([]);
});

test("first run asks for a search engine, DuckDuckGo first and chosen", async ({ page }) => {
  await mountBrowser(page);
  await emitApp(page, THREE);
  await emitApp(page, {
    event: "browser_first_run",
    data: {
      engines: [
        { id: "duckduckgo", name: "DuckDuckGo" },
        { id: "startpage", name: "Startpage" },
        { id: "brave", name: "Brave Search" },
      ],
    },
  });
  const dialog = page.getByRole("dialog", { name: "Which search engine should Plutos Browser use?" });
  await expect(dialog).toBeVisible();
  const choices = dialog.getByRole("radio");
  await expect(choices).toHaveCount(3);
  await expect(choices.nth(0)).toHaveAccessibleName("DuckDuckGo");
  await expect(choices.nth(0)).toBeChecked();
  expect(await serious(page)).toEqual([]);

  await dialog.getByRole("radio", { name: "Brave Search" }).check();
  await dialog.getByRole("button", { name: "Continue" }).click();
  await expect(dialog).toBeHidden();
  const chosen = (await appCalls(page)).filter((c) => c.call === "browser_first_run");
  expect(chosen).toEqual([{ call: "browser_first_run", args: { engine: "brave" } }]);
});

test("the restart bar finishes an update", async ({ page }) => {
  await mountBrowser(page);
  await emitApp(page, THREE);
  await expect(page.getByText("Restart to finish an update")).toHaveCount(0);
  await emitApp(page, { event: "browser_update", data: { restart: true } });
  const status = page.getByRole("status").filter({ hasText: "Restart to finish an update" });
  await expect(status).toBeVisible();
  await status.getByRole("button", { name: "Restart" }).click();
  // A restart that a page held back says so.
  await emitApp(page, {
    event: "browser_update",
    data: { restart: true, note: "Plutos Browser didn't restart: a page asked to stay open." },
  });
  await expect(status).toContainText("Plutos Browser didn't restart: a page asked to stay open.");
  expect((await appCalls(page)).filter((c) => c.call === "browser_restart")).toEqual([{ call: "browser_restart" }]);
  expect(await serious(page)).toEqual([]);
});

test("a form is never sent again without a yes", async ({ page }) => {
  await mountBrowser(page);
  await emitApp(page, THREE);
  await emitApp(page, { event: "browser_resend", data: { tab: 2, site: "weather.example" } });
  const bar = page.getByRole("alertdialog", { name: "Send the form on weather.example again?" });
  await expect(bar).toBeVisible();
  await expect(bar).toContainText("This page was made by sending a form.");
  expect(await serious(page)).toEqual([]);
  await bar.getByRole("button", { name: "Don't send" }).click();
  await expect(bar).toBeHidden();
  await emitApp(page, { event: "browser_resend", data: { tab: 2, site: "weather.example" } });
  await page.getByRole("button", { name: "Send again" }).click();
  const answers = (await appCalls(page)).filter((c) => c.call === "browser_resend");
  expect(answers).toEqual([
    { call: "browser_resend", args: { send: false } },
    { call: "browser_resend", args: { send: true } },
  ]);
});
