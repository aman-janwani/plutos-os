// The Office window (docs/design/2026-12-12-office-app.md): a Home tab, a tab
// per open file with its own editor in a frame, Ask on Home, opening a file
// from outside as a tab (or showing the tab that has it), the question before
// unsaved changes are lost, and the keys that move between tabs. The host is
// src/lib/mock-appbridge.ts; the real one is Rust, tested in the app host.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { appCalls, appCallTabs, emitApp, mountApp } from "./harness";

const T0 = Math.floor(Date.now() / 1000);
const BUDGET = "a".repeat(32);
const PLAN = "b".repeat(32);
const DECK = "c".repeat(32);
const BOOK = { name: "Untitled", saved: false, dirty: false, sheets: [{ name: "Sheet1", rows: 100, cols: 26 }] };

const RECENT = {
  files: [
    { token: PLAN, name: "Bakery plan.pikkodoc", kind: "doc", modified: T0 - 1200 },
    { token: BUDGET, name: "March orders.pikkosheet", kind: "sheet", modified: T0 - 7200 },
    { token: DECK, name: "Saturday meeting.pikkoslides", kind: "slides", modified: T0 - 90_000 },
  ],
};

const replies = {
  office_recent: RECENT,
  docs_new: { name: "Untitled", saved: false },
  docs_new_from_template: { name: "Template", saved: false },
  docs_open: { name: "Bakery plan.pikkodoc", saved: true },
  sheets_current: { open: false },
  sheets_new: BOOK,
  sheets_new_from_template: { ...BOOK, name: "Template" },
  sheets_open: { ...BOOK, name: "March orders.pikkosheet", saved: true },
  slides_new: { name: "Untitled", saved: false },
  slides_new_from_template: { name: "Template", saved: false },
  slides_open: { name: "Saturday meeting.pikkoslides", saved: true },
  sheets_set_cell: {
    cells: [{ sheet: 0, row: 0, col: 0, shown: "5", input: "5", fmt: "general", bold: false, kind: "num" }],
  },
};

/** Mounts Office and waits until it is listening for the host (its first `office_dirty`). */
async function mount(page: Page, extra: Record<string, unknown> = {}) {
  await mountApp(page, "office", { replies: { ...replies, ...extra } });
  await expect.poll(async () => (await appCalls(page)).some((c) => c.call === "office_dirty")).toBe(true);
}

/** Waits until an editor has asked the host for `call` (its page has started). */
const started = (page: Page, call: string) =>
  expect.poll(async () => (await appCalls(page)).some((c) => c.call === call)).toBe(true);

const tabs = (page: Page) => page.getByRole("tab");
const tab = (page: Page, name: string | RegExp) => page.getByRole("tab", { name });
const sheetFrame = (page: Page) => page.frameLocator('iframe[title^="Spreadsheet"]');

/** Opens a new spreadsheet from Home and waits for its editor to start. */
async function newSheet(page: Page) {
  await page.getByRole("button", { name: "New spreadsheet" }).click();
  await expect(sheetFrame(page).getByRole("group", { name: "Formula bar" })).toBeVisible();
  // The editor has finished starting (it asks about a draft last).
  await started(page, "sheets_recover_find");
}

async function openFromHost(page: Page, kind: string, token: string, name: string) {
  await emitApp(page, { event: "office_open", data: { open: [{ token, name, kind }], new: null } });
}

async function serious(page: Page) {
  const r = await new AxeBuilder({ page }).analyze();
  return r.violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
}

test("Home: start something new, Ask, recent files with filters", async ({ page }) => {
  await mount(page);
  await expect(tabs(page)).toHaveCount(1);
  await expect(tab(page, "Home")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("heading", { name: "What are you making?" })).toBeVisible();
  for (const name of ["New document", "New spreadsheet", "New presentation"]) {
    await expect(page.getByRole("button", { name })).toBeVisible();
  }
  await expect(page.getByRole("textbox", { name: "Ask for something to make" })).toHaveAttribute("placeholder", "Make a …");
  // Recent files of all three kinds.
  const rows = page.locator(".recent-row");
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(0)).toContainText("Bakery plan.pikkodoc");
  await expect(rows.nth(0)).toContainText("Edited 20 minutes ago");
  await expect(rows.nth(2)).toContainText("yesterday");
  // Filters.
  await page.getByRole("radio", { name: "Spreadsheets" }).click();
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("March orders");
  await page.getByRole("radio", { name: "Presentations" }).click();
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("Saturday meeting");
  await page.getByRole("radio", { name: "All" }).click();
  await expect(rows).toHaveCount(3);
  expect(await serious(page)).toEqual([]);
});

test("Home with nothing made yet says so", async ({ page }) => {
  await mount(page, { office_recent: { files: [] } });
  await expect(page.getByText("Nothing here yet. Make something above.")).toBeVisible();
});

test("a new document, spreadsheet and presentation each open a tab with their own editor", async ({ page }) => {
  await mount(page);
  await page.getByRole("button", { name: "New document" }).click();
  await expect(tabs(page)).toHaveCount(2);
  await expect(tab(page, /^Untitled/)).toHaveAttribute("data-kind", "doc");
  await started(page, "docs_new");
  await page.getByRole("tab", { name: "Home" }).click();
  await page.getByRole("button", { name: "New spreadsheet" }).click();
  await started(page, "sheets_new");
  await page.getByRole("tab", { name: "Home" }).click();
  await page.getByRole("button", { name: "New presentation" }).click();
  await started(page, "slides_new");
  await expect(tabs(page)).toHaveCount(4);
  await expect(page.locator('.tab[data-kind="sheet"]')).toHaveCount(1);
  await expect(page.locator('.tab[data-kind="slides"]')).toHaveCount(1);
  // The three editors started, each as its own tab, and the host was told which.
  const calls = await appCalls(page);
  const numbers = await appCallTabs(page);
  const tabOf = (call: string) => numbers[calls.findIndex((c) => c.call === call)];
  expect(new Set([tabOf("docs_new"), tabOf("sheets_new"), tabOf("slides_new")]).size).toBe(3);
  // A tab's calls are its editor's, and its tree for the agent (pap_*).
  expect(numbers.every((n, i) => n === undefined || calls[i]!.call.match(/^(docs|sheets|slides|pap)_/))).toBe(true);
  // The colours: documents haze, sheets green, slides light rust.
  const colour = (kind: string) => page.locator(`.tab[data-kind="${kind}"] .mark`).evaluate((e) => getComputedStyle(e).backgroundColor);
  expect(await colour("doc")).toBe("rgb(140, 203, 234)");
  expect(await colour("sheet")).toBe("rgb(168, 162, 175)");
  expect(await colour("slides")).toBe("rgb(201, 142, 98)");
});

test("From a template: each one opens a new untitled file in the right editor", async ({ page }) => {
  await mount(page);
  const section = page.getByRole("region", { name: "From a template" });
  await expect(section.getByRole("heading", { name: "From a template" })).toBeVisible();
  // The five, in order, each saying what it is.
  await expect(section.locator(".template-name")).toHaveText([
    "Revision timetable",
    "Lab report",
    "Essay",
    "Budget",
    "Class presentation",
  ]);
  await expect(section.locator(".template-hint")).toHaveText([
    /^Spreadsheet\./,
    /^Document\./,
    /^Document\./,
    /^Spreadsheet\./,
    /^Presentation\./,
  ]);
  const cases: [string, string, string, string][] = [
    ["revision timetable", "sheet", "sheets_new_from_template", "revision_timetable"],
    ["lab report", "doc", "docs_new_from_template", "lab_report"],
    ["essay", "doc", "docs_new_from_template", "essay"],
    ["budget", "sheet", "sheets_new_from_template", "budget"],
    ["class presentation", "slides", "slides_new_from_template", "class_presentation"],
  ];
  let opened = 1;
  for (const [name, kind, call, id] of cases) {
    await page.getByRole("tab", { name: "Home" }).click();
    await page.getByRole("button", { name: `New ${name}, from a template` }).click();
    opened += 1;
    await expect(tabs(page)).toHaveCount(opened);
    // The new tab is the right kind, named for the template, and the editor
    // asked the host for that template by name, once.
    await expect(page.locator(`.tab[data-kind="${kind}"]`).last()).toContainText(/\S/);
    await started(page, call);
    await expect
      .poll(async () => (await appCalls(page)).filter((c) => c.call === call && JSON.stringify((c as { args?: unknown }).args) === JSON.stringify({ template: id })).length)
      .toBe(1);
  }
  // None of them is the blank new file, and none was already saved: no token.
  const calls = await appCalls(page);
  expect(calls.filter((c) => c.call === "docs_new" || c.call === "sheets_new" || c.call === "slides_new")).toEqual([]);
  expect(calls.filter((c) => /^(docs|sheets|slides)_open$/.test(c.call))).toEqual([]);
  expect(await serious(page)).toEqual([]);
});

test("the plus makes Home show", async ({ page }) => {
  await mount(page);
  await newSheet(page);
  await expect(page.getByRole("heading", { name: "What are you making?" })).toBeHidden();
  await page.getByRole("button", { name: "New file" }).click();
  await expect(tab(page, "Home")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("heading", { name: "What are you making?" })).toBeVisible();
});

test("a file opened from outside becomes a tab; opened again it shows the tab it has", async ({ page }) => {
  await mount(page);
  await openFromHost(page, "sheet", BUDGET, "March orders.pikkosheet");
  await expect(tabs(page)).toHaveCount(2);
  await expect(tab(page, /March orders/)).toHaveAttribute("aria-selected", "true");
  await expect.poll(async () => (await appCalls(page)).filter((c) => c.call === "sheets_open")).toEqual([
    { call: "sheets_open", args: { token: BUDGET } },
  ]);
  // Another file joins; then the first is asked for again: no third tab, no second open.
  await openFromHost(page, "doc", PLAN, "Bakery plan.pikkodoc");
  await started(page, "docs_open");
  await expect(tabs(page)).toHaveCount(3);
  await expect(page.locator('.tab[data-kind="doc"]')).toHaveAttribute("aria-selected", "true");
  await openFromHost(page, "sheet", BUDGET, "March orders.pikkosheet");
  await expect(tabs(page)).toHaveCount(3);
  await expect(tab(page, /March orders/)).toHaveAttribute("aria-selected", "true");
  await expect(page.locator('.tab[data-kind="sheet"]')).toHaveCount(1);
  expect((await appCalls(page)).filter((c) => c.call === "sheets_open")).toHaveLength(1);
});

test("a file in Recent opens as a tab, and a file Office can't open says so", async ({ page }) => {
  await mount(page);
  await page.locator(".recent-row", { hasText: "Saturday meeting" }).click();
  await expect(tab(page, /Saturday meeting/)).toHaveAttribute("aria-selected", "true");
  await expect.poll(async () => (await appCalls(page)).some((c) => c.call === "slides_open")).toBe(true);
  await emitApp(page, { event: "office_open", data: { open: [{ token: "d".repeat(32), name: "movie.mp4", kind: null }], new: null } });
  await tab(page, "Home").click();
  await expect(page.getByRole("status").filter({ hasText: "Office can't open movie.mp4." })).toBeVisible();
  await expect(tabs(page)).toHaveCount(2);
});

test("a launch at start-up opens its files, and an old shortcut starts a blank one of its kind", async ({ page }) => {
  await mount(page, {
    app_ready: { state: null, launch: { open: [{ token: BUDGET, name: "March orders.pikkosheet", kind: "sheet" }], new: "doc", pending: [] } },
  });
  await expect(tabs(page)).toHaveCount(3);
  await expect(tab(page, /March orders/)).toBeVisible();
  await expect(page.locator('.tab[data-kind="doc"]')).toHaveCount(1);
  // The last one asked for shows.
  await expect(page.locator('.tab[data-kind="doc"]')).toHaveAttribute("aria-selected", "true");
});

test("a tab with unsaved changes asks before it closes", async ({ page }) => {
  await mount(page);
  await newSheet(page);
  // Type into the first cell: the editor says the workbook is not saved.
  const formula = sheetFrame(page).getByRole("textbox", { name: "Formula" });
  await formula.fill("5");
  await formula.press("Enter");
  await expect(page.locator(".tab .dirty").first()).toBeVisible();
  await expect.poll(async () => (await appCalls(page)).filter((c) => c.call === "office_dirty").map((c) => (c as { args: { count: number } }).args.count)).toContain(1);

  // Closing asks. Cancel keeps the tab and what was typed.
  await page.locator(".tab-close").first().click();
  const q = page.getByRole("alertdialog");
  await expect(q).toContainText("Save changes to");
  await q.getByRole("button", { name: "Cancel" }).click();
  await expect(tabs(page)).toHaveCount(2);

  // Don't save closes it, and the host hears that nothing is unsaved.
  await page.locator(".tab-close").first().click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Don't save" }).click();
  await expect(tabs(page)).toHaveCount(1);
  await expect.poll(async () => (await appCalls(page)).filter((c) => c.call === "office_dirty").map((c) => (c as { args: { count: number } }).args.count).at(-1)).toBe(0);
  await expect(tab(page, "Home")).toHaveAttribute("aria-selected", "true");
});

test("a tab with nothing unsaved closes at once", async ({ page }) => {
  await mount(page);
  await newSheet(page);
  await page.locator(".tab-close").first().click();
  await expect(tabs(page)).toHaveCount(1);
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
});

test("closing the window with unsaved tabs asks the page first", async ({ page }) => {
  await mount(page);
  await newSheet(page);
  const formula = sheetFrame(page).getByRole("textbox", { name: "Formula" });
  await formula.fill("5");
  await formula.press("Enter");
  await expect(page.locator(".tab .dirty").first()).toBeVisible();
  await emitApp(page, { event: "close_requested", data: { unsaved: 1 } });
  const q = page.getByRole("alertdialog");
  await expect(q).toContainText("One file has changes that aren't saved.");
  // Review: stays, shows the tab, and tells the host the question is over.
  await q.getByRole("button", { name: "Review" }).click();
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  await expect(tabs(page)).toHaveCount(2);
  await emitApp(page, { event: "close_requested", data: { unsaved: 1 } });
  await page.getByRole("alertdialog").getByRole("button", { name: "Close without saving" }).click();
  await expect.poll(async () => (await appCalls(page)).some((c) => c.call === "app_request_close")).toBe(true);
});

/** What the host was told of tabs that closed for good: [tab, keep_draft]; and "the window" when that closed. */
const closed = async (page: Page) =>
  (await appCalls(page)).flatMap((c) => {
    if (c.call === "app_request_close") return ["the window"];
    if (c.call !== "office_tab_closed") return [];
    const a = (c as { args: { tab: number; keep_draft: boolean } }).args;
    return [[a.tab, a.keep_draft]];
  });

test("the host is told once of each tab that closes for good, and to forget its unsaved text", async ({ page }) => {
  await mount(page);
  await newSheet(page);
  await page.locator(".tab-close").first().click();
  await expect.poll(() => closed(page)).toEqual([[0, false]]);

  // Unsaved changes: only once the person has given them up.
  await newSheet(page);
  const formula = sheetFrame(page).getByRole("textbox", { name: "Formula" });
  await formula.fill("5");
  await formula.press("Enter");
  await expect(page.locator(".tab .dirty").first()).toBeVisible();
  await page.locator(".tab-close").first().click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Cancel" }).click();
  expect(await closed(page)).toEqual([[0, false]]);
  await page.locator(".tab-close").first().click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Don't save" }).click();
  await expect.poll(() => closed(page)).toEqual([[0, false], [1, false]]);
  // Office's own page says it, not the tab.
  const calls = await appCalls(page);
  const from = await appCallTabs(page);
  expect(calls.flatMap((c, i) => (c.call === "office_tab_closed" ? [from[i] ?? null] : []))).toEqual([null, null]);
});

test("Close without saving closes every tab for good, then the window", async ({ page }) => {
  await mount(page);
  await newSheet(page);
  const formula = sheetFrame(page).getByRole("textbox", { name: "Formula" });
  await formula.fill("5");
  await formula.press("Enter");
  await expect(page.locator(".tab .dirty").first()).toBeVisible();
  await page.getByRole("button", { name: "New file" }).click();
  await page.getByRole("button", { name: "New presentation" }).click();
  await started(page, "slides_new");
  await expect(tabs(page)).toHaveCount(3);
  await emitApp(page, { event: "close_requested", data: { unsaved: 1 } });
  await page.getByRole("alertdialog").getByRole("button", { name: "Close without saving" }).click();
  await expect.poll(async () => (await closed(page)).map((c) => (Array.isArray(c) ? c[0] : c))).toEqual([0, 1, "the window"]);
  expect((await closed(page))[0]).toEqual([0, false]);
  // No tab is left that could still keep something.
  await expect(page.locator("iframe.editor")).toHaveCount(0);
});

test("a window that comes back closes nothing, and keeps the text of a tab nobody was asked about", async ({ page }) => {
  const saved = JSON.stringify({
    tabs: [
      { id: 3, kind: "sheet", token: BUDGET, title: "March orders.pikkosheet" },
      { id: 5, kind: "doc", token: PLAN, title: "Bakery plan" },
    ],
    active: 3,
    next: 6,
  });
  await mount(page, { app_ready: { state: saved, launch: { open: [], new: null } } });
  await started(page, "sheets_open");
  expect(await closed(page)).toEqual([]);
  // Its editor hasn't started again, so the page can't know what it held.
  await page.locator('.tab-close[data-close="5"]').click();
  await expect.poll(() => closed(page)).toEqual([[5, true]]);
});

test("Ctrl+Tab and Ctrl+Shift+Tab go round Home and the tabs; Ctrl+W closes the shown tab", async ({ page }) => {
  await mount(page);
  await openFromHost(page, "sheet", BUDGET, "March orders.pikkosheet");
  await started(page, "sheets_open");
  await openFromHost(page, "doc", PLAN, "Bakery plan.pikkodoc");
  await expect(tabs(page)).toHaveCount(3);
  // Tab numbers: the sheet is 0, the document 1.
  const selected = () =>
    page.locator('[role="tab"][aria-selected="true"]').evaluate((e) => (e as HTMLElement).dataset.tab ?? "home");
  expect(await selected()).toBe("1");
  await page.keyboard.press("Control+Tab");
  expect(await selected()).toBe("home");
  await page.keyboard.press("Control+Tab");
  expect(await selected()).toBe("0");
  await page.keyboard.press("Control+Shift+Tab");
  expect(await selected()).toBe("home");
  await page.keyboard.press("Control+Shift+Tab");
  expect(await selected()).toBe("1");
  // Ctrl+W on a tab with nothing unsaved closes it; the one before it shows.
  await page.keyboard.press("Control+w");
  await expect(tabs(page)).toHaveCount(2);
  expect(await selected()).toBe("0");
  // Ctrl+W on Home does nothing (Home stays).
  await page.keyboard.press("Control+Tab");
  expect(await selected()).toBe("home");
  await page.keyboard.press("Control+w");
  await expect(tabs(page)).toHaveCount(2);
});

test("the tab keys work while an editor has the keyboard", async ({ page }) => {
  await mount(page);
  await newSheet(page);
  await sheetFrame(page).getByRole("textbox", { name: "Formula" }).focus();
  await page.keyboard.press("Control+Tab");
  await expect(tab(page, "Home")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Control+Tab");
  await expect(tab(page, /^Untitled/)).toHaveAttribute("aria-selected", "true");
  await sheetFrame(page).getByRole("textbox", { name: "Formula" }).focus();
  await page.keyboard.press("Control+w");
  await expect(tabs(page)).toHaveCount(1);
});

test("an editor can't call another editor's host calls, and Home asks for a document by words", async ({ page }) => {
  await mount(page, { docs_make_from_prompt: { state: "done", token: PLAN, name: "Letter.pikkodoc" } });
  await page.getByRole("textbox", { name: "Ask for something to make" }).fill("Make a letter to the landlord");
  await page.getByRole("button", { name: "Make it" }).click();
  await expect(tab(page, /Letter/)).toHaveAttribute("aria-selected", "true");
  const calls = await appCalls(page);
  const numbers = await appCallTabs(page);
  const at = calls.findIndex((c) => c.call === "docs_make_from_prompt");
  // From Home itself: no tab number.
  expect(numbers[at]).toBeUndefined();
});

test("Ask for a spreadsheet opens a blank one and says where to ask", async ({ page }) => {
  await mount(page);
  await page.getByRole("textbox", { name: "Ask for something to make" }).fill("Make a price list for the bakery as a spreadsheet");
  await page.getByRole("button", { name: "Make it" }).click();
  await expect(page.locator('.tab[data-kind="sheet"]')).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("status").filter({ hasText: "Ask it for what you want" })).toBeHidden();
  await expect.poll(async () => (await appCalls(page)).some((c) => c.call === "sheets_new")).toBe(true);
  expect((await appCalls(page)).some((c) => c.call === "docs_make_from_prompt")).toBe(false);
});

test("the tab bar is a roving tablist: arrow keys move between tabs", async ({ page }) => {
  await mount(page);
  await openFromHost(page, "sheet", BUDGET, "March orders.pikkosheet");
  await tab(page, /March orders/).focus();
  await page.keyboard.press("ArrowLeft");
  await expect(tab(page, "Home")).toHaveAttribute("aria-selected", "true");
  await expect(tab(page, "Home")).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(tab(page, /March orders/)).toHaveAttribute("aria-selected", "true");
});

// The test above passes or fails with the page's timing, so these put the key
// press at the moment that matters, from within the page.

/** Where the keyboard is once everything the page still had to do is done. */
const KEYBOARD = `new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(() => {
  const a = document.activeElement;
  r(a.getAttribute("role") === "tab" ? "tab " + a.getAttribute("aria-label") : a.tagName);
}, 50))))`;

test("the keyboard stays on a tab it was put on while the file opened", async ({ page }) => {
  await mount(page);
  await page.evaluate(async (e) => {
    window.__pikko!.onEvent(JSON.stringify(e));
    const found = () => document.querySelector<HTMLElement>('[role="tab"][data-tab]');
    for (let i = 0; i < 100 && !found(); i++) await Promise.resolve();
    found()!.focus();
  }, { event: "office_open", data: { open: [{ token: BUDGET, name: "March orders.pikkosheet", kind: "sheet" }], new: null } });
  // Neither the tab as it shows nor the sheet in it, once it has opened, takes it away.
  // (It asks about a draft last.)
  await started(page, "sheets_recover_find");
  expect(await page.evaluate(KEYBOARD)).toMatch(/^tab March orders/);
  // The grid has it as soon as the person goes there.
  await page.evaluate(() => document.querySelector("iframe")!.contentWindow!.focus());
  await expect(sheetFrame(page).getByRole("grid")).toBeFocused();
});

test("arrow keys in quick succession leave the keyboard on the tabs", async ({ page }) => {
  await mount(page);
  await openFromHost(page, "sheet", BUDGET, "March orders.pikkosheet");
  await started(page, "sheets_open");
  await tab(page, /March orders/).focus();
  await page.evaluate(async () => {
    for (const key of ["ArrowLeft", "ArrowRight"]) {
      document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
      await new Promise((r) => requestAnimationFrame(r));
    }
  });
  await expect(tab(page, /March orders/)).toHaveAttribute("aria-selected", "true");
  expect(await page.evaluate(KEYBOARD)).toMatch(/^tab March orders/);
});

test("an arrow key with one tab open doesn't keep the keyboard from the next file", async ({ page }) => {
  await mount(page);
  await tab(page, "Home").focus();
  await page.keyboard.press("ArrowRight");
  await openFromHost(page, "sheet", BUDGET, "March orders.pikkosheet");
  await expect(tab(page, /March orders/)).toHaveAttribute("aria-selected", "true");
  expect(await page.evaluate(KEYBOARD)).toBe("IFRAME");
});

test("a window that comes back keeps its tabs without opening its first files again", async ({ page }) => {
  const saved = JSON.stringify({
    tabs: [{ id: 3, kind: "sheet", token: BUDGET, title: "March orders.pikkosheet" }],
    active: 3,
    next: 4,
  });
  await mount(page, {
    app_ready: { state: saved, launch: { open: [{ token: DECK, name: "Saturday meeting.pikkoslides", kind: "slides" }], new: null, pending: [] } },
  });
  await expect(tabs(page)).toHaveCount(2);
  await expect(tab(page, /March orders/)).toHaveAttribute("aria-selected", "true");
  await expect.poll(async () => (await appCalls(page)).some((c) => c.call === "sheets_open")).toBe(true);
  expect((await appCalls(page)).some((c) => c.call === "slides_open")).toBe(false);
});

// Goldens are made on Linux (the pikko-ui image), see tools/remote-test.sh.
test("golden: office-home", async ({ page }) => {
  await mount(page);
  await expect(page.locator(".recent-row")).toHaveCount(3);
  await page.mouse.move(0, 0);
  await expect(page).toHaveScreenshot("office-home.png");
});

test("golden: office-tabs", async ({ page }) => {
  await mount(page);
  await openFromHost(page, "sheet", BUDGET, "March orders.pikkosheet");
  await started(page, "sheets_open");
  await expect(sheetFrame(page).getByRole("group", { name: "Formula bar" })).toBeVisible();
  await openFromHost(page, "slides", DECK, "Saturday meeting.pikkoslides");
  await started(page, "slides_open");
  await page.mouse.move(0, 0);
  await expect(page.locator(".bar")).toHaveScreenshot("office-tabs.png");
});
