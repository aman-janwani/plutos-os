import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { AppState } from "../../src/state/app";

type Hook = {
  set(p: Partial<AppState>): void;
  calls: unknown[][];
  desktop(): string;
  reset(): void;
};
declare global {
  interface Window {
    __plutos: Hook;
  }
}

const NOW = new Date("2026-12-14T10:00:00Z");

async function open(page: Page, state: Partial<AppState> = {}) {
  await page.clock.setFixedTime(NOW);
  const errors: string[] = [];
  page.on("console", (m) => m.type() === "error" && errors.push(m.text()));
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.goto("/test.html");
  await page.evaluate((s) => window.__plutos.set(s), state);
  await page.evaluate(() => document.fonts.ready);
  return errors;
}

const t0 = NOW.getTime();
const steps = [
  { n: 1, text: "Opening your calendar", done: true },
  { n: 2, text: "Reading this week's lessons", done: true },
  { n: 3, text: "Laying out the timetable", done: false },
];

const states: Record<string, Partial<AppState>> = {
  welcome: { boot: { name: "welcome" } },
  "welcome-bad-link": { boot: { name: "welcome", problem: "unreadable" } },
  invite: { boot: { name: "invite" } },
  "invite-replaces": { boot: { name: "invite", replaces: "Dell XPS" } },
  "pairing-connecting": { boot: { name: "pairing", stage: "connecting" } },
  "pairing-code": { boot: { name: "pairing", stage: "code", code: "4821", computer: "Dell XPS" } },
  "pair-failed": { boot: { name: "pair-failed", reason: "The computer didn't answer. The QR may have expired (it lasts 5 minutes) or already been used. Make a new one in Plutos settings.", again: false } },
  removed: { conn: "removed" },
  "tasks-empty": {},
  "tasks-working": {
    tasks: [{ id: "t1", text: "Make my timetable for next week", at: t0, mode: "do", status: "working", steps }],
  },
  "tasks-finished": {
    tasks: [
      { id: "t1", text: "Make my timetable", at: t0, mode: "ask", status: "done", steps: steps.map((s) => ({ ...s, done: true })), result: "Your timetable is saved in Documents as timetable.pdf." },
      { id: "t2", text: "Delete my old downloads", at: t0, mode: "ask", status: "failed", steps: [], result: "I can't reach the Downloads folder right now." },
    ],
  },
  "tasks-view-only": { level: "view_only" },
  "questions-empty": { tab: "questions" },
  "questions-two": {
    tab: "questions",
    questions: [
      { id: "q1", summary: "Delete 5 files?", details: ["old-installer.iso", "notes (copy).txt", "…and 3 more"], approveLabel: "Delete 5 files", where: "device", deadline: t0 + 8 * 60_000 },
      { id: "q2", summary: "Send your timetable to Priya?", details: [], approveLabel: "Send", where: "cloud", deadline: t0 + 90_000 },
    ],
  },
  "screen-empty": { tab: "screen" },
  "screen-error": { tab: "screen", shot: { status: "error", message: "Screen access is off on your computer. Turn it on in Plutos settings." } },
  "banner-offline": { online: false },
  "banner-reconnecting": { conn: "offline" },
  "banner-unreachable": { conn: "unreachable" },
};

for (const [name, state] of Object.entries(states)) {
  test(`golden: ${name}`, async ({ page }) => {
    const errors = await open(page, state);
    await expect(page).toHaveScreenshot(`${name}.png`);
    expect(errors).toEqual([]);
  });
}

test("golden: screen with a picture", async ({ page }) => {
  await open(page, { tab: "screen" });
  await page.evaluate(() => window.__plutos.set({ shot: { status: "ready", url: window.__plutos.desktop(), at: Date.now() - 12_000, width: 720, height: 405 } }));
  await expect(page.locator(".frame img")).toBeVisible();
  await expect(page).toHaveScreenshot("screen-ready.png");
});

test("tasks: typing a task and sending it asks, and the switch makes it a screen task", async ({ page }) => {
  await open(page);
  await page.getByRole("button", { name: "Make my timetable" }).click();
  await expect(page.getByRole("textbox", { name: "Task" })).toHaveValue("Make my timetable");
  await page.getByRole("button", { name: "Send task" }).click();
  await page.getByRole("textbox", { name: "Task" }).fill("Open the settings page");
  await page.getByRole("switch", { name: "Use the screen" }).click();
  await page.getByRole("button", { name: "Send task" }).click();
  const calls = await page.evaluate(() => window.__plutos.calls);
  expect(calls).toEqual([
    ["sendTask", "Make my timetable", "ask"],
    ["sendTask", "Open the settings page", "do"],
  ]);
});

test("tasks: cannot send while not connected or when view-only", async ({ page }) => {
  await open(page, { conn: "offline" });
  await page.getByRole("textbox", { name: "Task" }).fill("hello");
  await expect(page.getByRole("button", { name: "Send task" })).toBeDisabled();
  await page.evaluate(() => window.__plutos.set({ conn: "live", level: "view_only" }));
  await expect(page.getByRole("textbox", { name: "Task" })).toHaveCount(0);
  await expect(page.getByText("This phone can look but not send tasks")).toBeVisible();
});

test("tasks: a working task can be stopped", async ({ page }) => {
  await open(page, states["tasks-working"]);
  await page.getByRole("button", { name: "Stop" }).click();
  expect((await page.evaluate(() => window.__plutos.calls))[0]).toEqual(["stopTask"]);
});

test("questions: approve and decline answer the right question", async ({ page }) => {
  await open(page, states["questions-two"]);
  const first = page.getByRole("article", { name: "Delete 5 files?" });
  await first.getByRole("button", { name: "Decline" }).click();
  await page.getByRole("article", { name: "Send your timetable to Priya?" }).getByRole("button", { name: "Send" }).click();
  expect(await page.evaluate(() => window.__plutos.calls)).toEqual([
    ["answer", "q1", false],
    ["answer", "q2", true],
  ]);
});

test("questions: the tab shows how many are waiting and view-only cannot answer", async ({ page }) => {
  await open(page, { ...states["questions-two"], tab: "tasks" });
  await expect(page.getByLabel("2 waiting")).toBeVisible();
  await page.getByRole("button", { name: /Questions/ }).click();
  await expect(page.getByRole("heading", { name: "Delete 5 files?" })).toBeVisible();
  await page.evaluate(() => window.__plutos.set({ level: "view_only" }));
  await expect(page.getByRole("button", { name: "Decline" })).toHaveCount(0);
});

test("screen: refresh asks for a picture", async ({ page }) => {
  await open(page, { tab: "screen" });
  await page.getByRole("button", { name: "Take a picture" }).click();
  expect((await page.evaluate(() => window.__plutos.calls))[0]).toEqual(["refreshScreen"]);
});

test("removed: Pair again forgets this computer", async ({ page }) => {
  await open(page, { conn: "removed" });
  await expect(page.getByRole("heading", { name: "This phone was removed" })).toBeVisible();
  await page.getByRole("button", { name: "Pair again" }).click();
  expect((await page.evaluate(() => window.__plutos.calls))[0]).toEqual(["forget"]);
});

test("pairing: the code is shown as four digits, and the name can be changed", async ({ page }) => {
  await open(page, states["pairing-code"]);
  await expect(page.getByRole("img", { name: "Code 4 8 2 1" })).toBeVisible();
  await page.evaluate(() => window.__plutos.set({ boot: { name: "invite" } }));
  await page.getByLabel("Name this phone").fill("Aman's phone");
  await page.getByRole("button", { name: "Pair this phone" }).click();
  const calls = await page.evaluate(() => window.__plutos.calls);
  expect(calls).toContainEqual(["setPhoneName", "Aman's phone"]);
  expect(calls.at(-1)).toEqual(["startPairing"]);
});

test.describe("accessibility (axe)", () => {
  for (const name of ["welcome", "invite", "pairing-code", "removed", "tasks-working", "questions-two", "screen-error", "banner-unreachable"]) {
    test(name, async ({ page }) => {
      await open(page, states[name]);
      const r = await new AxeBuilder({ page }).analyze();
      expect(r.violations.map((v) => `${v.id}: ${v.nodes[0]?.html}`)).toEqual([]);
    });
  }
});

test("no layout shift sideways: nothing is wider than the phone", async ({ page }) => {
  await open(page, states["questions-two"]);
  const w = await page.evaluate(() => [document.documentElement.scrollWidth, window.innerWidth]);
  expect(w[0]).toBeLessThanOrEqual(w[1] as number);
});
