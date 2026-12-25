// Sheets: Home and End move to the first and the last column of the row.
import { expect, test } from "@playwright/test";
import { appCalls, mountApp } from "./harness";

const BOOK = { name: "Untitled", saved: false, dirty: false, sheets: [{ name: "Sheet1", rows: 100, cols: 26 }] };

test("Sheets: End goes to the last column of the row and Home to the first", async ({ page }) => {
  await mountApp(page, "office", { replies: { office_recent: { files: [] }, sheets_current: { open: false }, sheets_new: BOOK } });
  await expect.poll(async () => (await appCalls(page)).some((c) => c.call === "office_dirty")).toBe(true);
  await page.getByRole("button", { name: "New spreadsheet", exact: true }).click();
  const frame = page.frameLocator('iframe[title^="Spreadsheet"]');
  await expect(frame.getByRole("group", { name: "Formula bar" })).toBeVisible();
  await expect(frame.getByText("Opening…")).toHaveCount(0);
  const selected = frame.locator('[role="gridcell"][aria-selected="true"]');
  await frame.locator('[data-cell="C3"]').click();
  await expect(selected).toHaveAttribute("data-cell", "C3");
  await page.keyboard.press("End");
  await expect(selected).toHaveAttribute("data-cell", "Z3");
  await page.keyboard.press("Home");
  await expect(selected).toHaveAttribute("data-cell", "A3");
});
