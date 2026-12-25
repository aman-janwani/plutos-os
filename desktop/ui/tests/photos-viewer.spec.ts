// The Photos viewer: what a screen reader hears after a move (#319), the
// editor staying on its photo after Save a copy (#485), and every edge of a
// zoomed photo in reach (#318).
import { expect, test } from "@playwright/test";
import { appCalls, setReply } from "./harness";
import { openPhotos, PHOTOS } from "./photos-view";

test.beforeEach(async ({ page }) => {
  await openPhotos(page);
});

test("the viewer says which photo is showing after a move, once", async ({ page }) => {
  await page.getByRole("button", { name: "Photo 1.jpg" }).click();
  const said = page.locator('.ph-viewer [aria-live="polite"]');
  await expect(said).toHaveCount(1);
  await expect(said).toHaveText("");
  await page.keyboard.press("ArrowRight");
  await expect(said).toHaveText("Photo 2.jpg, 2 of 60");
  await page.keyboard.press("ArrowRight");
  await expect(said).toHaveText("Photo 3.jpg, 3 of 60");
  await page.keyboard.press("ArrowLeft");
  await expect(said).toHaveText("Photo 2.jpg, 2 of 60");
});

test("after Save a copy, the editor stays on the photo it has, though the copy comes before it", async ({ page }) => {
  await setReply(page, "photos_open", { id: 1, name: "Photo 1.jpg", w: 1600, h: 1100, taken: null, place: null, size: 1_200_000, view: "/wallpaper/thumbs/dawn.jpg" });
  await setReply(page, "photos_edit_preview", { preview: "/wallpaper/thumbs/dawn.jpg" });
  await setReply(page, "photos_edit_save", { name: "Photo 1 (edited).jpg" });
  await page.getByRole("button", { name: "Photo 1.jpg" }).click();
  await page.getByRole("button", { name: "Rotate", exact: true }).click();
  // The host lists the copy first, as it sorts newest first.
  const copy = { ...PHOTOS[0]!, id: 61, name: "Photo 1 (edited).jpg" };
  await setReply(page, "photos_list", { items: [copy, ...PHOTOS], total: 61, scan: { running: false, done: 0, total: 0, cancelled: false } });
  await page.getByRole("button", { name: "Save a copy" }).click();
  await expect(page.getByText("Saved as Photo 1 (edited).jpg. The original is untouched.")).toBeVisible();
  // The look through the folder ends and the list is asked for again.
  await expect.poll(async () => (await appCalls(page)).filter((c) => c.call === "photos_list").length, { timeout: 5000 }).toBeGreaterThan(2);
  await page.waitForTimeout(500);
  const opened = async () => (await appCalls(page)).filter((c) => c.call === "photos_open").map((c) => (c.args as { id: number }).id);
  expect(await opened()).not.toContain(61);
  await expect(page.getByText("Saved as Photo 1 (edited).jpg. The original is untouched.")).toBeVisible();
  await page.getByRole("button", { name: "Back to photo" }).click();
  await expect(page.locator(".ph-count")).toHaveText("2 of 61");
  expect(await opened()).not.toContain(61);
});

test("a zoomed photo can be scrolled to all four edges, and zooming in keeps the middle", async ({ page }) => {
  await setReply(page, "photos_open", { id: 1, name: "Photo 1.jpg", w: 3840, h: 2160, taken: null, place: null, size: 1_200_000, view: "/__harness/wallpaper.jpg" });
  await page.getByRole("button", { name: "Photo 1.jpg" }).click();
  const photo = page.getByRole("img", { name: "Photo 1.jpg" });
  await photo.evaluate((i: HTMLImageElement) => i.decode());
  const frame = page.locator(".ph-frame");
  const rect = (sel: string) => page.locator(sel).evaluate((el) => el.getBoundingClientRect().toJSON() as DOMRect);
  for (const steps of [1, 2, 3, 4]) {
    await page.keyboard.press("0");
    for (let i = 0; i < steps; i++) await page.keyboard.press("+");
    // The middle of the photo is in the middle of the view.
    await expect.poll(async () => {
      const [f, p] = [await rect(".ph-frame"), await rect(".ph-view")];
      return Math.round(Math.abs(f.x + f.width / 2 - (p.x + p.width / 2)) + Math.abs(f.y + f.height / 2 - (p.y + p.height / 2)));
    }).toBeLessThanOrEqual(2);
    await frame.evaluate((el) => el.scrollTo(0, 0));
    let [f, p] = [await rect(".ph-frame"), await rect(".ph-view")];
    expect(p.width).toBeGreaterThan(f.width);
    expect(p.x).toBeGreaterThanOrEqual(f.x - 0.5);
    expect(p.y).toBeGreaterThanOrEqual(f.y - 0.5);
    await frame.evaluate((el) => el.scrollTo(el.scrollWidth, el.scrollHeight));
    [f, p] = [await rect(".ph-frame"), await rect(".ph-view")];
    expect(p.x + p.width).toBeLessThanOrEqual(f.x + f.width + 0.5);
    expect(p.y + p.height).toBeLessThanOrEqual(f.y + f.height + 0.5);
  }
});
