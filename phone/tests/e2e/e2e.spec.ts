// The whole app in a real browser against the real relay (plutos-relay v0.1.0)
// and the real link service (pikko-linkd): scan, pair, send a task, answer a
// question, look at the screen, reload and reconnect, go offline, get removed.
import { expect, test } from "@playwright/test";
import { Rig, waitFor } from "../interop/rig";

let rig: Rig;
test.beforeAll(async () => {
  test.setTimeout(600_000);
  rig = await Rig.start();
});
test.afterAll(async () => {
  await rig?.stop();
});

test("pair, ask, approve, look, reconnect, and be removed", async ({ page, context }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String(e)));

  // What the person's camera opens: the link from the computer's QR.
  const info = await rig.control({ cmd: "pair_start" });
  await page.goto(`/index.html#${info.fragment}`);
  await expect(page.getByRole("heading", { name: "Pair with this computer?" })).toBeVisible();
  // The secret does not stay in the address bar or history.
  expect(page.url()).not.toContain("#");

  await page.getByLabel("Name this phone").fill("Test Pixel");
  await page.getByRole("button", { name: "Pair this phone" }).click();

  // The same four digits on both screens; nothing is allowed until the computer says so.
  const shown = await page.getByRole("img", { name: /^Code / }).getAttribute("aria-label");
  const code = (shown ?? "").replace("Code ", "").replace(/ /g, "");
  expect(code).toMatch(/^\d{4}$/);
  let status: Record<string, any> = {};
  await waitFor("the request on the computer", async () => ((status = await rig.control({ cmd: "pair_status" })), status.state === "request"));
  expect(status.code).toBe(code);
  expect(status.name).toBe("Test Pixel");
  expect((await rig.control({ cmd: "pair_allow", code })).ok).toBe(true);

  await expect(page.getByText("Test PC", { exact: true }).first()).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText("Connected")).toBeVisible({ timeout: 20_000 });

  // A task: the computer asks a question, which arrives on the Questions tab.
  await page.getByRole("textbox", { name: "Task" }).fill("make my timetable");
  await page.getByRole("button", { name: "Send task" }).click();
  await expect(page.getByLabel("1 waiting")).toBeVisible({ timeout: 20_000 });
  expect(rig.agentd.phoneRequests().some((r) => r.from === "Test Pixel" && r.request.type === "ask" && r.request.text === "make my timetable")).toBe(true);
  await page.getByRole("button", { name: /Questions/ }).click();
  const card = page.getByRole("article", { name: "Delete 5 files?" });
  await expect(card).toBeVisible();
  await card.getByRole("button", { name: "Delete" }).click();
  await expect(page.getByText("Nothing is waiting for you")).toBeVisible({ timeout: 20_000 });
  expect(rig.agentd.phoneRequests().some((r) => r.request.type === "approve")).toBe(true);

  // The screen.
  await page.getByRole("button", { name: /Screen/ }).click();
  await expect(page.locator(".frame img")).toBeVisible({ timeout: 20_000 });

  // A reload reconnects with the saved key (the IK handshake), no QR.
  await page.reload();
  await expect(page.getByText("Connected")).toBeVisible({ timeout: 20_000 });

  // Offline, then back.
  await context.setOffline(true);
  await expect(page.getByText(/No connection/)).toBeVisible();
  await context.setOffline(false);
  await expect(page.getByText("Connected")).toBeVisible({ timeout: 30_000 });

  // The person removes the phone on the computer.
  const phones = (await rig.control({ cmd: "phones" })).phones;
  expect((await rig.control({ cmd: "remove", id: phones[0].id })).ok).toBe(true);
  await expect(page.getByRole("heading", { name: "This phone was removed" })).toBeVisible({ timeout: 20_000 });
  await page.getByRole("button", { name: "Pair again" }).click();
  await expect(page.getByRole("heading", { name: /Control your computer/ })).toBeVisible();
  expect(errors).toEqual([]);
});
