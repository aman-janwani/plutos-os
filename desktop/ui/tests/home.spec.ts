// The conversation home (surface `home`): the rail of jobs, the thread, the
// composer and each card. Goldens are of the real page at 1440x900.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import type { HomeJob } from "../src/gen/HomeJob";
import { calls, clearCalls, emit, mount } from "./harness";

const AP = "6f1c2b9e-3d4a-4f5b-8c7d-9e0f1a2b3c4d";
const J1 = "11111111-1111-4111-8111-111111111111";
const J2 = "22222222-2222-4222-8222-222222222222";
const J3 = "33333333-3333-4333-8333-333333333333";
const RUN = "44444444-4444-4444-8444-444444444444";

const ASSISTANT: Event = {
  event: "home_assistant",
  data: { mode: "cloud", name: "Plutos", provider: "Aster", person: "Asha", cloud_configured: true, online: true },
};

const job = (id: string, name: string, over: Partial<HomeJob> = {}): HomeJob => ({
  id,
  name,
  what: name,
  schedule: { kind: "daily", at: "08:00" },
  looks_at: ["files"],
  does: "",
  asks_first: [],
  never: [],
  builtin: null,
  state: "idle",
  step: null,
  of: null,
  status: "",
  last_run_unix: null,
  next_run_unix: null,
  ...over,
});

const JOBS: HomeJob[] = [
  job(J1, "Assignment watch", { state: "running", step: 2, of: 5, status: "Checking the portal" }),
  job(J2, "Downloads tidy-up", { state: "waiting", status: "Needs your OK" }),
  job(J3, "Morning brief", { builtin: "brief", status: "Ran at 8:00", schedule: { kind: "daily", at: "08:00" } }),
];

const THREAD = {
  v: 1,
  items: [
    { id: "a1", at: 1, kind: "assistant", text: "Good morning. I looked through your week." },
    {
      id: "b1",
      at: 2,
      kind: "brief",
      made: "8:00 AM",
      lines: ["2 jobs are working for you.", "1 question is waiting for your OK.", "No calendar is connected yet."],
    },
    { id: "m1", at: 3, kind: "me", text: "Find my physics revision plan" },
    {
      id: "f1",
      at: 4,
      kind: "file",
      token: "f1",
      name: "Physics revision plan.xlsx",
      folder: "Documents › Physics",
      size_kb: 20,
      modified_unix: 1800000000,
    },
    {
      id: "ap-" + AP,
      at: 5,
      kind: "approval",
      approval: AP,
      summary: "Delete 14 old installers from Downloads?",
      details: ["setup-1.exe", "setup-2.exe"],
      not_run: [],
      approve_label: "Delete them",
      place: "device",
      job: "Downloads tidy-up",
      open: true,
    },
    { id: "run-" + RUN, at: 6, kind: "progress", job: J1, run: RUN, name: "Assignment watch", step: 2, of: 5, lines: ["Checking the portal"], open: true },
  ],
};

/** Saturday 12 December, 8:04, so the greeting and the date are the same on every run. */
test.beforeEach(async ({ page }) => {
  await page.clock.setFixedTime(new Date(2026, 11, 12, 8, 4));
});

const seeded = (thread: unknown = THREAD) => ({ home_thread_load: { ok: { json: JSON.stringify(thread), damaged: false } } });

async function saved(page: Page) {
  await page.waitForTimeout(700);
  const c = (await calls(page)).filter((x) => x.call === "home_thread_save");
  const last = c.at(-1);
  return last && last.call === "home_thread_save" ? (JSON.parse(last.args.json) as typeof THREAD) : null;
}

test("an empty home greets, offers things to try, and shows an empty rail", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: [] } }]);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Good morning, Asha");
  await expect(page.locator(".hello p")).toContainText(/Saturday.*12|12.*Saturday/);
  await expect(page.getByPlaceholder("Ask Plutos, give it a job, or drop a file")).toBeVisible();
  await expect(page.getByText("Nothing running")).toBeVisible();
  await expect(page.getByText("Your assistant: Aster")).toBeVisible();
  await expect(page.locator(".first .chip")).toHaveText(["Find my electricity bill", "Every Sunday evening, check my bills", "Free up space"]);
  await expect(page.getByRole("button", { name: "Voice isn't ready yet" })).toHaveAttribute("aria-disabled", "true");
  await expect(page).toHaveScreenshot("home-empty.png");
});

test("each thing to try does what it says: an ask, a job to look over, an ask", async ({ page }) => {
  for (const text of ["Find my electricity bill", "Free up space"]) {
    await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: [] } }]);
    await page.getByRole("button", { name: text, exact: true }).click();
    await expect.poll(async () => (await calls(page)).filter((c) => c.call === "home_ask")).toEqual([{ call: "home_ask", args: { text } }]);
  }
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: [] } }]);
  await page.getByRole("button", { name: "Every Sunday evening, check my bills", exact: true }).click();
  await expect(page.getByLabel(/New job/)).toContainText("Sundays at 18:00");
  await page.getByRole("button", { name: "Start job" }).click();
  expect((await calls(page)).find((c) => c.call === "home_job_create")).toMatchObject({
    args: { job: { what: "Every Sunday evening, check my bills.", schedule: { kind: "weekly", day: "sun", at: "18:00" } } },
  });
  expect((await calls(page)).some((c) => c.call === "home_ask")).toBe(false);
});

test("a saved thread comes back with every card type", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: JOBS } }, { event: "jobs_running", data: { running: 1, waiting: 1 } }], {
    replies: seeded(),
  });
  // The host offers the waiting question again, so it stays open.
  await emit(page, {
    event: "agent_card_pushed",
    data: {
      kind: "needs_approval",
      id: AP,
      summary: "Delete 14 old installers from Downloads?",
      details: ["setup-1.exe", "setup-2.exe"],
      not_run: [],
      approve_label: "Delete them",
      place: "device",
    },
  });
  await expect(page.getByText("Physics revision plan.xlsx")).toBeVisible();
  await expect(page.getByText("Here's your day")).toBeVisible();
  await expect(page.getByText("Your brief, made at 8:00 AM.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Delete them" })).toBeVisible();
  await expect(page.getByText("2 jobs running", { exact: false })).toBeVisible();
  await expect(page).toHaveScreenshot("home-thread.png");
});

test("the rail shows each job's state, a running job's progress, and a dashed draft", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: JOBS } }, { event: "jobs_running", data: { running: 1, waiting: 1 } }]);
  const rail = page.getByLabel("Working for you");
  await expect(rail.locator(".job.running")).toContainText("Step 2 of 5");
  await expect(rail.locator(".job.waiting")).toContainText("Needs your OK");
  await expect(rail.locator("progress")).toHaveCount(1);
  await page.getByPlaceholder(/Ask Plutos/).fill("Every Sunday evening, check my assignments");
  await page.keyboard.press("Enter");
  await expect(rail.locator(".job.draft")).toContainText("Waiting for you to start it");
  await expect(rail).toHaveScreenshot("home-rail.png");
});

test("a job's buttons act on that job", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: JOBS } }]);
  await page.getByRole("button", { name: /Morning brief/ }).click();
  await expect(page.getByRole("button", { name: "Delete" })).toHaveCount(0); // the brief is turned off, not deleted
  await page.getByRole("button", { name: "Turn off" }).click();
  await page.getByRole("button", { name: /Assignment watch/ }).click();
  await page.getByRole("button", { name: "Run now" }).click();
  const c = await calls(page);
  expect(c).toContainEqual({ call: "home_job_act", args: { id: J3, act: "pause" } });
  expect(c).toContainEqual({ call: "home_job_act", args: { id: J1, act: "run_now" } });
});

test("an ask goes to the assistant and files come back as cards that open", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: [] } }]);
  await page.getByPlaceholder(/Ask Plutos/).fill("find my physics notes");
  await page.keyboard.press("Enter");
  await emit(page, { event: "agent_card", data: { kind: "working", place: "device" } });
  await expect(page.getByText("Working on this computer…")).toBeVisible();
  await emit(page, {
    event: "home_files",
    data: {
      message: "I found one.",
      files: [{ token: "f7", name: "Physics notes.docx", folder: "Documents › Physics", size_kb: 80, modified_unix: null }],
      place: "device",
    },
  });
  await expect(page.getByText("Working on this computer…")).toHaveCount(0);
  await expect(page.getByText("Physics notes.docx")).toBeVisible();
  await clearCalls(page);
  await page.getByRole("button", { name: "Open", exact: true }).click();
  await expect.poll(async () => (await calls(page)).map((c) => c.call)).toContain("home_side_panel");
  // The thread is saved a moment after it changed, which may be now.
  expect((await calls(page)).filter((c) => c.call !== "home_thread_save")).toEqual([
    { call: "home_open_file", args: { token: "f7", with: "default" } },
    { call: "home_side_panel", args: { on: true } },
  ]);
});

test("the first call is home_ask with the text", async ({ page }) => {
  await mount(page, "home", [ASSISTANT]);
  await page.getByPlaceholder(/Ask Plutos/).fill("free up space");
  await page.keyboard.press("Enter");
  expect((await calls(page)).find((c) => c.call === "home_ask")).toEqual({ call: "home_ask", args: { text: "free up space" } });
  await expect(page.getByText("free up space", { exact: true })).toBeVisible();
});

test("an approval is answered once and is protected from computer control", async ({ page }) => {
  await mount(page, "home", [
    ASSISTANT,
    {
      event: "agent_card_pushed",
      data: {
        kind: "needs_approval",
        id: AP,
        summary: "Delete 14 old installers from Downloads?",
        details: ["setup-1.exe"],
        not_run: [],
        approve_label: "Delete them",
        place: "device",
      },
    },
  ], { replies: { agent_approve: { ok: { kind: "done", message: "Done. 14 installers are in the Bin.", place: "device", change_id: null }, delayMs: 100 } } });
  const card = page.getByLabel(/Needs your OK/);
  await expect(card).toHaveAttribute("data-pikko-protected", "");
  await expect(card).toHaveScreenshot("home-approval.png");
  await page.getByRole("button", { name: "See the list" }).click();
  await expect(page.getByRole("list", { name: "What changes" })).toContainText("setup-1.exe");
  const approve = page.getByRole("button", { name: "Delete them" });
  await approve.dblclick();
  await expect(page.getByText("Done. 14 installers are in the Bin.")).toBeVisible();
  await expect(page.getByText("Approved.")).toBeVisible();
  expect((await calls(page)).filter((c) => c.call === "agent_approve")).toEqual([{ call: "agent_approve", args: { id: AP } }]);
  await expect(card).not.toHaveAttribute("data-pikko-protected", "");
});

test("Not now declines once and leaves a plain line", async ({ page }) => {
  await mount(page, "home", [
    ASSISTANT,
    { event: "agent_card_pushed", data: { kind: "needs_approval", id: AP, summary: "Empty the Bin?", details: [], not_run: [], approve_label: "Empty it", place: null } },
  ]);
  await page.getByRole("button", { name: "Not now" }).click();
  await expect(page.getByText("Not now. Nothing was changed.")).toBeVisible();
  expect((await calls(page)).filter((c) => c.call === "agent_decline")).toHaveLength(1);
});

test("a question from before a restart expires unless agentd offers it again", async ({ page }) => {
  await mount(page, "home", [ASSISTANT], { replies: seeded() });
  await expect(page.getByText("Expired when Plutos restarted", { exact: false })).toBeVisible({ timeout: 6000 });
  await expect(page.getByRole("button", { name: "Delete them" })).toHaveCount(0);
});

test("a job card is drafted from what is typed and starts the job", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: [] } }]);
  await page.getByPlaceholder(/Ask Plutos/).fill("Every Sunday evening, check my assignments");
  await page.keyboard.press("Enter");
  const card = page.getByLabel(/New job/);
  await expect(card).toContainText("Sundays at 18:00");
  await expect(card).toContainText("Asks you first");
  await expect(card).toContainText("Never");
  expect((await calls(page)).some((c) => c.call === "home_ask")).toBe(false);
  await expect(card).toHaveScreenshot("home-jobcard.png");
  await page.getByRole("button", { name: "Start job" }).click();
  const create = (await calls(page)).find((c) => c.call === "home_job_create");
  expect(create).toMatchObject({ args: { job: { schedule: { kind: "weekly", day: "sun", at: "18:00" }, looks_at: ["files", "documents"] } } });
  await expect(page.getByText(/Started\./).first()).toBeVisible();
});

test("Try it once now makes a manual job and runs it when it is listed", async ({ page }) => {
  await mount(page, "home", [ASSISTANT]);
  await page.getByPlaceholder(/Ask Plutos/).fill("Keep my Downloads tidy");
  await page.keyboard.press("Enter");
  await page.getByRole("button", { name: "Try it once now" }).click();
  const create = (await calls(page)).find((c) => c.call === "home_job_create");
  expect(create).toMatchObject({ args: { job: { schedule: { kind: "manual" } } } });
  const name = create && create.call === "home_job_create" ? create.args.job.name : "";
  await emit(page, { event: "home_jobs", data: { jobs: [job(J1, name)] } });
  await expect.poll(async () => (await calls(page)).some((c) => c.call === "home_job_act")).toBe(true);
});

test("Change it puts the job's words back in the composer", async ({ page }) => {
  await mount(page, "home", [ASSISTANT]);
  await page.getByPlaceholder(/Ask Plutos/).fill("Every morning, summarise my unread notes");
  await page.keyboard.press("Enter");
  await page.getByRole("button", { name: "Change it" }).click();
  await expect(page.getByPlaceholder(/Ask Plutos/)).toHaveValue(/summarise my unread notes/);
});

test("progress events make a card that finishes into a result", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: JOBS } }]);
  await emit(page, { event: "home_job_event", data: { id: J1, run: RUN, kind: "progress", text: "Checking the portal", lines: [], step: 2, of: 5, approval: null } });
  const card = page.getByLabel("Assignment watch progress");
  await expect(card).toContainText("Step 2 of 5");
  await emit(page, { event: "home_job_event", data: { id: J1, run: RUN, kind: "result", text: "Nothing is due this week.", lines: [], step: null, of: null, approval: null } });
  await expect(card).toContainText("Finished.");
  await expect(page.getByText("Assignment watch: Nothing is due this week.")).toBeVisible();
});

test("a morning brief event makes a brief card", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: JOBS } }]);
  await emit(page, { event: "home_job_event", data: { id: J3, run: RUN, kind: "brief", text: "Here is where things are.", lines: ["1 job is working.", "No calendar is connected yet."], step: null, of: null, approval: null } });
  await expect(page.getByLabel("Your brief")).toContainText("No calendar is connected yet.");
});

test("the thread is saved after a change, within its envelope", async ({ page }) => {
  await mount(page, "home", [ASSISTANT]);
  await page.getByPlaceholder(/Ask Plutos/).fill("hello there");
  await page.keyboard.press("Enter");
  const t = await saved(page);
  expect(t?.v).toBe(1);
  expect(JSON.stringify(t)).toContain("hello there");
});

test("as a side panel only the conversation shows", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: JOBS } }, { event: "home_layout", data: { panel: true } }], {
    replies: seeded(),
  });
  await expect(page.getByLabel("Working for you")).toHaveCount(0);
  await expect(page.getByLabel("Conversation")).toBeVisible();
  await expect(page).toHaveScreenshot("home-panel.png");
});

test("offline, no assistant running, and no assistant connected are said plainly", async ({ page }) => {
  await mount(page, "home", [{ event: "home_assistant", data: { mode: "device", name: "", provider: "", person: "", cloud_configured: false, online: false } }]);
  await expect(page.getByText("You're offline. Plutos can still work on this computer.")).toBeVisible();
  await expect(page.getByText(/No assistant is connected/)).toBeVisible();
  await expect(page.getByRole("button", { name: "No assistant connected" })).toBeVisible();
  await emit(page, { event: "indicator", data: { state: { kind: "off", place: null } } as never });
  await expect(page.getByText("Plutos's assistant isn't running.").first()).toBeVisible();
  await page.getByRole("button", { name: "Start it" }).click();
  expect((await calls(page)).some((c) => c.call === "agent_start_assistant")).toBe(true);
});

test("the live session offers Install Plutos OS and an installed one does not", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_install", data: { available: true } }]);
  await expect(page.getByRole("button", { name: "Install Plutos OS" })).toBeVisible();
  await expect(page).toHaveScreenshot("home-install.png");
  const r = await new AxeBuilder({ page }).analyze();
  expect(r.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(" ")}`)).toEqual([]);
  await clearCalls(page);
  await page.getByRole("button", { name: "Install Plutos OS" }).click();
  expect(await calls(page)).toContainEqual({ call: "apps_launch", args: { desktop_id: "pikko-install.desktop" } });
  await emit(page, { event: "home_install", data: { available: false } });
  await expect(page.getByRole("button", { name: "Install Plutos OS" })).toHaveCount(0);
});

test("Ctrl Space opens the command bar and / goes to the composer", async ({ page }) => {
  await mount(page, "home", [ASSISTANT]);
  await page.keyboard.press("Control+Space");
  expect(await calls(page)).toContainEqual({ call: "shell_open", args: { target: "command_bar" } });
  await page.keyboard.press("/");
  await expect(page.getByPlaceholder(/Ask Plutos/)).toBeFocused();
});

test("more jobs than fit fold into Show more", async ({ page }) => {
  const many = Array.from({ length: 11 }, (_, n) => job(`aaaaaaaa-aaaa-4aaa-8aaa-${String(n).padStart(12, "0")}`, `Job ${n + 1}`));
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: many } }]);
  await expect(page.locator(".job")).toHaveCount(8);
  await page.getByRole("button", { name: "Show 3 more" }).click();
  await expect(page.locator(".job")).toHaveCount(11);
});

test("a populated home has no accessibility violations", async ({ page }) => {
  await mount(page, "home", [ASSISTANT, { event: "home_jobs", data: { jobs: JOBS } }], { replies: seeded() });
  await expect(page.getByText("Physics revision plan.xlsx")).toBeVisible();
  const r = await new AxeBuilder({ page }).analyze();
  expect(r.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(" ")}`)).toEqual([]);
});

test("the menu bar says how many jobs run", async ({ page }) => {
  await mount(page, "menubar", [{ event: "jobs_running", data: { running: 2, waiting: 0 } }]);
  await expect(page.getByText("2 jobs running")).toBeVisible();
  await emit(page, { event: "jobs_running", data: { running: 0, waiting: 0 } });
  await expect(page.getByText("2 jobs running")).toHaveCount(0);
});
