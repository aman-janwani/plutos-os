// Photos as a white window (board PvPhotos): a month over the photos, with no
// bar on top; by month or by place, and the note about edits, beside them.
import { expect, test } from "@playwright/test";
import { appCalls, setReply } from "./harness";
import { drawn, openPhotos, PHOTOS } from "./photos-view";

import { drawn, openPhotos } from "./photos-view";

test.beforeEach(async ({ page }) => {
  await openPhotos(page);
});

test("the month over the photos follows what is in view", async ({ page }) => {
  const heading = page.getByRole("heading", { level: 2 });
  await expect(heading).toHaveText("December 2026");
  const grid = page.getByRole("region", { name: "Photos" });
  await grid.evaluate((el) => el.scrollTo(0, el.scrollHeight));
  await expect(heading).toHaveText("November 2026");
  await grid.evaluate((el) => el.scrollTo(0, 0));
  await expect(heading).toHaveText("December 2026");
});

test("a group's name is the heading, and both ways of grouping are there", async ({ page }) => {
  const heading = page.getByRole("heading", { level: 2 });
  const groups = page.getByRole("navigation", { name: "Groups" });
  await groups.getByRole("button", { name: /^November 2026/ }).click();
  await expect(heading).toHaveText("November 2026");
  const by = page.getByRole("radiogroup", { name: "Group photos by" });
  await expect(by.getByRole("radio", { name: "By month" })).toBeChecked();
  await by.getByRole("radio", { name: "By place" }).click();
  await expect(by.getByRole("radio", { name: "By place" })).toBeChecked();
  await expect(heading).toHaveText("All photos");
  expect((await appCalls(page)).filter((c) => c.call === "photos_groups").at(-1)).toEqual({ call: "photos_groups", args: { by: "place" } });
  await expect(page.getByText("Edits happen on this device")).toBeVisible();
});

test("the arrow keys move by the columns the window has", async ({ page }) => {
  await page.getByRole("button", { name: "Photo 1.jpg" }).focus();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("button", { name: "Photo 2.jpg" })).toBeFocused();
  // Four in a row at this size: one down from the second is the sixth.
  await page.keyboard.press("ArrowDown");
  await expect(page.getByRole("button", { name: "Photo 6.jpg" })).toBeFocused();
});

test("golden photos", async ({ page }) => {
  await drawn(page);
  await page.mouse.move(0, 0);
  await expect(page).toHaveScreenshot("photos.png");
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
