// Right-to-left text: every field takes its direction from what is typed in
// it (base.css), so Arabic or Hebrew reads from the right while the layout
// around it stays as it is.
import { expect, test, type Page } from "@playwright/test";
import { mount, mountApp, type MockNote } from "./harness";

const bidi = (page: Page, selector: string) =>
  page.locator(selector).first().evaluate((el) => getComputedStyle(el).unicodeBidi);

test("a surface's field follows the direction of its own text", async ({ page }) => {
  await mount(page, "appsgrid");
  const field = page.getByRole("searchbox", { name: "Find an app" });
  await field.fill("الملاحظات");
  expect(await bidi(page, "#find")).toBe("plaintext");
  // The field itself is not turned around: it keeps its place in the pill.
  expect(await page.locator("#find").evaluate((el) => getComputedStyle(el).direction)).toBe("ltr");
});

test("an app's text area follows each line's direction", async ({ page }) => {
  const notes: MockNote[] = [{ id: "11111111-1111-4111-8111-111111111111", body: "שלום\nHello", pinned: false, updated: 1_764_000_000 }];
  await mountApp(page, "notes", { notes });
  await page.getByRole("button", { name: /^שלום/ }).click();
  const note = page.getByRole("textbox", { name: "Note" });
  await expect(note).toHaveValue(/^שלום/);
  expect(await note.evaluate((el) => getComputedStyle(el).unicodeBidi)).toBe("plaintext");
});
