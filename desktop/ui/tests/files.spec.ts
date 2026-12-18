// Files as a white window (board PvFiles, the "Files window"): the places on
// the left with the chosen one on the chosen fill, the folder's name as its
// heading, folders blue and files quiet, the chosen row on the chosen fill.
// What Files does is in files-zip.spec.ts and pap-apps.spec.ts; its
// accessibility (axe, high contrast, motion) in a11y.spec.ts.
import { expect, test } from "@playwright/test";
import { filesView, showDocuments, showZipLines } from "./files-view";
import { mountApp } from "./harness";

test.beforeEach(async ({ page }) => {
  await mountApp(page, "files", { fs: filesView() });
  await expect(page.getByRole("option", { name: "Goa trip.zip," })).toBeVisible();
});

test("the page is white, and the chosen place and row are on the chosen fill", async ({ page }) => {
  await showDocuments(page);
  const look = await page.evaluate(() => {
    const bg = (sel: string) => getComputedStyle(document.querySelector(sel)!).backgroundColor;
    return {
      frame: bg(".app-frame"),
      place: bg('.place[aria-current="true"]'),
      row: bg(".item.sel"),
      side: getComputedStyle(document.querySelector(".side")!).width,
      heading: getComputedStyle(document.querySelector('.crumb[aria-current="page"]')!).fontSize,
    };
  });
  expect(look).toEqual({ frame: "rgb(255, 255, 255)", place: "rgb(231, 238, 252)", row: "rgb(231, 238, 252)", side: "170px", heading: "17px" });
});

test("golden files-list", async ({ page }) => {
  await showDocuments(page);
  await page.mouse.move(0, 0);
  await expect(page).toHaveScreenshot("files-list.png");
});

test("golden files-zip-lines", async ({ page }) => {
  await showZipLines(page);
  await expect(page.getByRole("region", { name: "Zip files" })).toContainText("Photos 2025 is ready.");
  await page.mouse.move(0, 0);
  await expect(page).toHaveScreenshot("files-zip-lines.png");
});

test("golden files-high-contrast", async ({ page }) => {
  await page.emulateMedia({ contrast: "more" });
  await expect(page.locator("html")).toHaveAttribute("data-hc", "");
  await showDocuments(page);
  await page.mouse.move(0, 0);
  await expect(page).toHaveScreenshot("files-high-contrast.png");
});
