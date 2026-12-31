// Files: Delete on a drive that has no Bin (#478) asks, then deletes for good exactly what
// couldn't go to the Bin. What did go stays in the Bin.
import { expect, test, type Page } from "@playwright/test";
import { DOCUMENTS, filesView, NOW, showDocuments } from "./files-view";
import { appCalls, mountApp } from "./harness";

test.use({ timezoneId: "UTC" });

const BAKERY_PLAN = "c0000000000000000000000000000100";
const MARCH = "c0000000000000000000000000000102";
const MENU = "c0000000000000000000000000000104";

/** Bakery plan.docx and March orders.xlsx are on a drive with no Bin; the rest has one. */
async function open(page: Page) {
  await page.clock.setFixedTime(NOW);
  await mountApp(page, "files", { fs: { ...filesView(), noBin: [BAKERY_PLAN, MARCH] } });
  await showDocuments(page);
}

/** The names left in Documents, and in the Bin. */
const left = (page: Page) =>
  page.evaluate((docs) => {
    const fs = window.__mockApp!.fs!;
    return {
      documents: fs.items.filter((x) => x.parent === docs && !x.is_dir).map((x) => x.name),
      bin: fs.bin.map((x) => x.name),
    };
  }, DOCUMENTS);

const forever = (page: Page) => appCalls(page).then((cs) => cs.filter((c) => c.call === "files_delete_forever").map((c) => c.args));

test("two items with no Bin: one question, then exactly those two are deleted", async ({ page }) => {
  await open(page);
  await page.getByRole("option", { name: "March orders.xlsx," }).click({ modifiers: ["Control"] });
  await page.keyboard.press("Delete");
  const ask = page.getByRole("heading", { name: "This drive has no Bin. Delete 2 items for good? This can't be undone." });
  await expect(ask).toBeVisible();
  // Nothing is gone before the answer.
  expect((await left(page)).documents).toContain("Bakery plan.docx");
  await page.getByRole("button", { name: "Delete forever" }).click();
  await expect(ask).toBeHidden();
  expect(await forever(page)).toEqual([{ tokens: [BAKERY_PLAN, MARCH] }]);
  expect(await left(page)).toEqual({
    documents: ["Holiday budget 2027.xlsx", "Rental contract 2026.docx", "Menu, winter.pdf", "Letter to landlord.docx"],
    bin: ["Old notes.txt"],
  });
  await expect(page.getByRole("option", { name: "Bakery plan.docx," })).toHaveCount(0);
});

test("one with a Bin, one without: the one is binned, the other asked about alone", async ({ page }) => {
  await open(page);
  await page.getByRole("option", { name: "Menu, winter.pdf," }).click({ modifiers: ["Control"] });
  await page.keyboard.press("Delete");
  await expect(page.getByRole("heading", { name: "This drive has no Bin. Delete 1 item for good? This can't be undone." })).toBeVisible();
  expect((await left(page)).bin).toEqual(["Old notes.txt", "Menu, winter.pdf"]);
  await page.getByRole("button", { name: "Delete forever" }).click();
  expect(await forever(page)).toEqual([{ tokens: [BAKERY_PLAN] }]);
  const after = await left(page);
  expect(after.documents).not.toContain("Bakery plan.docx");
  expect(after.documents).toContain("March orders.xlsx");
  // What went to the Bin stays there.
  expect(after.bin).toEqual(["Old notes.txt", "Menu, winter.pdf"]);
});

test("Keep them deletes nothing", async ({ page }) => {
  await open(page);
  await page.keyboard.press("Delete");
  await expect(page.getByRole("heading", { name: "This drive has no Bin. Delete 1 item for good? This can't be undone." })).toBeVisible();
  await page.getByRole("button", { name: "Keep them" }).click();
  expect(await forever(page)).toEqual([]);
  expect((await left(page)).documents).toContain("Bakery plan.docx");
  await expect(page.getByRole("option", { name: "Bakery plan.docx," })).toBeVisible();
});
