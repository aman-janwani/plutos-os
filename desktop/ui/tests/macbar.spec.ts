// The Mac app's bar (desktop/ui/src/surfaces/macbar), drawings 1 and 2 of
// docs/superpowers/specs/2026-12-17-plutos-for-mac-design.md: the jobs when
// empty, files as you type, nothing sent before Return, the words kept when
// a macOS dialog takes the keyboard, and the app's troubles in plain words.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { MacCall } from "../src/gen/mac/MacCall";
import type { MacEvent } from "../src/gen/mac/MacEvent";
import type { PageFile } from "../src/gen/mac/PageFile";
import type { PageState } from "../src/gen/mac/PageState";
import { macCalls, macClear, macEmit, macEvents, mountMac } from "./harness";

const BASE: PageState = {
  folders: ["downloads", "documents", "desktop"],
  question: "cloud",
  write: "cloud",
  write_problem: null,
  device_only: false,
  cloud_key: true,
  cap_usd_per_month: 5,
  running: null,
  hotkey: "alt+space",
  login: false,
  features: ["app"],
  updates: true,
};
/** Every job agentd can do (Tasks 11, 14 and 15 add them). */
const ALL = ["app", "app_tidy", "app_write", "app_question"];

const state = (over: Partial<PageState> = {}): MacEvent => ({ event: "state", state: { ...BASE, ...over } });
const opened = (opening: number): MacEvent => ({ event: "opened", opening });
const file = (token: string, name: string, folder: string): PageFile => ({ token, name, folder });
const found = (seq: number, files: PageFile[], over: Partial<Extract<MacEvent, { event: "found" }>> = {}): MacEvent => ({
  event: "found",
  seq,
  files,
  ready: true,
  refused: [],
  ask: null,
  ...over,
});
const RENTAL = [file("t1", "Rental contract 2026.docx", "Documents"), file("t2", "rental-contract-signed.pdf", "Downloads")];

const field = (page: Page) => page.getByRole("combobox", { name: "What do you need?" });
const options = (page: Page) => page.getByRole("option");
const selected = (page: Page) => page.locator('[role="option"][aria-selected="true"]');
/** Words shown in the bar's body (the status line repeats some, for VoiceOver). */
const shown = (page: Page, words: string) => page.locator(".body").getByText(words);

async function open(page: Page, ...events: MacEvent[]) {
  await mountMac(page, events.length ? events : [state(), opened(1)]);
  await expect(field(page)).toBeFocused();
}

/** The calls of one kind, in order. */
async function named<K extends MacCall["call"]>(page: Page, name: K) {
  return (await macCalls(page)).filter((c): c is Extract<MacCall, { call: K }> => c.call === name);
}

/** The seq of the last search the page sent. */
async function lastSeq(page: Page) {
  const s = await named(page, "search");
  expect(s.length).toBeGreaterThan(0);
  return s[s.length - 1]!.seq;
}

/** Types `words`, then answers the last search with `files`. */
async function typeAndFind(page: Page, words: string, files: PageFile[], over: Partial<Extract<MacEvent, { event: "found" }>> = {}) {
  await field(page).pressSequentially(words);
  await macEmit(page, found(await lastSeq(page), files, over));
}

async function serious(page: Page, rules?: string[]) {
  const builder = new AxeBuilder({ page });
  const r = await (rules ? builder.withRules(rules) : builder).analyze();
  return r.violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
}

test("empty bar offers the three jobs", async ({ page }) => {
  // Only the jobs agentd says it can do: today that is finding.
  await open(page, state(), opened(1));
  await expect(field(page)).toHaveAttribute("placeholder", "What do you need?");
  await expect(page.getByRole("listbox", { name: "Try one of these" })).toBeVisible();
  await expect(options(page)).toHaveText(["Find a file"]);
  await expect(page.getByText("Nothing is sent until you press Return")).toBeVisible();
  await expect(page.getByText("esc to close")).toBeVisible();
  // A letter whose job isn't shown is just typed.
  await page.keyboard.press("t");
  await expect(field(page)).toHaveValue("t");
  await field(page).fill("");

  await macEmit(page, state({ features: ALL }));
  await expect(options(page)).toHaveText(["Tidy my Downloads folder", "Write a document", "Find a file"]);
  await expect(selected(page)).toHaveText("Tidy my Downloads folder");
  for (const [key, label] of [
    ["w", "Write a document"],
    ["F", "Find a file"],
    ["t", "Tidy my Downloads folder"],
  ] as const) {
    await page.keyboard.press(key);
    await expect(selected(page)).toHaveText(label);
    await expect(field(page)).toHaveValue("");
    // Backspace takes the letter back: it won't come back with the next key.
    await page.keyboard.press("Backspace");
  }
  await page.keyboard.press("h");
  await expect(field(page)).toHaveValue("h");
  await field(page).fill("");
  // A letter that chose a job and then more typing: it was a word after all
  // ("where is my lease" keeps its "w").
  await page.keyboard.press("t");
  await expect(selected(page)).toHaveText("Tidy my Downloads folder");
  await page.keyboard.press("h");
  await expect(field(page)).toHaveValue("th");
  // ... also when the next letter is another job's: "two", "twitter", "wt".
  for (const word of ["tw", "wt", "two", "twitter", "ft"]) {
    await field(page).fill("");
    await field(page).pressSequentially(word);
    await expect(field(page)).toHaveValue(word);
  }
  await field(page).fill("");
  await page.keyboard.press("w");
  await page.keyboard.press("ArrowDown");
  await expect(selected(page)).toHaveText("Find a file");
  // Once something is typed, the letters are words again.
  await page.keyboard.press("x");
  await page.keyboard.press("t");
  await page.keyboard.press("w");
  await expect(field(page)).toHaveValue("xtw");
  // Tidy shows only when Downloads is an allowed folder.
  await field(page).fill("");
  await macEmit(page, state({ features: ALL, folders: ["documents"] }));
  await expect(options(page)).toHaveText(["Write a document", "Find a file"]);
});

test("choosing a job: tidy starts on return, write and find ask for words", async ({ page }) => {
  await open(page, state({ features: ALL }), opened(1));
  await page.keyboard.press("f");
  await page.keyboard.press("Enter");
  await expect(field(page)).toHaveAttribute("placeholder", "Type a file name");
  expect(await named(page, "start")).toEqual([]);
  // Clearing the field brings back the jobs, and their question.
  await page.keyboard.press("x");
  await page.keyboard.press("Backspace");
  await expect(field(page)).toHaveAttribute("placeholder", "What do you need?");
  await page.keyboard.press("w");
  await page.keyboard.press("Enter");
  await expect(field(page)).toHaveAttribute("placeholder", "What should I write?");
  expect(await named(page, "start")).toEqual([]);
  // What to write is not a file search, and goes only on Return, with the
  // place the row showed. A space typed first doesn't leave Write.
  await macClear(page);
  await field(page).pressSequentially(" a letter to my landlord");
  expect(await named(page, "search")).toEqual([]);
  await expect(selected(page)).toHaveText(/Write a document: “a letter to my landlord”/);
  await expect(selected(page)).toContainText("cloud");
  expect(await named(page, "start")).toEqual([]);
  await page.keyboard.press("Enter");
  expect(await named(page, "start")).toEqual([
    { call: "start", job: { job: "write", text: "a letter to my landlord", place: "cloud" } },
  ]);
  await macClear(page);
  await field(page).fill("");
  await page.keyboard.press("t");
  await page.keyboard.press("Enter");
  expect(await named(page, "start")).toEqual([{ call: "start", job: { job: "tidy", folder: "downloads" } }]);
});

test("typing shows files and sends nothing", async ({ page }) => {
  await open(page, state({ features: ALL }), opened(1));
  await macClear(page);
  await field(page).pressSequentially("rental contract");
  const all = await macCalls(page);
  // The first key also tells the app the keyboard arrived (the smoke test's 150 ms).
  expect(all.filter((c) => c.call !== "search" && c.call !== "resize")).toEqual([{ call: "keys_ready", opening: 1 }]);
  const searches = await named(page, "search");
  expect(searches.at(-1)!.query).toBe("rental contract");
  const seqs = searches.map((s) => s.seq);
  expect(seqs).toEqual([...seqs].sort((a, b) => a - b));
  expect(new Set(seqs).size).toBe(seqs.length);

  await macEmit(page, found(await lastSeq(page), RENTAL));
  await expect(page.getByRole("group", { name: "Files" }).getByRole("option")).toHaveCount(2);
  await expect(page.getByRole("option", { name: /Rental contract 2026\.docx/ })).toContainText("Documents");
  await expect(page.getByRole("option", { name: /Ask Plutos: “rental contract”/ })).toContainText("cloud");
  await expect(page.getByText("File search never leaves your Mac")).toBeVisible();
  await expect(page.getByText("on this Mac", { exact: true })).toBeVisible();
  expect(await named(page, "start")).toEqual([]);
  expect(await named(page, "open")).toEqual([]);
});

test("old answers are ignored", async ({ page }) => {
  await open(page);
  await field(page).pressSequentially("re");
  const now = await lastSeq(page);
  // An answer to "r" arriving before the one to "re" isn't shown.
  await macEmit(page, found(now - 1, [file("old", "receipt.pdf", "Downloads")]));
  await expect(options(page)).toHaveCount(0);
  await macEmit(page, found(now, [file("new", "report.pdf", "Documents")]));
  await expect(options(page)).toHaveText([/report\.pdf/]);
  // ... nor after it.
  await macEmit(page, found(now - 1, [file("old", "receipt.pdf", "Downloads")]));
  await expect(options(page)).toHaveText([/report\.pdf/]);
  // An answer for words since rubbed out isn't shown either.
  await field(page).fill("");
  await macEmit(page, found(now, [file("new", "report.pdf", "Documents")]));
  await expect(options(page)).toHaveText(["Find a file"]);
});

test("return opens, command return shows in finder", async ({ page }) => {
  await open(page);
  await typeAndFind(page, "rental", RENTAL);
  await expect(selected(page)).toHaveText(/Rental contract 2026\.docx/);
  const box = field(page);
  await expect(box).toHaveAttribute("aria-activedescendant", (await selected(page).getAttribute("id"))!);
  await page.keyboard.press("ArrowDown");
  await expect(selected(page)).toHaveText(/rental-contract-signed\.pdf/);
  await expect(box).toHaveAttribute("aria-activedescendant", (await selected(page).getAttribute("id"))!);
  await page.keyboard.press("Enter");
  // Down from the last row goes round to the first, and up the other way.
  await page.keyboard.press("ArrowDown");
  await expect(selected(page)).toHaveText(/Rental contract 2026\.docx/);
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Meta+Enter");
  expect(await named(page, "open")).toEqual([
    { call: "open", token: "t2", in_finder: false },
    { call: "open", token: "t1", in_finder: true },
  ]);
  // A click opens too.
  await page.getByRole("option", { name: /rental-contract-signed/ }).click();
  expect((await named(page, "open")).at(-1)).toEqual({ call: "open", token: "t2", in_finder: false });
  expect(await named(page, "start")).toEqual([]);
});

test("return on ask plutos sends the question with the place it showed", async ({ page }) => {
  await open(page, state({ features: ALL, question: "device" }), opened(1));
  await typeAndFind(page, "why is the sky blue", []);
  await expect(selected(page)).toHaveText(/Ask Plutos: “why is the sky blue”/);
  await expect(selected(page)).toContainText("on this Mac");
  await page.keyboard.press("Enter");
  expect(await named(page, "start")).toEqual([
    { call: "start", job: { job: "question", text: "why is the sky blue", place: "device" } },
  ]);
});

test("escape closes", async ({ page }) => {
  await open(page);
  await field(page).pressSequentially("tax");
  await macClear(page);
  await page.keyboard.press("Escape");
  expect((await macCalls(page)).filter((c) => c.call !== "resize")).toEqual([{ call: "close" }]);
  // From a button too, not only the field.
  await macEmit(page, { event: "trouble", trouble: "wont_start" });
  await page.getByRole("button", { name: "Try again" }).focus();
  await page.keyboard.press("Escape");
  expect(await named(page, "close")).toHaveLength(2);
});

test("the page never sees a path", async ({ page }) => {
  await open(page);
  await typeAndFind(page, "lease", [file("a1", "Lease.pdf", "Documents/House"), file("a2", "lease-old.pdf", "Desktop")]);
  await expect(page.getByRole("option", { name: /Lease\.pdf/ })).toContainText("Documents/House");
  const events = JSON.stringify(await macEvents(page));
  const text = await page.evaluate(() => document.body.innerText + document.documentElement.outerHTML);
  for (const seen of [events, text]) {
    expect(seen).not.toContain("/Users");
    expect(seen).not.toContain("~/");
  }
});

test("losing focus keeps the words", async ({ page }) => {
  await page.clock.install({ time: new Date("2026-12-17T09:41:00") });
  await open(page);
  await typeAndFind(page, "rental", RENTAL);
  // A folder permission or Keychain prompt takes the keyboard: the bar closes.
  const leave = () => page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await leave();
  await page.clock.fastForward(30_000);
  await macEmit(page, opened(2));
  await expect(field(page)).toBeFocused();
  await expect(field(page)).toHaveValue("rental");
  await expect(options(page)).toHaveCount(2);

  // Away for longer than a minute with nothing running: a fresh bar.
  await leave();
  await page.clock.fastForward(61_000);
  await macEmit(page, opened(3));
  await expect(field(page)).toHaveValue("");
  await expect(options(page)).toHaveText(["Find a file"]);

  // ... but a run going on keeps them however long it takes.
  await typeAndFind(page, "tidy", []);
  await macEmit(page, state({ running: "6c1e4b52-6d5c-4b1f-9a3e-2f8b7c0d9e10" }));
  await leave();
  await page.clock.fastForward(10 * 60_000);
  await macEmit(page, opened(4));
  await expect(field(page)).toHaveValue("tidy");
});

test("a name with markup or direction marks is shown as text", async ({ page }) => {
  const tricky = [
    "<img src=x onerror=alert(1)>.pdf",
    "invoice\u202Efdp.exe",
    "photo\u2067gpj.scr",
    "\u{1F469}\u200D\u{1F469}\u200D\u{1F467} street party.docx",
  ];
  await open(page);
  await typeAndFind(page, "x", tricky.map((n, i) => file(`k${i}`, n, "Downloads")));
  await expect(options(page)).toHaveCount(4);
  expect(await page.locator(".bar img").count()).toBe(0);
  const names = await page.locator('[role="option"] bdi.name').allTextContents();
  // A mark that turns text around is shown, not obeyed, so "invoice<RLO>fdp.exe"
  // can't pass for a PDF; joiners stay.
  expect(names).toEqual([tricky[0], "invoice\uFFFDfdp.exe", "photo\uFFFDgpj.scr", tricky[3]]);
  // The folder is isolated, and shown the same way.
  expect(await page.locator('[role="option"] bdi.folder').allTextContents()).toEqual(["Downloads", "Downloads", "Downloads", "Downloads"]);
  await field(page).fill("y");
  await macEmit(page, found(await lastSeq(page), [file("m", "notes.txt", "Documents/\u202Ebad")]));
  await expect(page.locator('[role="option"] bdi.folder')).toHaveText(["Documents/\uFFFDbad"]);
});

test("joiners stay in the words", async ({ page }) => {
  await open(page);
  // Tamil with a zero-width non-joiner, and a family emoji with joiners.
  const words = "க்\u200Cஷ \u{1F469}\u200D\u{1F467}";
  await field(page).fill(words);
  expect((await named(page, "search")).at(-1)!.query).toBe(words);
  await expect(field(page)).toHaveValue(words);
});

test("nothing found and still looking", async ({ page }) => {
  await open(page);
  await typeAndFind(page, "zzz", [], { ready: false });
  await expect(shown(page, "Looking through your folders…")).toBeVisible();
  await macEmit(page, found(await lastSeq(page), []));
  await expect(shown(page, "No file with that name in Downloads, Documents or Desktop.")).toBeVisible();
  // Only the folders Plutos may look in are named.
  await macEmit(page, state({ folders: ["downloads", "desktop"] }));
  await field(page).pressSequentially("z");
  await macEmit(page, found(await lastSeq(page), []));
  await expect(shown(page, "No file with that name in Downloads or Desktop.")).toBeVisible();
  await macEmit(page, state({ folders: ["documents"] }));
  await field(page).pressSequentially("z");
  await macEmit(page, found(await lastSeq(page), []));
  await expect(shown(page, "No file with that name in Documents.")).toBeVisible();
  // No folder allowed: said and shown the same.
  await macEmit(page, state({ folders: [] }));
  await field(page).pressSequentially("z");
  await macEmit(page, found(await lastSeq(page), []));
  await expect(shown(page, "Plutos may not look in any folder.")).toBeVisible();
  await expect(page.getByRole("status")).toHaveText("Plutos may not look in any folder.");
});

test("result counts are announced", async ({ page }) => {
  await open(page);
  const status = page.getByRole("status");
  await typeAndFind(page, "rental", RENTAL);
  await expect(status).toHaveText("2 files");
  await typeAndFind(page, " 2026", [RENTAL[0]!]);
  await expect(status).toHaveText("1 file");
  await typeAndFind(page, "x", []);
  await expect(status).toHaveText("No file with that name in Downloads, Documents or Desktop.");
  // A refused folder is said too, with the count.
  await typeAndFind(page, "y", [RENTAL[1]!], { refused: ["documents"] });
  await expect(status).toHaveText("1 file. macOS won't let Plutos see your Documents folder.");
});

test("refused folder, won't start, homebrew, another copy", async ({ page }) => {
  await open(page);
  // macOS refused a folder: named, with the way to System Settings, and the
  // others still answer.
  await typeAndFind(page, "rental", [RENTAL[1]!], { refused: ["documents"] });
  await expect(shown(page, "macOS won't let Plutos see your Documents folder.")).toBeVisible();
  await expect(options(page).filter({ hasText: "rental-contract-signed.pdf" })).toHaveCount(1);
  await page.getByRole("button", { name: "Open System Settings" }).click();
  expect(await named(page, "open_privacy")).toHaveLength(1);
  await expect(field(page)).toBeFocused();

  // agentd won't start.
  await macEmit(page, { event: "trouble", trouble: "wont_start" });
  await expect(shown(page, "Plutos couldn't start")).toBeVisible();
  await expect(page.getByRole("button", { name: "Save a report" })).toHaveCount(0);
  await page.getByRole("button", { name: "Try again" }).click();
  expect(await named(page, "try_again")).toHaveLength(1);
  // The words stay typed through it.
  await expect(field(page)).toHaveValue("rental");

  await macEmit(page, { event: "trouble", trouble: "homebrew" });
  await expect(
    shown(
      page,
      "The Homebrew version of the assistant is running. This app brings its own, and only one can run at a time. Your settings and history stay.",
    ),
  ).toBeVisible();
  await page.getByRole("button", { name: "Stop the Homebrew one" }).click();
  expect(await named(page, "stop_homebrew")).toHaveLength(1);
  await page.getByRole("button", { name: "Not now" }).click();
  expect(await named(page, "close")).toHaveLength(1);

  await macEmit(page, { event: "trouble", trouble: "another_copy" });
  await expect(shown(page, "Another copy of the assistant is running. Quit it, then try again.")).toBeVisible();
  await expect(shown(page, "Plutos couldn't start")).toHaveCount(0);
  await page.getByRole("button", { name: "Try again" }).click();
  expect(await named(page, "try_again")).toHaveLength(2);

  // agentd answers again: the trouble goes, and the bar is back.
  await macEmit(page, state());
  await expect(shown(page, "Another copy of the assistant is running. Quit it, then try again.")).toHaveCount(0);
  await expect(field(page)).toHaveValue("rental");
});

test("a note from the app is shown and announced", async ({ page }) => {
  await open(page);
  const words = "Another app uses ⌥ Space, so press ⌥ ⇧ Space to open Plutos.";
  await macEmit(page, { event: "note", text: words });
  await expect(page.getByRole("status")).toHaveText(words);
});

test("the page tells the app its height", async ({ page }) => {
  await open(page);
  /** The last height sent is the bar's height now. */
  const told = async () => {
    const last = (await named(page, "resize")).at(-1)?.height;
    const bar = await page.locator(".bar").boundingBox();
    return last !== undefined && last === Math.ceil(bar!.height) ? last : null;
  };
  await expect.poll(told).not.toBeNull();
  const empty = await told();
  await typeAndFind(page, "rental", RENTAL);
  await expect(options(page)).toHaveCount(2);
  await expect.poll(told).not.toBeNull();
  expect(await told()).not.toBe(empty);
});

// ------------------------------------------------------ accessibility

/** Each state the bar can be in, reached from an open bar. */
const STATES: [string, (page: Page) => Promise<void>][] = [
  ["empty", async () => {}],
  ["files", (page) => typeAndFind(page, "rental contract", RENTAL)],
  ["looking", (page) => typeAndFind(page, "zzz", [], { ready: false })],
  ["nothing found", (page) => typeAndFind(page, "zzz", [])],
  ["refused", (page) => typeAndFind(page, "rental", [RENTAL[1]!], { refused: ["documents"] })],
  ["won't start", (page) => macEmit(page, { event: "trouble", trouble: "wont_start" })],
  ["homebrew", (page) => macEmit(page, { event: "trouble", trouble: "homebrew" })],
  ["another copy", (page) => macEmit(page, { event: "trouble", trouble: "another_copy" })],
];

for (const [name, reach] of STATES) {
  test(`axe finds nothing: ${name}`, async ({ page }) => {
    await open(page, state({ features: ALL }), opened(1));
    await reach(page);
    expect(await serious(page)).toEqual([]);
  });

  test(`more contrast is at least 7:1: ${name}`, async ({ page }) => {
    await page.emulateMedia({ contrast: "more" });
    await open(page, state({ features: ALL }), opened(1));
    await reach(page);
    expect(await serious(page)).toEqual([]);
    // WCAG's enhanced contrast (7:1), which axe leaves off by default.
    expect(await serious(page, ["color-contrast-enhanced"])).toEqual([]);
  });
}

test("the list is a listbox the field points into", async ({ page }) => {
  await open(page, state({ features: ALL }), opened(1));
  const box = field(page);
  await expect(box).toHaveAttribute("aria-controls", "rows");
  await expect(page.locator("#rows")).toHaveAttribute("role", "listbox");
  await expect(box).toHaveAttribute("aria-expanded", "true");
  await expect(box).toHaveAttribute("aria-activedescendant", (await selected(page).getAttribute("id"))!);
  await macEmit(page, { event: "trouble", trouble: "wont_start" });
  await expect(page.locator("#rows")).toHaveCount(0);
  await expect(box).toHaveAttribute("aria-expanded", "false");
  await expect(box).not.toHaveAttribute("aria-activedescendant");
});

test("more contrast: a solid bar with a light edge", async ({ page }) => {
  await page.emulateMedia({ contrast: "more" });
  await open(page);
  await expect(page.locator("html")).toHaveAttribute("data-hc", "");
  const bar = page.locator(".bar");
  await expect(bar).toHaveCSS("background-color", "rgb(22, 20, 26)");
  await expect(bar).toHaveCSS("border-top-color", "rgb(244, 230, 210)");
  // And it follows the setting as it changes.
  await page.emulateMedia({ contrast: "no-preference" });
  await expect(page.locator("html")).not.toHaveAttribute("data-hc");
});

test("reduced motion: the bar fades and nothing grows", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await mountMac(page, [state(), opened(1)], { motion: true });
  await expect(page.locator("html")).toHaveAttribute("data-reduce-motion", "");
  const scale = await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--m-scale").trim());
  expect(scale).toBe("1");
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await expect(page.locator("html")).not.toHaveAttribute("data-reduce-motion");
});

// ------------------------------------------------------ goldens

test("golden: drawing 1, the bar opens", async ({ page }) => {
  await open(page, state({ features: ALL }), opened(1));
  await expect(page.locator(".bar")).toHaveScreenshot("macbar-empty.png");
});

test("golden: drawing 2, find a file", async ({ page }) => {
  await open(page, state({ features: ALL }), opened(1));
  await typeAndFind(page, "rental contract", RENTAL);
  await expect(page.locator(".bar")).toHaveScreenshot("macbar-files.png");
});
