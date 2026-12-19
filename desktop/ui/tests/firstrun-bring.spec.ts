// First-run's "Bring things over": looking for a bundle from the Windows
// assistant, bringing one over, and the copy's progress. The host is the mock.
import { expect, test } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import type { Event } from "../src/gen/Event";
import type { BringView } from "../src/gen/BringView";
import type { FirstRunView } from "../src/gen/FirstRunView";
import { calls, clearCalls, emit, mount } from "./harness";

const IDLE: BringView = {
  state: "idle",
  bundles: [],
  locked: 0,
  done_files: 0,
  total_files: 0,
  renamed: 0,
  left_out: 0,
  words: null,
};

function view(bring: Partial<BringView> = {}): Event {
  const data: FirstRunView = {
    step: "bring_over",
    steps: ["where", "model", "privacy", "bring_over"],
    index: 3,
    places: "device_only",
    key_saved: false,
    cap_usd: 5,
    model_note: "",
    location: false,
    time_zone: "Asia/Dubai",
    importer: true,
    bring: { ...IDLE, ...bring },
    error: null,
  };
  return { event: "first_run", data } as Event;
}

const ASHA = { token: "0123456789ab", drive: "SANDISK", windows_user: "Asha", made: "18 Dec 2026" };

test("the first press looks without asking for a password", async ({ page }) => {
  await mount(page, "firstrun", [view()]);
  await expect(page.locator('[data-part="bring-over-note"]')).toContainText("Nothing on the drive is changed");
  await clearCalls(page);
  await page.getByRole("button", { name: "Look for my files" }).click();
  expect(await calls(page)).toEqual([{ call: "first_run_import_find", args: { ask: false } }]);
});

test("a bundle that was found can be brought over by its token", async ({ page }) => {
  await mount(page, "firstrun", [view({ state: "found", bundles: [ASHA] })]);
  await expect(page.locator('[data-part="bundle"]')).toHaveText(/Asha's files on SANDISK, saved 18 Dec 2026/);
  await clearCalls(page);
  await page.getByRole("button", { name: "Bring it over" }).click();
  expect(await calls(page)).toEqual([{ call: "first_run_import_start", args: { token: "0123456789ab" } }]);
});

test("a locked drive is looked at only on its own press, which may ask for the password", async ({ page }) => {
  await mount(page, "firstrun", [
    view({ state: "found", locked: 1, words: "No bundle was found. Plug in the drive you saved it to, then look again." }),
  ]);
  await expect(page.locator('[data-part="locked"]')).toContainText("needs your password");
  await clearCalls(page);
  await page.getByRole("button", { name: "Look on this computer's drives" }).click();
  expect(await calls(page)).toEqual([{ call: "first_run_import_find", args: { ask: true } }]);
});

test("the copy shows its progress, and Continue still works while it runs", async ({ page }) => {
  await mount(page, "firstrun", [view({ state: "copying", bundles: [ASHA], done_files: 40, total_files: 160 })]);
  await expect(page.locator('[data-part="bring-progress"]')).toHaveAttribute("value", "40");
  await expect(page.locator('[data-part="bring-count"]')).toContainText("40 of 160 files copied");
  // No second copy can be started while one runs.
  await expect(page.getByRole("button", { name: "Bring it over" })).toHaveCount(0);
  await clearCalls(page);
  await page.locator('[data-part="primary"]').click();
  expect(await calls(page)).toEqual([{ call: "first_run_next" }]);
});

test("the end says what came, what was kept beside, and what was left out", async ({ page }) => {
  await mount(page, "firstrun", [view({ state: "copying", done_files: 1, total_files: 3 })]);
  await emit(
    page,
    view({ state: "done", done_files: 3, total_files: 3, renamed: 1, left_out: 1, words: "Your files are in your home folder." }),
  );
  const count = page.locator('[data-part="bring-count"]');
  await expect(count).toContainText("3 files copied.");
  await expect(count).toContainText("1 kept beside a file of the same name.");
  await expect(count).toContainText("1 left out; the originals are still on Windows.");
  await expect(page.locator('[data-part="bring-words"]')).toHaveText("Your files are in your home folder.");
});

test("words from the host are shown as text", async ({ page }) => {
  const odd = { ...ASHA, drive: "<img src=x onerror=alert(1)>", windows_user: "<b>A</b>" };
  await mount(page, "firstrun", [view({ state: "found", bundles: [odd] })]);
  await expect(page.locator('[data-part="bundle"] .bundle-name')).toHaveText(
    "<b>A</b>'s files on <img src=x onerror=alert(1)>, saved 18 Dec 2026",
  );
  await expect(page.locator('[data-part="bundle"] img')).toHaveCount(0);
});

test("every state passes axe", async ({ page }) => {
  for (const b of [
    {},
    { state: "looking" as const },
    { state: "found" as const, bundles: [ASHA], locked: 1 },
    { state: "copying" as const, done_files: 2, total_files: 9 },
    { state: "stopped" as const, done_files: 2, total_files: 9, words: "The copy stopped before the end." },
  ]) {
    await mount(page, "firstrun", [view(b)]);
    const r = await new AxeBuilder({ page }).include("main").analyze();
    expect(r.violations, JSON.stringify(b)).toEqual([]);
  }
});
