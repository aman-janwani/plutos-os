// Home: an approval or an Undo that didn't go through (the assistant is
// off, an error, a refusal) keeps its button and says why (#408).
import { expect, test } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import { calls, emit, mount } from "./harness";

const AP = "6f1c2b9e-3d4a-4f5b-8c7d-9e0f1a2b3c4d";

const ASSISTANT: Event = {
  event: "home_assistant",
  data: { mode: "cloud", name: "Plutos", provider: "Aster", person: "Asha", cloud_configured: true, online: true },
};

test("an approval that didn't go through keeps its button and says why", async ({ page }) => {
  const approval: Event = {
    event: "agent_card_pushed",
    data: { kind: "needs_approval", id: AP, summary: "Let Sample App work with Plutos?", details: [], not_run: [], approve_label: "Allow once", place: null },
  };
  await mount(page, "home", [ASSISTANT, approval], { replies: { agent_approve: { ok: { kind: "assistant_off", safe_mode: null } } } });
  const allow = page.getByRole("button", { name: "Allow once" });
  await allow.click();
  await expect(page.getByText("Plutos's assistant isn't running. Asks wait until it's back.")).toBeVisible();
  await expect(allow).toBeVisible();
  await expect(page.getByText("Approved.")).toHaveCount(0);
  for (const failed of [
    { kind: "error", message: "Something went wrong." },
    { kind: "refused", message: "That isn't allowed." },
  ]) {
    await page.evaluate((r) => {
      window.__mockBridge!.replies.agent_approve = { ok: r };
    }, failed);
    await allow.click();
    await expect(page.getByText(failed.message)).toBeVisible();
    await expect(allow).toBeVisible();
    await expect(page.getByText("Approved.")).toHaveCount(0);
  }
  // Once it works, it says so.
  await page.evaluate(() => {
    window.__mockBridge!.replies.agent_approve = { ok: { kind: "done", message: "Sample App can work with Plutos.", place: null, change_id: null } };
  });
  await allow.click();
  await expect(page.getByText("Approved.")).toBeVisible();
  await expect(allow).toHaveCount(0);
});

test("an Undo that didn't put things back keeps its button and says why", async ({ page }) => {
  await mount(page, "home", [ASSISTANT], { replies: { agent_undo: { ok: { kind: "error", message: "I couldn't put that back." } } } });
  await emit(page, { event: "agent_card", data: { kind: "done", message: "Moved 3 files to the Bin.", place: "device", change_id: "c1" } });
  const undo = page.getByRole("button", { name: "Undo" });
  await undo.click();
  await expect(page.getByText("I couldn't put that back.")).toBeVisible();
  await expect(undo).toBeVisible();
  await expect(page.getByText("Put back.")).toHaveCount(0);
  await page.evaluate(() => {
    window.__mockBridge!.replies.agent_undo = { ok: { kind: "assistant_off", safe_mode: null } };
  });
  await undo.click();
  await expect(page.getByText("Plutos's assistant isn't running. Asks wait until it's back.")).toBeVisible();
  await expect(undo).toBeVisible();
  await expect(page.getByText("Put back.")).toHaveCount(0);
  await page.evaluate(() => {
    window.__mockBridge!.replies.agent_undo = { ok: { kind: "done", message: "The 3 files are back.", place: "device", change_id: null } };
  });
  await undo.click();
  await expect(page.getByText("Put back.")).toBeVisible();
  await expect(undo).toHaveCount(0);
  expect((await calls(page)).filter((c) => c.call === "agent_undo")).toHaveLength(3);
});
