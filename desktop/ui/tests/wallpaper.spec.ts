// The wallpaper picker (Task 27, design 9.2.1): a panel opened by the
// desktop's Wallpaper icon, listing the four bundled wallpapers for each
// screen plugged in. A choice for one screen names it; with one screen,
// the choice is for every screen. Esc or a click outside closes it.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { Call } from "../src/gen/Call";
import type { WallpaperScreen } from "../src/gen/WallpaperScreen";
import { calls, clearCalls, emit, mount } from "./harness";

const CHOICES = ["sunrise", "dawn", "night", "monsoon"];

/** The host's `wallpaper` event; `opened` when the picker has just opened. */
function wallpaper(screens: WallpaperScreen[], opened = true) {
  return { event: "wallpaper", data: { opened, choices: CHOICES, screens } } as const;
}

const TWO: WallpaperScreen[] = [
  { output: "HEADLESS-1", label: "laptop screen", current: "dawn" },
  { output: "HEADLESS-2", label: "DELL U2720Q", current: "sunrise" },
];
const ONE: WallpaperScreen[] = [{ output: "HEADLESS-1", label: "HEADLESS-1", current: "sunrise" }];

async function made(page: Page, name: Call["call"]) {
  return (await calls(page)).filter((c) => c.call === name);
}

async function serious(page: Page) {
  const r = await new AxeBuilder({ page }).analyze();
  return r.violations
    .filter((v) => v.impact === "serious" || v.impact === "critical")
    .map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
}

const group = (page: Page, name: string) => page.getByRole("group", { name });

test("picker sets wallpaper for one screen", async ({ page }) => {
  await mount(page, "wallpaper", [wallpaper(TWO)]);
  const panel = page.getByRole("dialog", { name: "Wallpaper" });
  await expect(panel).toBeVisible();
  const monitor = group(page, "DELL U2720Q");
  const laptop = group(page, "laptop screen");
  for (const name of ["Sunrise", "Dawn", "Night", "Monsoon"]) {
    await expect(monitor.getByRole("button", { name })).toBeVisible();
    await expect(laptop.getByRole("button", { name })).toBeVisible();
  }
  await expect(monitor.getByRole("button", { name: "Sunrise" })).toHaveAttribute("aria-pressed", "true");
  await expect(laptop.getByRole("button", { name: "Dawn" })).toHaveAttribute("aria-pressed", "true");
  await clearCalls(page);
  await monitor.getByRole("button", { name: "Night" }).click();
  expect(await made(page, "wallpaper_set")).toEqual([
    { call: "wallpaper_set", args: { name: "night", output: "HEADLESS-2" } },
  ]);
  await expect(monitor.getByRole("button", { name: "Night" })).toHaveAttribute("aria-pressed", "true");
  await expect(monitor.getByRole("button", { name: "Sunrise" })).toHaveAttribute("aria-pressed", "false");
  // The other screen keeps its own.
  await expect(laptop.getByRole("button", { name: "Dawn" })).toHaveAttribute("aria-pressed", "true");
  // The host's next word stands.
  await emit(page, wallpaper([TWO[0]!, { ...TWO[1]!, current: "night" }], false));
  await expect(monitor.getByRole("button", { name: "Night" })).toHaveAttribute("aria-pressed", "true");
});

test("with one screen, a choice is for every screen", async ({ page }) => {
  await mount(page, "wallpaper", [wallpaper(ONE)]);
  const only = group(page, "Wallpaper for every screen");
  await expect(only.getByRole("button", { name: "Sunrise" })).toHaveAttribute("aria-pressed", "true");
  await clearCalls(page);
  // From the keyboard: the first choice has the keyboard when it opens.
  await expect(only.getByRole("button", { name: "Sunrise" })).toBeFocused();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  await expect(only.getByRole("button", { name: "Night" })).toBeFocused();
  await page.keyboard.press("Enter");
  expect(await made(page, "wallpaper_set")).toEqual([
    { call: "wallpaper_set", args: { name: "night", output: null } },
  ]);
});

test("choosing the one already shown sends nothing", async ({ page }) => {
  await mount(page, "wallpaper", [wallpaper(TWO)]);
  await clearCalls(page);
  await group(page, "laptop screen").getByRole("button", { name: "Dawn" }).click();
  expect(await made(page, "wallpaper_set")).toEqual([]);
});

test("a refused choice goes back and says why", async ({ page }) => {
  await mount(page, "wallpaper", [wallpaper(TWO)], {
    replies: { wallpaper_set: { err: "That screen isn't connected any more." } },
  });
  const monitor = group(page, "DELL U2720Q");
  await monitor.getByRole("button", { name: "Monsoon" }).click();
  await expect(page.getByRole("status")).toHaveText("That screen isn't connected any more.");
  await expect(monitor.getByRole("button", { name: "Sunrise" })).toHaveAttribute("aria-pressed", "true");
  await expect(monitor.getByRole("button", { name: "Monsoon" })).toHaveAttribute("aria-pressed", "false");
});

test("a screen's name is text, never markup", async ({ page }) => {
  await mount(page, "wallpaper", [
    wallpaper([
      TWO[0]!,
      { output: "HDMI-A-1", label: '<img src="http://example.com/x.png"><b>Bold</b>', current: "night" },
    ]),
  ]);
  await expect(page.getByText('<img src="http://example.com/x.png"><b>Bold</b>')).toBeVisible();
  expect(await page.locator("b").count()).toBe(0);
  expect(await page.locator('img[src^="http"]').count()).toBe(0);
});

test("Esc or a click outside closes it", async ({ page }) => {
  await mount(page, "wallpaper", [wallpaper(TWO)]);
  await clearCalls(page);
  await page.keyboard.press("Escape");
  expect(await made(page, "surface_close")).toHaveLength(1);
  await clearCalls(page);
  await page.mouse.click(40, 860);
  expect(await made(page, "surface_close")).toHaveLength(1);
  // A click inside the panel doesn't.
  await clearCalls(page);
  await page.getByRole("heading", { name: "Wallpaper" }).click();
  expect(await made(page, "surface_close")).toHaveLength(0);
});

test("golden: wallpaper picker, two screens", async ({ page }) => {
  await mount(page, "wallpaper", [wallpaper(TWO)]);
  await expect(group(page, "DELL U2720Q").getByRole("button", { name: "Sunrise" })).toBeVisible();
  // Every thumbnail has loaded.
  await expect
    .poll(() =>
      page.evaluate(() => Array.from(document.images).every((i) => i.complete && i.naturalWidth > 0)),
    )
    .toBe(true);
  await page.mouse.move(0, 0);
  await expect(page).toHaveScreenshot("wallpaper-picker.png");
});

test("axe: the wallpaper picker", async ({ page }) => {
  await mount(page, "wallpaper", [wallpaper(TWO)]);
  await expect(page.getByRole("dialog", { name: "Wallpaper" })).toBeVisible();
  expect(await serious(page)).toEqual([]);
  await mount(page, "wallpaper", [wallpaper(ONE)]);
  await expect(group(page, "Wallpaper for every screen")).toBeVisible();
  expect(await serious(page)).toEqual([]);
});

// A closed picker is kept a while and shown again as it was: each time it
// opens, the keyboard starts on the first screen's wallpaper again, not
// where it was left; a change while it is open moves nothing.
test("the keyboard starts at the first screen each time the picker opens", async ({ page }) => {
  await mount(page, "wallpaper", [wallpaper(TWO)]);
  const laptop = group(page, "laptop screen");
  const monitor = group(page, "DELL U2720Q");
  await expect(laptop.getByRole("button", { name: "Dawn" })).toBeFocused();
  await monitor.getByRole("button", { name: "Monsoon" }).focus();
  await emit(page, wallpaper(TWO, false));
  await expect(monitor.getByRole("button", { name: "Monsoon" })).toBeFocused();
  // Closed and opened again.
  await emit(page, wallpaper(TWO, true));
  await expect(laptop.getByRole("button", { name: "Dawn" })).toBeFocused();
});

test("a thumbnail's name is encoded into its path", async ({ page }) => {
  await mount(page, "wallpaper", [
    { event: "wallpaper", data: { opened: true, choices: ["sunrise", "../x?y#z"], screens: ONE } } as const,
  ]);
  const srcs = await page.locator("img.thumb").evaluateAll((imgs) => imgs.map((i) => i.getAttribute("src")));
  expect(srcs).toEqual(["thumbs/sunrise.jpg", "thumbs/..%2Fx%3Fy%23z.jpg"]);
});
