import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import type { GreeterState } from "../src/gen/GreeterState";
import type { UserTile } from "../src/gen/UserTile";
import { calls, clearCalls, emit, mount } from "./harness";

const FORGOT = [
  "Ask someone who has an administrator account on this computer to set a new password for you in Settings.",
  "If no one else can, restart, choose Plutos recovery from the start-up menu, open a terminal there, and type passwd followed by your user name.",
];

const tile = (uid: number, display: string, signed_in = false): UserTile => ({ uid, display, avatar: null, signed_in });
const MANY = [tile(1000, "Asha", true), tile(1001, "Ravi"), tile(1002, "Meena")];

function state(over: Partial<GreeterState> = {}): Event {
  return {
    event: "greeter",
    data: {
      users: MANY,
      selected: null,
      auth: { kind: "idle" },
      notice: null,
      wifi: null,
      battery: null,
      access: { screen_reader: false, bigger_text: false, high_contrast: false },
      forgot_steps: null,
      layout: null,
      layout_count: 0,
      ...over,
    },
  };
}

async function open(page: Page, ...events: Event[]) {
  // A fixed clock keeps the goldens the same every day.
  await page.clock.setFixedTime(new Date("2026-11-27T10:42:00"));
  // The window behind the page is plain (CSS in desktop/greeter/src/main.rs).
  await mount(page, "greeter", events, { ground: "#0E1116" });
}

const options = (page: Page) => page.getByRole("option");
const selects = async (page: Page) => (await calls(page)).filter((c) => c.call === "greeter_select");

test("tiles are a keyboard listbox", async ({ page }) => {
  await open(page, state());
  await expect(page.getByRole("listbox", { name: "People" })).toBeVisible();
  await expect(options(page)).toHaveCount(3);
  await expect(options(page).first()).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(options(page).nth(1)).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  await expect(options(page).nth(0)).toBeFocused(); // wraps
  await page.keyboard.press("ArrowLeft");
  await expect(options(page).nth(2)).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await clearCalls(page);
  await page.keyboard.press("Enter");
  expect(await selects(page)).toEqual([{ call: "greeter_select", args: { uid: 1001 } }]);

  // With someone picked, Escape goes back; with one person it has nowhere to go.
  await emit(page, state({ selected: 1001 }));
  await clearCalls(page);
  await page.keyboard.press("Escape");
  expect((await calls(page)).filter((c) => c.call === "greeter_back")).toHaveLength(1);
  await emit(page, state({ users: [tile(1000, "Asha")], selected: 1000 }));
  await clearCalls(page);
  await page.keyboard.press("Escape");
  expect((await calls(page)).filter((c) => c.call === "greeter_back")).toHaveLength(0);
  await expect(page.locator('[data-part="back"]')).toHaveCount(0);
});

test("signed in dot has a label", async ({ page }) => {
  await open(page, state());
  const dots = page.locator('[data-part="signed-in-dot"]');
  await expect(dots).toHaveCount(1);
  await expect(dots).toHaveAttribute("aria-label", "Signed in");
  await expect(page.getByRole("option", { name: /Asha.*Signed in/ })).toHaveCount(1);
  await expect(page.getByRole("option", { name: /Ravi/ })).not.toContainText("Signed in");
});

test("forgot steps are plain text and have no action button", async ({ page }) => {
  await open(page, state({ selected: 1000 }));
  await clearCalls(page);
  await page.getByRole("button", { name: "Forgot your password?" }).click();
  expect((await calls(page)).filter((c) => c.call === "greeter_forgot")).toEqual([
    { call: "greeter_forgot", args: { open: true } },
  ]);
  await emit(page, state({ selected: 1000, forgot_steps: FORGOT }));
  const steps = page.locator('[data-part="forgot-steps"]');
  await expect(steps.locator("li")).toHaveText(FORGOT);
  expect(await steps.locator("button, a, input, [role=button]").count()).toBe(0);
  await expect(page.getByRole("button", { name: /reset|change password/i })).toHaveCount(0);
});

test("crash notice is a live region", async ({ page }) => {
  await open(page, state());
  const live = page.locator('[data-part="notice"]');
  await expect(live).toHaveAttribute("aria-live", "polite");
  await expect(live).toHaveText("");
  await emit(page, state({ notice: "Plutos closed unexpectedly last time. Your files are safe." }));
  await expect(live).toHaveText("Plutos closed unexpectedly last time. Your files are safe.");
  await emit(page, state({ notice: "Someone else is signed in. Shut down anyway from their session first." }));
  await expect(live).toContainText("Someone else is signed in.");
  await emit(page, state());
  await expect(live).toHaveText("");
});

test("access menu toggles call greeter access", async ({ page }) => {
  await open(page, state());
  const button = page.getByRole("button", { name: "Accessibility" });
  await expect(button).toHaveAttribute("aria-expanded", "false");
  await button.click();
  await expect(button).toHaveAttribute("aria-expanded", "true");
  const menu = page.getByRole("menu", { name: "Accessibility" });
  await expect(menu).toBeVisible();
  await clearCalls(page);
  await menu.getByRole("menuitemcheckbox", { name: "Screen reader" }).click();
  await menu.getByRole("menuitemcheckbox", { name: "Bigger text" }).click();
  await emit(page, state({ access: { screen_reader: false, bigger_text: true, high_contrast: false } }));
  await menu.getByRole("menuitemcheckbox", { name: "Bigger text" }).click();
  await menu.getByRole("menuitemcheckbox", { name: "High contrast" }).click();
  expect((await calls(page)).filter((c) => c.call === "greeter_access")).toEqual([
    { call: "greeter_access", args: { setting: "screen_reader", on: true } },
    { call: "greeter_access", args: { setting: "bigger_text", on: true } },
    { call: "greeter_access", args: { setting: "bigger_text", on: false } },
    { call: "greeter_access", args: { setting: "high_contrast", on: true } },
  ]);
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(button).toBeFocused();
});

test("layout hint only with two layouts", async ({ page }) => {
  await open(page, state({ layout: "us", layout_count: 1 }));
  await page.getByRole("button", { name: "Accessibility" }).click();
  await expect(page.locator('[data-part="layout"]')).toHaveText("Keyboard layout: us");
  await expect(page.locator('[data-part="layout-hint"]')).toHaveCount(0);
  await emit(page, state({ layout: "us", layout_count: 2 }));
  await expect(page.locator('[data-part="layout-hint"]')).toHaveText("Alt+Shift changes the keyboard layout");
  await emit(page, state({ layout: null, layout_count: 0 }));
  await expect(page.locator('[data-part="layout"]')).toHaveCount(0);
  await expect(page.locator('[data-part="layout-hint"]')).toHaveCount(0);
});

test("long and Tamil names truncate without overflow", async ({ page }) => {
  const long = "Wolfeschlegelsteinhausenbergerdorff ".repeat(4).trim();
  const tamil = "அருணாசலம் கலிமுத்து ".repeat(6).trim();
  await open(page, state({ users: [tile(1000, long, true), tile(1001, tamil), tile(1002, "Meena")] }));
  const fits = await page.evaluate(() => {
    const vw = document.documentElement.clientWidth;
    return {
      pageWide: document.documentElement.scrollWidth > vw,
      tiles: [...document.querySelectorAll('[role="option"]')].map((t) => {
        const r = t.getBoundingClientRect();
        const n = t.querySelector('[data-part="name"]') as HTMLElement;
        return { inside: r.left >= 0 && r.right <= vw, nameInside: n.scrollWidth >= n.clientWidth && n.getBoundingClientRect().right <= r.right + 1 };
      }),
    };
  });
  expect(fits.pageWide).toBe(false);
  for (const t of fits.tiles) {
    expect(t.inside).toBe(true);
    expect(t.nameInside).toBe(true);
  }
  await emit(page, state({ users: [tile(1000, tamil)], selected: 1000 }));
  expect(await page.evaluate(() => document.documentElement.scrollWidth > document.documentElement.clientWidth)).toBe(false);
});

test("the password slot sits under the picked tile and the page has no password input", async ({ page }) => {
  await open(page, state({ selected: 1001 }));
  await expect.poll(async () => (await calls(page)).some((c) => c.call === "surface_set_native_slot")).toBe(true);
  const box = await page.locator('[data-part="password-slot"]').boundingBox();
  const picked = await page.getByRole("option", { selected: true }).boundingBox();
  expect(box!.y).toBeGreaterThanOrEqual(picked!.y + picked!.height);
  expect(await page.locator("input[type=password]").count()).toBe(0);
});

test("power and the clock", async ({ page }) => {
  await open(page, state());
  await expect(page.locator('[data-part="time"]')).toHaveText("10:42");
  await expect(page.locator('[data-part="date"]')).toHaveText("Friday 27 November");
  await clearCalls(page);
  await page.getByRole("button", { name: "Sleep" }).click();
  await page.getByRole("button", { name: "Restart" }).click();
  await page.getByRole("button", { name: "Shut down" }).click();
  expect((await calls(page)).filter((c) => c.call === "greeter_power").map((c) => (c as { args: unknown }).args)).toEqual([
    { action: "sleep" },
    { action: "restart" },
    { action: "shut_down" },
  ]);
});

test("greeter many golden", async ({ page }) => {
  await open(page, state({ wifi: { ssid: "Home", strength: 80 }, battery: { percent: 80, charging: false } }));
  await expect(page).toHaveScreenshot("greeter-many.png");
});

test("greeter single golden", async ({ page }) => {
  await open(page, state({ users: [tile(1000, "Asha", true)], selected: 1000 }));
  await expect(page).toHaveScreenshot("greeter-single.png");
});

test("greeter wrong golden", async ({ page }) => {
  await open(page, state({ users: [tile(1000, "Asha")], selected: 1000, auth: { kind: "wrong", attempts: 1 } }));
  await expect(page).toHaveScreenshot("greeter-wrong.png");
});

test("axe finds no serious or critical violations", async ({ page }) => {
  await open(page, state({ selected: 1001, auth: { kind: "wrong", attempts: 1 }, notice: "A notice.", forgot_steps: FORGOT }));
  await page.getByRole("button", { name: "Accessibility" }).click();
  const result = await new AxeBuilder({ page }).analyze();
  const bad = result.violations.filter((v) => v.impact === "serious" || v.impact === "critical");
  expect(bad.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`)).toEqual([]);
});
