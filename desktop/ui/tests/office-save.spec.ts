// A change made while a save runs (its dialog, or its write) is either in the
// file or still unsaved: it never shows as saved when it isn't. The host is
// src/lib/mock-appbridge.ts; the real one is Rust (apps/office).
import { expect, test, type Page } from "@playwright/test";
import { appCalls, mountApp } from "./harness";

const BOOK = { name: "Untitled", saved: false, dirty: false, sheets: [{ name: "Sheet1", rows: 100, cols: 26 }] };
const DECK_URL = "/__fixture/deck.js";
const run = (text: string) => ({ text, bold: false, italic: false, underline: false, font: null, size_pt: null, color: null, link: null });
const DECK = { format_version: 1, title: "", theme: "Pikko", slides: [{ layout: "Title", title: [run("Hello")], body: [], right: [], image: null, notes: "" }] };
const cell = (row: number, input: string) => ({ sheet: 0, row, col: 0, shown: input, input, fmt: "general", bold: false, kind: "text" });

const replies = {
  office_recent: { files: [] },
  docs_new: { name: "Untitled", saved: false },
  docs_save_as: { name: "Plan.pikkodoc" },
  docs_save_begin: { upload: 1 },
  docs_save_end: { name: "Plan.pikkodoc", saved: true },
  sheets_current: { open: false },
  sheets_new: BOOK,
  sheets_set_cell: { cells: [cell(0, "5")] },
  sheets_save_as: { name: "Marks.pikkosheet" },
  sheets_save: { name: "Marks.pikkosheet", saved: true, dirty: false },
  slides_new: { name: "Untitled", saved: false, body_url: DECK_URL },
  slides_save_as: { name: "Talk.pikkoslides" },
  slides_save_begin: { upload: 1 },
  slides_save_end: { name: "Talk.pikkoslides", saved: true },
};

async function mount(page: Page, kind: "document" | "spreadsheet" | "presentation", extra: Record<string, unknown> = {}) {
  await page.route(`**${DECK_URL}`, (r) =>
    r.fulfill({ contentType: "text/javascript", body: `window.__pikkoSlidesBody = ${JSON.stringify(DECK)};` }),
  );
  await mountApp(page, "office", { replies: { ...replies, ...extra } });
  await expect.poll(async () => (await appCalls(page)).some((c) => c.call === "office_dirty")).toBe(true);
  await page.getByRole("button", { name: `New ${kind}` }).click();
}

type Held = Window & { __letGo?: () => void };

/** The next answer to `call` waits for `letGo` (the host has done it). */
async function hold(page: Page, call: string) {
  await page.evaluate((name) => {
    const w = window as unknown as { webkit: { messageHandlers: { pikko: { postMessage(m: string): Promise<unknown> } } } };
    const pikko = w.webkit.messageHandlers.pikko;
    const send = pikko.postMessage.bind(pikko);
    pikko.postMessage = async (m) => {
      const answer = await send(m);
      if ((JSON.parse(m) as { body: { call: string } }).body.call === name) {
        pikko.postMessage = send;
        await new Promise<void>((ok) => ((window as Held).__letGo = ok));
      }
      return answer;
    };
  }, call);
}

/** Waits until the held call was made. */
const held = (page: Page) => page.waitForFunction(() => (window as Held).__letGo !== undefined);
const letGo = (page: Page) =>
  page.evaluate(() => {
    const w = window as Held;
    w.__letGo!();
    delete w.__letGo;
  });

const count = async (page: Page, call: string) => (await appCalls(page)).filter((c) => c.call === call).length;
/** What the last save sent up. */
const sent = async (page: Page, chunk: "slides_save_chunk" | "docs_save_chunk") => {
  const all = (await appCalls(page)).flatMap((c) => (c.call === chunk ? [c.args.text] : []));
  return all.at(-1) ?? "";
};
const tab = (page: Page, name: string) => page.getByRole("tab", { name, exact: true });

const slides = (page: Page) => page.frameLocator('iframe[title^="Presentation"]');
const sheets = (page: Page) => page.frameLocator('iframe[title^="Spreadsheet"]');
const docs = (page: Page) => page.frameLocator('iframe[title^="Document"]');
const title = (page: Page) => slides(page).getByLabel("Title", { exact: true });
const saveDeck = (page: Page) => slides(page).getByRole("button", { name: "Save", exact: true }).click();

test("Slides: a change made while the Save As dialog is open is in the file", async ({ page }) => {
  await mount(page, "presentation");
  await title(page).fill("One");
  await hold(page, "slides_save_as");
  await saveDeck(page);
  await held(page);
  await title(page).fill("Two");
  await letGo(page);
  await expect(slides(page).getByText("Saved.")).toBeVisible();
  expect(await sent(page, "slides_save_chunk")).toContain('"Two"');
  await expect(tab(page, "Talk")).toBeVisible();
});

test("Slides: a change made while the deck is written is still unsaved", async ({ page }) => {
  await mount(page, "presentation");
  await title(page).fill("One");
  await hold(page, "slides_save_end");
  await saveDeck(page);
  await held(page);
  await title(page).fill("Two");
  await letGo(page);
  await expect(slides(page).getByText("Saved.")).toBeVisible();
  expect(await sent(page, "slides_save_chunk")).toContain('"One"');
  await expect(tab(page, "Talk (not saved)")).toBeVisible();
  await saveDeck(page);
  await expect(tab(page, "Talk")).toBeVisible();
  expect(await sent(page, "slides_save_chunk")).toContain('"Two"');
});

test("Slides: an undo made while the deck is written is still unsaved", async ({ page }) => {
  await mount(page, "presentation");
  await slides(page).getByRole("button", { name: "Add slide" }).click();
  await expect(slides(page).locator(".sorter-item")).toHaveCount(2);
  await hold(page, "slides_save_end");
  await saveDeck(page);
  await held(page);
  await slides(page).getByRole("button", { name: "Present", exact: true }).focus();
  await page.keyboard.press("Control+z");
  await expect(slides(page).locator(".sorter-item")).toHaveCount(1);
  await letGo(page);
  await expect(slides(page).getByText("Saved.")).toBeVisible();
  await expect(tab(page, "Talk (not saved)")).toBeVisible();
});

test("Slides: one save at a time, so an older deck never lands last", async ({ page }) => {
  await mount(page, "presentation");
  await title(page).fill("One");
  await hold(page, "slides_save_end");
  await saveDeck(page);
  await held(page);
  await title(page).fill("Two");
  await page.keyboard.press("Control+s");
  await page.waitForTimeout(300);
  expect(await count(page, "slides_save_begin")).toBe(1);
  await letGo(page);
  await expect(tab(page, "Talk (not saved)")).toBeVisible();
});

test("Slides: New asks again when the deck changed while it was saved", async ({ page }) => {
  await mount(page, "presentation");
  await title(page).fill("One");
  await slides(page).getByRole("button", { name: "New", exact: true }).click();
  const ask = slides(page).getByRole("alertdialog", { name: "Unsaved changes" });
  await hold(page, "slides_save_end");
  await ask.getByRole("button", { name: "Save", exact: true }).click();
  await held(page);
  await title(page).fill("Two");
  await letGo(page);
  await expect(ask).toBeVisible();
  await expect(title(page)).toHaveValue("Two");
  expect(await count(page, "slides_new")).toBe(1);
});

/** Types `text` in the cell that is selected, and moves down. */
async function type(page: Page, text: string) {
  await sheets(page).getByRole("grid").focus();
  await page.keyboard.type(text);
  await page.keyboard.press("Enter");
}

test("Sheets: a change made while the workbook is written is still unsaved", async ({ page }) => {
  await mount(page, "spreadsheet");
  await type(page, "5");
  await expect(tab(page, "Untitled (not saved)")).toBeVisible();
  await hold(page, "sheets_save");
  await sheets(page).getByRole("button", { name: "Save", exact: true }).click();
  await held(page);
  await type(page, "6");
  await expect.poll(() => count(page, "sheets_set_cell")).toBe(2);
  await letGo(page);
  await expect(sheets(page).getByText("Saved.")).toBeVisible();
  await expect(tab(page, "Marks (not saved)")).toBeVisible();
  await sheets(page).getByRole("button", { name: "Save", exact: true }).click();
  await expect(tab(page, "Marks")).toBeVisible();
});

test("Sheets: the host's word that a change landed during the save is kept", async ({ page }) => {
  await mount(page, "spreadsheet", { sheets_save: { name: "Marks.pikkosheet", saved: true, dirty: true } });
  await type(page, "5");
  await sheets(page).getByRole("button", { name: "Save", exact: true }).click();
  await expect(sheets(page).getByText("Saved.")).toBeVisible();
  await expect(tab(page, "Marks (not saved)")).toBeVisible();
});

test("Sheets: New asks again when the workbook changed while it was saved", async ({ page }) => {
  await mount(page, "spreadsheet");
  await type(page, "5");
  await sheets(page).getByRole("button", { name: "New", exact: true }).click();
  const ask = sheets(page).getByRole("alertdialog", { name: "Save your changes?" });
  await hold(page, "sheets_save");
  await ask.getByRole("button", { name: "Save", exact: true }).click();
  await held(page);
  await type(page, "6");
  await expect.poll(() => count(page, "sheets_set_cell")).toBe(2);
  await letGo(page);
  await expect(ask).toBeVisible();
  expect(await count(page, "sheets_new")).toBe(1);
});

test("Docs: New asks again when the document changed while it was saved", async ({ page }) => {
  await mount(page, "document");
  const body = docs(page).locator(".ProseMirror");
  await body.click();
  await page.keyboard.type("One");
  await docs(page).getByRole("button", { name: "New", exact: true }).click();
  const ask = docs(page).getByRole("alertdialog");
  await hold(page, "docs_save_end");
  await ask.getByRole("button", { name: "Save", exact: true }).click();
  await held(page);
  await body.click();
  await page.keyboard.type("Two");
  await letGo(page);
  await expect(ask).toBeVisible();
  expect(await sent(page, "docs_save_chunk")).not.toContain("Two");
  expect(await count(page, "docs_new")).toBe(1);
});
