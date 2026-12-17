// Zip files in Files (#78). The side panel shows what is inside the zip that is
// chosen; a double-click or Enter takes its files out; a line at the bottom says
// how far that is, asks about a zip that grows huge, and gives the result with
// Open and Undo. A zip another program opened is only shown. The host is
// src/lib/mock-appbridge.ts: what may come out of a zip, and where it goes, is
// Rust, tested in pikko-apps-core, in the app host and in the rig
// (docker/app-tests/t_files_zip.sh). What the assistant can do is in
// pap-apps.spec.ts.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { Entry } from "../src/gen/apps/Entry";
import type { JobEnd } from "../src/gen/apps/JobEnd";
import type { JobView } from "../src/gen/apps/JobView";
import type { ZipView } from "../src/gen/apps/ZipView";
import { appCalls, emitApp, mountApp, setReply, type MockFs, type MockZip } from "./harness";

const HOME = "b0000000000000000000000000000001";
const DOWNLOADS = "b0000000000000000000000000000002";
const BILL = "b0000000000000000000000000000003";
const FILMS = "b0000000000000000000000000000004";
const TRIP = "b0000000000000000000000000000005";
/** The folder that comes out of Goa trip.zip. */
const MADE = "b0000000000000000000000000000006";
/** A zip in a mail program's own folder. */
const OUTSIDE = "b0000000000000000000000000000007";

const GOA: ZipView = {
  files: 120,
  folders: 3,
  size: 486_000_000,
  names: ["Beach at sunrise.jpg", "Boat ride.mp4", "Hotel booking.pdf", "Old Goa church.jpg", "Spice farm.jpg", "Train tickets.pdf", "Trip plan.docx"],
};
const HUGE = "This 2 MB zip holds 40 GB. Extract it anyway?";

const home = (zips: Record<string, MockZip> = {}): MockFs => ({
  places: [
    { id: "home", label: "Home", token: HOME },
    { id: "downloads", label: "Downloads", token: DOWNLOADS },
  ],
  items: [
    { token: HOME, name: "Home", parent: null, is_dir: true },
    { token: DOWNLOADS, name: "Downloads", parent: HOME, is_dir: true },
    { token: BILL, name: "Electricity bill.pdf", parent: HOME, is_dir: false },
    { token: FILMS, name: "Films.zip", parent: HOME, is_dir: false },
    { token: TRIP, name: "Goa trip.zip", parent: HOME, is_dir: false },
  ],
  bin: [],
  opened: [],
  zips: { [TRIP]: { inside: GOA }, [FILMS]: { inside: { files: 2, folders: 0, size: 9_400_000_000, names: ["One.mkv", "Two.mkv"] } }, ...zips },
});

const entry = (token: string, name: string, is_dir = false): Entry => ({
  token,
  name,
  kind: is_dir ? "folder" : "archive",
  size: is_dir ? 0 : 480_000_000,
  modified: 1_700_000_000,
  is_dir,
  hidden: false,
  link_outside: false,
});

const running: JobView = { job: 1, state: "running", title: "Extracting Goa trip.zip", files: 42, of: 120, percent: 35 };
const ready: JobEnd = { job: 1, message: "Goa trip is ready.", undoable: true, made: entry(MADE, "Goa trip", true), place: HOME };
const failed: JobEnd = { job: 1, message: "Stopped. Nothing was extracted.", undoable: false, made: null, place: null };

// ---- the page, as a person finds things on it ---------------------------------

const row = (page: Page, name: string) => page.getByRole("option", { name: `${name},` });
const panel = (page: Page) => page.getByRole("complementary", { name: "Preview" });
const lines = (page: Page) => page.getByRole("region", { name: "Zip files" });
const question = (page: Page) => page.getByRole("alertdialog", { name: HUGE });
/** The line for messages that aren't about a job. */
const message = (page: Page) => page.getByRole("status", { name: "Files" });
const folder = (page: Page) => page.getByRole("navigation", { name: "Where you are" }).locator('[aria-current="page"]');

async function mountFiles(page: Page, fs: MockFs = home()) {
  await mountApp(page, "files", { fs });
  await expect(row(page, "Goa trip.zip")).toBeVisible();
}

/** Opens Files as the host does for another program: `zip` is what that program opened. */
async function mountFor(page: Page, zip: { entry: Entry; into: string | null }, opts: { state?: object; zips?: Record<string, MockZip> } = {}) {
  const launch = { place: null, folder: zip.into === null ? HOME : null, notice: null, zip };
  const state = opts.state ? JSON.stringify(opts.state) : null;
  await mountApp(page, "files", { fs: home(opts.zips), replies: { app_ready: { state, launch } } });
  await expect(row(page, "Goa trip.zip")).toBeVisible();
}

/** The calls `pattern` names, in order. */
const calls = async (page: Page, pattern: RegExp) => (await appCalls(page)).filter((c) => pattern.test(c.call));
const extracts = (page: Page) => calls(page, /^files_zip_extract/);
const beside = (token: string, anyway = false) => ({ call: "files_zip_extract", args: { token, anyway } });

/** The host has news: these jobs are there, and these are over. */
async function news(page: Page, jobs: JobView[], ended: JobEnd[] = []) {
  await page.evaluate(
    ([jobs, ended]) => {
      const fs = window.__mockApp!.fs!;
      fs.jobs = jobs;
      fs.ended = ended;
      for (const { made, place } of ended) {
        if (made) fs.items.push({ token: made.token, name: made.name, parent: place, is_dir: made.is_dir });
      }
    },
    [jobs, ended] as const,
  );
  await emitApp(page, { event: "files_jobs", data: null });
}

/** Long enough for anything the page would do by itself to have happened. */
const settle = (page: Page) => page.waitForTimeout(400);

async function serious(page: Page) {
  const r = await new AxeBuilder({ page }).analyze();
  return r.violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
}

// ---- what is inside -------------------------------------------------------------

test("a zip that is chosen shows what is inside, and nothing is taken out", async ({ page }) => {
  await mountFiles(page);
  await row(page, "Goa trip.zip").click();
  await expect(panel(page)).toContainText("120 files, 486 MB");
  await expect(panel(page).getByRole("heading")).toHaveText("Goa trip.zip");
  await expect(panel(page).getByRole("listitem")).toHaveText([...GOA.names, "and 113 more"]);
  await expect(panel(page).getByRole("button")).toHaveText(["Extract", "Extract to…"]);
  await settle(page);
  expect(await calls(page, /^files_zip/)).toEqual([{ call: "files_zip_look", args: { token: TRIP } }]);
  // Another file has the panel it always had.
  await row(page, "Electricity bill.pdf").click();
  await expect(panel(page)).toContainText("PDF");
  await expect(panel(page).getByRole("button")).toHaveCount(0);
});

test("what is inside is said in plain words", async ({ page }) => {
  await mountFiles(page);
  const seven = ["1", "2", "3", "4", "5", "6", "7"];
  const cases: [ZipView, string, string[]][] = [
    [{ files: 1, folders: 0, size: 12, names: ["note.txt"] }, "1 file, 12 B", ["note.txt"]],
    [{ files: 8, folders: 2, size: 1_500, names: seven }, "8 files, 1.5 KB", [...seven, "and 1 more"]],
    [{ files: 0, folders: 1, size: 0, names: ["Empty"] }, "1 folder", ["Empty"]],
    [{ files: 0, folders: 9, size: 0, names: seven }, "9 folders", [...seven, "and 2 more"]],
  ];
  for (const [inside, words, names] of cases) {
    await row(page, "Electricity bill.pdf").click();
    await page.evaluate(([t, inside]) => (window.__mockApp!.fs!.zips![t] = { inside }), [TRIP, inside] as const);
    await row(page, "Goa trip.zip").click();
    await expect(panel(page).getByText(words, { exact: true })).toBeVisible();
    await expect(panel(page).getByRole("listitem")).toHaveText(names);
  }
});

test("a zip that can't be opened says why, and has no buttons", async ({ page }) => {
  const why = "This zip has a password. Plutos can't open those yet.";
  await mountFiles(page, home({ [TRIP]: { inside: { err: why } } }));
  await row(page, "Goa trip.zip").click();
  await expect(panel(page)).toContainText(why);
  await expect(panel(page).getByRole("button")).toHaveCount(0);
});

test("a name from inside a zip is only text", async ({ page }) => {
  const names = ['<img src=x onerror="window.__bad=1">.txt', "a‮gpj.exe"];
  await mountFiles(page, home({ [TRIP]: { inside: { files: 2, folders: 0, size: 2, names } } }));
  await row(page, "Goa trip.zip").click();
  await expect(panel(page).getByRole("listitem")).toHaveText(names);
  await expect(panel(page).locator("img")).toHaveCount(0);
  // Text that runs backwards stays in its own line.
  await expect(panel(page).getByRole("listitem").first()).toHaveCSS("unicode-bidi", "isolate");
});

test("a zip that is only passed isn't looked at, and moving on ends a look", async ({ page }) => {
  await page.clock.install({ time: new Date("2026-12-17T10:00:00") });
  await mountFiles(page);
  await page.clock.pauseAt(new Date("2026-12-17T10:30:00"));
  await page.evaluate(() => (window.__mockApp!.delays.files_zip_look = 5_000));
  await row(page, "Electricity bill.pdf").click();
  await page.clock.runFor(1_000);
  // Films.zip for a moment, then Goa trip.zip.
  await page.keyboard.press("ArrowRight");
  await page.clock.runFor(200);
  await page.keyboard.press("ArrowRight");
  await page.clock.runFor(200);
  expect(await calls(page, /^files_zip/)).toEqual([]);
  await page.clock.runFor(400);
  expect(await calls(page, /^files_zip/)).toEqual([{ call: "files_zip_look", args: { token: TRIP } }]);
  // A look that takes long says so.
  await expect(panel(page)).not.toContainText("Looking inside…");
  await page.clock.runFor(1_000);
  await expect(panel(page)).toContainText("Looking inside…");
  await page.keyboard.press("Home");
  await page.clock.runFor(1_000);
  expect((await calls(page, /^files_zip/)).map((c) => c.call)).toEqual(["files_zip_look", "files_zip_look_stop"]);
});

// ---- taking the files out ----------------------------------------------------------

test("a double-click takes the files out at once", async ({ page }) => {
  await mountFiles(page);
  await row(page, "Goa trip.zip").dblclick();
  await expect.poll(() => extracts(page)).toEqual([beside(TRIP)]);
  await settle(page);
  expect(await extracts(page)).toHaveLength(1);
  // No question, and no other program.
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  expect(await page.evaluate(() => window.__mockApp!.fs!.opened)).toEqual([]);
});

test("Enter takes the files out, once however long it is held", async ({ page }) => {
  await mountFiles(page);
  await row(page, "Goa trip.zip").click();
  for (let i = 0; i < 5; i++) await page.keyboard.down("Enter");
  await page.keyboard.up("Enter");
  await expect.poll(() => extracts(page)).toEqual([beside(TRIP)]);
  await settle(page);
  expect(await extracts(page)).toHaveLength(1);
});

test("the panel's buttons take the files out, with the keyboard too", async ({ page }) => {
  await mountFiles(page);
  await row(page, "Goa trip.zip").click();
  // A double-click on the button is one press.
  await panel(page).getByRole("button", { name: "Extract", exact: true }).dblclick();
  await expect.poll(() => extracts(page)).toEqual([beside(TRIP)]);
  // From the list, Tab reaches the buttons.
  await page.getByRole("listbox", { name: "Files" }).focus();
  await page.keyboard.press("Tab");
  await expect(panel(page).getByRole("button", { name: "Extract", exact: true })).toBeFocused();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  const picked = { call: "files_zip_extract_to", args: { token: TRIP, anyway: false } };
  await expect.poll(() => extracts(page)).toEqual([beside(TRIP), picked]);
});

test("closing the folder dialog says nothing", async ({ page }) => {
  await mountFiles(page, home({ [TRIP]: { inside: GOA, closed: true } }));
  await row(page, "Goa trip.zip").click();
  await panel(page).getByRole("button", { name: "Extract to…" }).click();
  await expect.poll(() => extracts(page)).toHaveLength(1);
  await settle(page);
  await expect(message(page)).toHaveCount(0);
  await expect(lines(page)).toHaveCount(0);
});

test("the File menu takes them out too, and wants a zip", async ({ page }) => {
  await mountFiles(page);
  const menu = (item: string) => emitApp(page, { event: "menu", data: { item } });
  await menu("file.extract");
  await expect(message(page)).toContainText("Choose a zip file first.");
  await row(page, "Electricity bill.pdf").click();
  await expect(panel(page)).toContainText("No preview.");
  await menu("file.extract_to");
  await settle(page);
  expect(await extracts(page)).toEqual([]);
  await row(page, "Goa trip.zip").click();
  await expect(panel(page).getByRole("button")).toHaveCount(2);
  await menu("file.extract");
  await menu("file.extract_to");
  await expect.poll(() => extracts(page)).toEqual([beside(TRIP), { call: "files_zip_extract_to", args: { token: TRIP, anyway: false } }]);
});

test("a zip that doesn't fit says why and isn't asked about", async ({ page }) => {
  const why = "This zip needs 40 GB, and only 12 GB is free.";
  await mountFiles(page, home({ [TRIP]: { inside: GOA, refuse: why, ask: HUGE } }));
  await row(page, "Goa trip.zip").dblclick();
  await expect(message(page)).toContainText(why);
  await expect(question(page)).toHaveCount(0);
});

test("a zip that grows huge is asked about first", async ({ page }) => {
  await mountFiles(page, home({ [TRIP]: { inside: GOA, ask: HUGE } }));
  const no = question(page).getByRole("button", { name: "Don't extract" });
  const list = page.getByRole("listbox", { name: "Files" });

  // The answer that does nothing is the one at hand, for Enter and for Esc.
  await row(page, "Goa trip.zip").dblclick();
  await expect(no).toBeFocused();
  await expect(no).toHaveClass(/\bgo\b/);
  await page.keyboard.press("Enter");
  await expect(question(page)).toHaveCount(0);
  await expect(list).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(no).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(question(page)).toHaveCount(0);
  await expect(list).toBeFocused();
  expect(await extracts(page)).toEqual([beside(TRIP), beside(TRIP)]);

  await page.keyboard.press("Enter");
  await expect(no).toBeFocused();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(question(page)).toHaveCount(0);
  await expect.poll(() => extracts(page)).toEqual([beside(TRIP), beside(TRIP), beside(TRIP), beside(TRIP, true)]);

  // "Extract to…" asks the same, and "anyway" is still for the folder picked.
  await panel(page).getByRole("button", { name: "Extract to…" }).click();
  await question(page).getByRole("button", { name: "Extract anyway" }).click();
  await expect.poll(async () => (await extracts(page)).slice(4)).toEqual([
    { call: "files_zip_extract_to", args: { token: TRIP, anyway: false } },
    { call: "files_zip_extract_to", args: { token: TRIP, anyway: true } },
  ]);
});

test("the question leaves the field someone types in alone", async ({ page }) => {
  await mountFiles(page, home({ [TRIP]: { inside: GOA, ask: HUGE } }));
  await page.evaluate(() => (window.__mockApp!.delays.files_zip_extract = 400));
  await row(page, "Goa trip.zip").dblclick();
  const ask = page.getByRole("textbox", { name: "Ask Files" });
  await ask.focus();
  await expect(question(page)).toBeVisible();
  await expect(ask).toBeFocused();
});

// ---- while it runs ---------------------------------------------------------------------

test("a job has one line: what it does, how far it is, and Cancel", async ({ page }) => {
  await mountFiles(page);
  await news(page, [running]);
  const line = lines(page).getByRole("group", { name: "Extracting Goa trip.zip" });
  await expect(line).toContainText("42 of 120 files");
  await expect(line.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "35");
  // Read out once, not again with every file.
  await expect(line.getByRole("status")).toHaveText("Extracting Goa trip.zip");
  // The thin line is as long as the job is far.
  const part = await line.getByRole("progressbar").evaluate((bar) => {
    const whole = bar.getBoundingClientRect();
    for (const a of bar.getAnimations({ subtree: true })) a.finish();
    return (bar.firstElementChild!.getBoundingClientRect().right - whole.left) / whole.width;
  });
  expect(part).toBeCloseTo(0.35, 2);
  // The list is above it, not under it, and goes on working.
  const bottom = await page.locator(".listwrap").evaluate((el) => el.getBoundingClientRect().bottom);
  expect(bottom).toBeLessThanOrEqual((await lines(page).boundingBox())!.y);
  await page.getByRole("button", { name: "Downloads" }).click();
  await expect(folder(page)).toHaveText("Downloads");
  await expect(line).toBeVisible();

  await line.getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, /^files_job_/)).toEqual([{ call: "files_job_cancel", args: { job: 1 } }]);
  // It stops when the host says so, and can't be pressed twice.
  await emitApp(page, { event: "files_jobs", data: null });
  await expect(line).toContainText("Stopping…");
  await expect(line.getByRole("button")).toHaveCount(0);
  await news(page, [], [failed]);
  await expect(line).toHaveCount(0);
  await expect(lines(page)).toContainText("Stopped. Nothing was extracted.");
  await expect(lines(page).getByRole("button")).toHaveCount(0);
});

test("a second job waits its turn and says so", async ({ page }) => {
  await mountFiles(page);
  await news(page, [running, { job: 2, state: "waiting", title: "Extracting Films.zip", files: 0, of: 2, percent: 0 }]);
  const second = lines(page).getByRole("group", { name: "Extracting Films.zip" });
  await expect(second).toContainText("Waiting its turn");
  await expect(second.getByRole("progressbar")).toHaveCount(0);
  await second.getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, /^files_job_/)).toEqual([{ call: "files_job_cancel", args: { job: 2 } }]);
});

test("progress doesn't draw the list again", async ({ page }) => {
  await mountFiles(page);
  await news(page, [running]);
  await expect(lines(page)).toContainText("42 of 120 files");
  await page.evaluate(() => {
    const w = window as unknown as { __drawn: number };
    w.__drawn = 0;
    // Sorting the names is what every drawing of the list begins with.
    const compare = String.prototype.localeCompare as (this: string, ...a: unknown[]) => number;
    String.prototype.localeCompare = function (this: string, ...a: unknown[]) {
      w.__drawn += 1;
      return compare.apply(this, a);
    };
  });
  for (const files of [50, 60, 70]) {
    await news(page, [{ ...running, files }]);
    await expect(lines(page)).toContainText(`${files} of 120 files`);
  }
  expect(await page.evaluate(() => (window as unknown as { __drawn: number }).__drawn)).toBe(0);
});

// ---- when it is done ---------------------------------------------------------------------

test("the result has Open and Undo, and the new folder is chosen", async ({ page }) => {
  await mountFiles(page);
  await row(page, "Goa trip.zip").click();
  await news(page, [running]);
  await news(page, [], [ready]);
  await expect(lines(page)).toContainText("Goa trip is ready.");
  await expect(lines(page).getByRole("button")).toHaveText(["Open", "Undo"]);
  await expect(lines(page).getByRole("progressbar")).toHaveCount(0);
  await expect(row(page, "Goa trip")).toHaveAttribute("aria-selected", "true");
  await expect(row(page, "Goa trip.zip")).toHaveAttribute("aria-selected", "false");

  await lines(page).getByRole("button", { name: "Open" }).click();
  await expect(folder(page)).toHaveText("Goa trip");
  // Its own job is taken back, and nobody is left in a folder that is gone.
  await lines(page).getByRole("button", { name: "Undo" }).click();
  await expect(folder(page)).toHaveText("Home");
  await expect(message(page)).toContainText("Undone.");
  await expect(lines(page)).toHaveCount(0);
  await expect(row(page, "Goa trip.zip")).toBeVisible();
  await expect(row(page, "Goa trip")).toHaveCount(0);
  expect(await calls(page, /^files_(job_)?undo$/)).toEqual([{ call: "files_job_undo", args: { job: 1 } }]);
});

test("two results have a line each, and each Undo is for its own", async ({ page }) => {
  await mountFiles(page);
  const films: JobEnd = { ...failed, job: 2, message: "This zip is damaged, so nothing was extracted." };
  await news(page, [], [ready]);
  await news(page, [], [films]);
  // A later result doesn't take the first one's Undo away, nor hide a failure.
  await expect(lines(page)).toContainText("Goa trip is ready.");
  await expect(lines(page)).toContainText(films.message);
  await lines(page).getByRole("button", { name: "Undo" }).click();
  await expect.poll(() => calls(page, /^files_job_undo$/)).toEqual([{ call: "files_job_undo", args: { job: 1 } }]);
  await expect(row(page, "Goa trip")).toHaveCount(0);
  await expect(lines(page)).toContainText(films.message);
});

test("a result chooses nothing for someone who is doing something else", async ({ page }) => {
  await mountFiles(page);
  // Several chosen by hand.
  await row(page, "Electricity bill.pdf").click();
  await row(page, "Films.zip").click({ modifiers: ["ControlOrMeta"] });
  await news(page, [], [ready]);
  await expect(row(page, "Goa trip")).toHaveAttribute("aria-selected", "false");
  await expect(row(page, "Electricity bill.pdf")).toHaveAttribute("aria-selected", "true");
  await expect(row(page, "Films.zip")).toHaveAttribute("aria-selected", "true");

  // A name being changed.
  await row(page, "Electricity bill.pdf").click();
  await page.keyboard.press("F2");
  const name = page.getByRole("textbox", { name: "New name" });
  await expect(name).toBeFocused();
  const second = "b0000000000000000000000000000008";
  await news(page, [], [{ ...ready, job: 2, made: entry(second, "Films", true) }]);
  await expect(row(page, "Films")).toHaveAttribute("aria-selected", "false");
  await expect(name).toBeFocused();
  await page.keyboard.press("Escape");

  // Another folder.
  await page.getByRole("button", { name: "Downloads" }).click();
  await expect(folder(page)).toHaveText("Downloads");
  const third = "b0000000000000000000000000000009";
  await news(page, [], [{ ...ready, job: 3, message: "Films (2) is ready.", made: entry(third, "Films (2)", true) }]);
  await expect(lines(page)).toContainText("Films (2) is ready.");
  await expect(page.getByRole("option")).toHaveCount(0);
});

test("a new folder isn't listed twice when the rest of a long list comes", async ({ page }) => {
  await mountFiles(page);
  const part = (entries: Entry[], next_offset: number | null) => ({ crumbs: [{ label: "Home", token: HOME }], entries, next_offset });
  await setReply(page, "files_list", part([entry(TRIP, "Goa trip.zip")], 1));
  await page.getByRole("button", { name: "Home" }).first().click();
  await expect(page.getByRole("option")).toHaveCount(1);
  await news(page, [], [ready]);
  await expect(row(page, "Goa trip")).toHaveAttribute("aria-selected", "true");
  await setReply(page, "files_list", part([entry(MADE, "Goa trip", true), entry(FILMS, "Films.zip")], null));
  await page.getByRole("button", { name: "Show more" }).click();
  await expect(page.getByRole("option")).toHaveCount(3);
});

test("a result stays until someone has had time to read it", async ({ page }) => {
  await page.clock.install({ time: new Date("2026-12-17T10:00:00") });
  await page.addInitScript(() => {
    (window as unknown as { __looking: boolean }).__looking = false;
    document.hasFocus = () => (window as unknown as { __looking: boolean }).__looking;
  });
  await mountFiles(page);
  await news(page, [], [ready]);
  await expect(lines(page)).toContainText("Goa trip is ready.");
  // The window is behind another one.
  await page.clock.fastForward(60_000);
  await expect(lines(page)).toContainText("Goa trip is ready.");
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.clock.fastForward(9_000);
  await expect(lines(page)).toContainText("Goa trip is ready.");
  await page.clock.fastForward(2_000);
  await expect(lines(page)).toHaveCount(0);
});

// ---- opened by another program ---------------------------------------------------------------

test("a zip another program opened is shown, not extracted", async ({ page }) => {
  await mountFor(page, { entry: entry(TRIP, "Goa trip.zip"), into: null });
  await expect(row(page, "Goa trip.zip")).toHaveAttribute("aria-selected", "true");
  await expect(panel(page)).toContainText("120 files, 486 MB");
  await settle(page);
  expect(await extracts(page)).toEqual([]);
  // Then it is like any other.
  await page.keyboard.press("Enter");
  await expect.poll(() => extracts(page)).toEqual([beside(TRIP)]);
});

test("a zip from a place Files can't show has the same panel", async ({ page }) => {
  const zips = { [OUTSIDE]: { inside: GOA } };
  const zip = { entry: entry(OUTSIDE, "Invoices.zip"), into: "Downloads" };
  await mountFor(page, zip, { zips });
  await expect(folder(page)).toHaveText("Home");
  await expect(panel(page).getByRole("heading")).toHaveText("Invoices.zip");
  await expect(panel(page)).toContainText("120 files, 486 MB");
  await expect(panel(page).getByRole("button")).toHaveText(["Extract to Downloads", "Extract to…"]);
  await settle(page);
  expect(await extracts(page)).toEqual([]);
  // Choosing something else shows that, and the zip comes back after.
  await row(page, "Electricity bill.pdf").click();
  await expect(panel(page).getByRole("heading")).toHaveText("Electricity bill.pdf");
  await row(page, "Electricity bill.pdf").click({ modifiers: ["ControlOrMeta"] });
  await expect(panel(page).getByRole("heading")).toHaveText("Invoices.zip");
  await page.getByRole("listbox", { name: "Files" }).focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => extracts(page)).toEqual([beside(OUTSIDE)]);
  await expect(panel(page)).toContainText("Select a file to see it here.");
  // Enter again is for nothing.
  await page.keyboard.press("Enter");
  await settle(page);
  expect(await extracts(page)).toHaveLength(1);

  // Files was hidden, and its page starts again.
  const saved = (await calls(page, /^app_save_state$/)).at(-1) as { args: { state: string } };
  expect(JSON.parse(saved.args.state)).toEqual({ token: HOME, zip_done: true });
});

test("Files that comes back shows such a zip again, unless it was extracted", async ({ page }) => {
  const zips = { [OUTSIDE]: { inside: GOA } };
  const zip = { entry: entry(OUTSIDE, "Invoices.zip"), into: "Downloads" };
  await mountFor(page, zip, { zips, state: { token: HOME } });
  await expect(panel(page).getByRole("heading")).toHaveText("Invoices.zip");
  await mountFor(page, zip, { zips, state: { token: HOME, zip_done: true } });
  await expect(panel(page)).toContainText("Select a file to see it here.");
});

test("Files that comes back asks for its jobs", async ({ page }) => {
  const fs = home();
  fs.items.push({ token: MADE, name: "Goa trip", parent: HOME, is_dir: true });
  await mountFiles(page, { ...fs, jobs: [{ ...running, job: 2, title: "Extracting Films.zip" }], ended: [ready] });
  await expect(lines(page)).toContainText("Goa trip is ready.");
  await expect(lines(page).getByRole("group", { name: "Extracting Films.zip" })).toContainText("42 of 120 files");
  await expect(row(page, "Goa trip")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("option", { name: "Goa trip," })).toHaveCount(1);
});

test("a zip the assistant found is looked at first", async ({ page }) => {
  await mountFiles(page);
  const found = { token: TRIP, name: "Goa trip.zip", folder: "Home", size: 480_000_000, modified: 1_700_000_000 };
  await setReply(page, "agent_ask", { kind: "files", data: { message: "I found 1 file.", place: "device", hidden: 0, results: [found] } });
  await page.getByRole("textbox", { name: "Ask Files" }).fill("find my trip");
  await page.keyboard.press("Enter");
  await page.getByRole("button", { name: /^Goa trip\.zip/ }).focus();
  await page.keyboard.press("Enter");
  await expect(row(page, "Goa trip.zip")).toHaveAttribute("aria-selected", "true");
  await expect(panel(page)).toContainText("120 files, 486 MB");
  await settle(page);
  expect(await extracts(page)).toEqual([]);
});

// ---- accessibility ----------------------------------------------------------------------------

test("axe: the panel, the question, a job and its result", async ({ page }) => {
  await mountFiles(page, home({ [TRIP]: { inside: GOA, ask: HUGE } }));
  await row(page, "Goa trip.zip").click();
  await expect(panel(page)).toContainText("120 files, 486 MB");
  await page.keyboard.press("Enter");
  await expect(question(page)).toBeVisible();
  await news(page, [{ ...running, job: 2 }, { ...running, job: 3, title: "Extracting Films.zip", state: "waiting" }], [{ ...ready, place: DOWNLOADS }]);
  await expect(lines(page).getByRole("button", { name: "Undo" })).toBeVisible();
  await expect(panel(page).getByRole("button")).toHaveCount(2);
  expect(await serious(page)).toEqual([]);
  // High contrast, which has other colours.
  await page.evaluate(() => document.documentElement.setAttribute("data-hc", ""));
  expect(await serious(page)).toEqual([]);
});

test("with larger text in a small window everything can still be reached", async ({ page }) => {
  await mountFor(page, { entry: entry(OUTSIDE, "Invoices.zip"), into: "Downloads" }, { zips: { [OUTSIDE]: { inside: GOA, ask: HUGE } } });
  await page.setViewportSize({ width: 960, height: 640 });
  await page.evaluate(() => document.documentElement.style.setProperty("--text-scale", "1.5"));
  await expect(panel(page)).toContainText("120 files, 486 MB");
  await page.keyboard.press("Enter");
  await expect(question(page)).toBeVisible();
  await news(page, [{ ...running, job: 2 }], [{ ...ready, place: DOWNLOADS }]);
  await expect(lines(page).getByRole("button", { name: "Undo" })).toBeVisible();
  const buttons = [...(await panel(page).getByRole("button").all()), ...(await lines(page).getByRole("button").all()), page.getByRole("button", { name: "Ask", exact: true })];
  expect(buttons).toHaveLength(8);
  for (const b of buttons) {
    await b.scrollIntoViewIfNeeded();
    const box = (await b.boundingBox())!;
    const name = await b.textContent();
    expect(box.x, name!).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width, name!).toBeLessThanOrEqual(960);
    expect(box.y + box.height, name!).toBeLessThanOrEqual(640);
    // Nothing lies over it.
    const hit = await b.evaluate((el) => {
      const r = el.getBoundingClientRect();
      return el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
    });
    expect(hit, name!).toBe(true);
  }
});
