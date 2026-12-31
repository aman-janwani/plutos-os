// Files: in a narrow window the names stay readable (#490). The preview gives way first, then
// the kind and date columns; the size goes last.
import { expect, test, type Page } from "@playwright/test";
import { filesView, NOW, showDocuments } from "./files-view";
import { mountApp } from "./harness";

test.use({ timezoneId: "UTC" });

/** The least width a name gets, in CSS pixels. */
const READABLE = 120;

async function open(page: Page, width: number, byKind: boolean) {
  await page.setViewportSize({ width, height: 800 });
  await page.clock.setFixedTime(NOW);
  await mountApp(page, "files", { fs: filesView() });
  await showDocuments(page);
  if (byKind) {
    await page.getByRole("button", { name: "More", exact: true }).click();
    await page.getByRole("menuitem", { name: "Kind", exact: true }).click();
    await expect(page.locator(".list.rows.kinds")).toHaveCount(1);
  }
}

/** Each row's box for `cell`, for the rows that have one shown. */
const boxes = (page: Page, cell: string) =>
  page.locator(`.list.rows .item > ${cell}`).evaluateAll((els) =>
    els
      .map((e) => e.getBoundingClientRect())
      .filter((r) => r.width > 1 && r.height > 1)
      .map((r) => ({ x: Math.round(r.x), right: Math.round(r.right), width: r.width })),
  );

for (const width of [1200, 800, 683, 640]) {
  for (const byKind of [false, true]) {
    test(`at ${width} px${byKind ? ", sorted by kind," : ""} every name is readable and the columns line up`, async ({ page }) => {
      await open(page, width, byKind);
      const name = page.getByRole("option", { name: "Rental contract 2026.docx," }).locator(".name");
      await expect(name).toBeVisible();
      await expect(name).toHaveText("Rental contract 2026.docx");
      const names = await boxes(page, ".name");
      expect(names.length).toBeGreaterThan(5);
      for (const n of names) expect(n.width).toBeGreaterThanOrEqual(READABLE);
      // Each column starts at the same place in every row, and after the name.
      for (const cell of [".size", ".kind", ".date"]) {
        const cells = await boxes(page, cell);
        expect(new Set(cells.map((c) => c.x)).size, cell).toBeLessThanOrEqual(1);
        for (const c of cells) expect(c.x, cell).toBeGreaterThanOrEqual(names[0]!.right);
      }
      // The size stays at every width here.
      expect((await boxes(page, ".size")).length).toBeGreaterThan(5);
    });
  }
}

test("the preview is there in a wide window and gives way first in a narrow one", async ({ page }) => {
  await open(page, 1200, false);
  await expect(page.locator("aside.preview")).toBeVisible();
  await page.setViewportSize({ width: 800, height: 800 });
  await expect(page.locator("aside.preview")).toBeHidden();
  // The date is still there at 800 px.
  expect((await boxes(page, ".date")).length).toBeGreaterThan(5);
});
