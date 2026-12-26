// Camera: closing the window with scanned pages not yet saved asks first
// (issue 484). The host holds the pages; when the window's close button is
// pressed it asks the page (the `close_requested` event, with how many pages)
// and keeps the window open. "Keep scanning" is the safe answer and has the
// focus; "Throw away and close" lets the pages go and then closes.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { appCalls, emitApp, mountApp, setReply } from "./harness";

const REPLIES = {
  camera_start: null,
  camera_mode: { saved: null },
  camera_scan_discard: null,
  app_request_close: null,
};

async function open(page: Page) {
  await mountApp(page, "camera", { replies: REPLIES });
  await expect(page.getByRole("button", { name: "Take photo" })).toBeEnabled();
}

/** The calls after app_ready and camera_start that let pages go or close the window. */
const answers = async (page: Page) =>
  (await appCalls(page)).map((c) => c.call).filter((c) => c === "camera_scan_discard" || c === "app_request_close");

test("closing with 3 scanned pages asks, with Keep scanning focused", async ({ page }) => {
  await open(page);
  await emitApp(page, { event: "close_requested", data: { pages: 3 } });
  const ask = page.getByRole("alertdialog", { name: "Throw away 3 scanned pages?" });
  await expect(ask).toBeVisible();
  await expect(ask.getByRole("button", { name: "Keep scanning" })).toBeFocused();
  await expect(ask.getByRole("button", { name: "Throw away and close" })).toBeVisible();
  expect(await answers(page)).toEqual([]);
});

test("Throw away and close lets the pages go, then closes the window", async ({ page }) => {
  await open(page);
  await emitApp(page, { event: "close_requested", data: { pages: 3 } });
  await page.getByRole("button", { name: "Throw away and close" }).click();
  await expect.poll(() => answers(page)).toEqual(["camera_scan_discard", "app_request_close"]);
});

test("Keep scanning, or Esc, keeps the window and the pages", async ({ page }) => {
  await open(page);
  await emitApp(page, { event: "close_requested", data: { pages: 2 } });
  await page.getByRole("button", { name: "Keep scanning" }).click();
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  await emitApp(page, { event: "close_requested", data: { pages: 2 } });
  await expect(page.getByRole("alertdialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  await page.waitForTimeout(200);
  expect(await answers(page)).toEqual([]);
});

test("one page is said as one page", async ({ page }) => {
  await open(page);
  await emitApp(page, { event: "close_requested", data: { pages: 1 } });
  await expect(page.getByRole("alertdialog", { name: "Throw away 1 scanned page?" })).toBeVisible();
});

test("Tab stays on the question's two buttons", async ({ page }) => {
  await open(page);
  await emitApp(page, { event: "close_requested", data: { pages: 3 } });
  const keep = page.getByRole("button", { name: "Keep scanning" });
  const away = page.getByRole("button", { name: "Throw away and close" });
  await expect(keep).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(away).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(keep).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(away).toBeFocused();
});

test("if the pages can't be let go, the window stays and says why", async ({ page }) => {
  await open(page);
  await setReply(page, "camera_scan_discard", { err: "The camera has stopped answering." });
  await emitApp(page, { event: "close_requested", data: { pages: 3 } });
  await page.getByRole("button", { name: "Throw away and close" }).click();
  await expect(page.getByRole("status")).toContainText("The camera has stopped answering.");
  expect(await answers(page)).toEqual(["camera_scan_discard"]);
});

test("the question has no serious accessibility problems", async ({ page }) => {
  await open(page);
  await emitApp(page, { event: "close_requested", data: { pages: 3 } });
  await expect(page.getByRole("alertdialog")).toBeVisible();
  const r = await new AxeBuilder({ page }).analyze();
  const serious = r.violations.filter((v) => v.impact === "serious" || v.impact === "critical").map((v) => v.id);
  expect(serious).toEqual([]);
});
