// Menu bar: a mark for a question the home asks while windows cover it.
// Pressing it, by pointer or keyboard, opens the question (#410).
import { expect, test, type Page } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import { calls, clearCalls, emit, mount } from "./harness";

const BAR: Event = {
  event: "menu_bar",
  data: {
    front_app: "Firefox",
    front_detail: "firefox_firefox · Plutos OS",
    clock: "Fri 27 Nov  10:42",
    wifi: { ssid: "Home", strength: 74 },
    network: "wifi",
    battery: { percent: 82, charging: false },
    looking: false,
  },
};

const waiting = (n: number): Event => ({ event: "home_questions", data: { waiting: n } });
const mark = (page: Page) => page.locator('[data-part="question"]');
const opened = async (page: Page) =>
  (await calls(page)).filter((c) => c.call === "shell_open" && (c.args as { target: string }).target === "question");

test("a covered question shows a mark that opens it", async ({ page }) => {
  await mount(page, "menubar", [BAR]);
  await expect(mark(page)).toHaveCount(0);
  await emit(page, waiting(1));
  const button = page.getByRole("button", { name: "Show the question waiting for your OK" });
  await expect(button).toBeVisible();
  await expect(button).toHaveText("Needs your OK");
  await clearCalls(page);
  await button.click();
  await expect.poll(() => opened(page)).toHaveLength(1);
});

test("the mark says how many wait, and goes when none does", async ({ page }) => {
  await mount(page, "menubar", [BAR, waiting(3)]);
  const button = page.getByRole("button", { name: "Show the 3 questions waiting for your OK" });
  await expect(button).toHaveText("3 need your OK");
  await emit(page, waiting(0));
  await expect(mark(page)).toHaveCount(0);
});

test("the mark is reached and pressed from the keyboard", async ({ page }) => {
  await mount(page, "menubar", [BAR, waiting(1)]);
  const button = page.getByRole("button", { name: "Show the question waiting for your OK" });
  await button.focus();
  await expect(button).toBeFocused();
  await clearCalls(page);
  await page.keyboard.press("Enter");
  await expect.poll(() => opened(page)).toHaveLength(1);
});
