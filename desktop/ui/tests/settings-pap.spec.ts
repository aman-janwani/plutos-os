// Settings, AI & privacy: "Apps Plutos can see and use" (PAP Task 25), with
// src/lib/mock-appbridge.ts in place of the app host (the real backend is
// Rust: pikko-settings' pap module, which reads pap-rights.toml and sends
// each change to the shell, the file's only writer; tested there and in the
// rig). The page works nothing out: every row comes from the host, and every
// switch is one call.
import { expect, test, type Page } from "@playwright/test";
import type { AiPapReply } from "../src/gen/apps/AiPapReply";
import type { AiPapSwitches } from "../src/gen/apps/AiPapSwitches";
import { appCalls, mountApp, setReply } from "./harness";

const AI = {
  ai_overview: {
    status: { device_only: false, cloud_configured: false, local_model: false, safe_mode: null },
    prefs: {
      cloud_model: "model",
      tone: "brief",
      formality: "friendly",
      assistant_name: "Plutos",
      window_sort: false,
      show_me_how: false,
      notes_cloud: "ask",
      cloud_folders: [],
    },
    spend: { month_cents: 0, cap_usd: 10 },
    tiers: [],
  },
  ai_privacy_dashboard: { cloud_log: [], camera_in_use: [], mic_in_use: [] },
  ai_never_show_list: { defaults: [], mine: [], installed: [] },
  prefs_get: false,
  phone_info: { available: false, on: false, running: false, phones: [], pairing: { state: "idle" } },
};

const NONE: AiPapSwitches = { see: false, see_text: false, act: false, pixels: false, teach: false };
const TEACH_ONLY: AiPapSwitches = { ...NONE, teach: true };
const BUILT_IN: AiPapSwitches = { see: true, see_text: true, act: true, pixels: false, teach: true };

const RIGHTS: AiPapReply = {
  apps: [
    { id: "org.keepassxc.KeePassXC", name: "KeePassXC", rights: NONE, never_shown: true, asks_first: false },
    { id: "org.example.Mail", name: "Mail", rights: TEACH_ONLY, never_shown: false, asks_first: true },
    { id: "org.pikkoos.Notes", name: "Notes", rights: BUILT_IN, never_shown: false, asks_first: false },
  ],
  sites: [],
  damaged: null,
};

const LABELS = ["See", "Read text", "Use", "Pixels", "Teach"] as const;
const KEYS: Record<(typeof LABELS)[number], keyof AiPapSwitches> = {
  See: "see",
  "Read text": "see_text",
  Use: "act",
  Pixels: "pixels",
  Teach: "teach",
};

const section = (page: Page) => page.getByRole("region", { name: "Apps Plutos can see and use" });
const app = (page: Page, name: string) => section(page).getByRole("group", { name, exact: true });
const sw = (page: Page, name: string, label: string) => app(page, name).getByRole("switch", { name: label, exact: true });
const calls = async (page: Page, name: string) => (await appCalls(page)).filter((c) => c.call === name);

async function open(page: Page, rights: AiPapReply | null = RIGHTS) {
  await mountApp(page, "settings", { page: "ai", replies: { ...AI, ai_pap_rights: rights } });
  await expect(page.getByRole("heading", { name: "Where the AI runs" })).toBeVisible();
}

/** Each switch of `name` is as `want` says. */
async function expectSwitches(page: Page, name: string, want: AiPapSwitches) {
  for (const label of LABELS) {
    const s = sw(page, name, label);
    if (want[KEYS[label]]) await expect(s, `${name}: ${label}`).toBeChecked();
    else await expect(s, `${name}: ${label}`).not.toBeChecked();
  }
}

test("five_switches_per_app_with_spec_defaults", async ({ page }) => {
  await open(page);
  await section(page).scrollIntoViewIfNeeded();
  for (const name of ["KeePassXC", "Mail", "Notes"]) {
    await expect(app(page, name).getByRole("switch")).toHaveCount(5);
    for (const label of LABELS) await expect(sw(page, name, label)).toBeVisible();
  }
  // Plutos's own app: see, read text, use and teach; never pixels.
  await expectSwitches(page, "Notes", BUILT_IN);
  await expect(app(page, "Notes").getByText("Asks the first time")).toHaveCount(0);
  // Any other app: teach alone, until the person answers its first-use question.
  await expectSwitches(page, "Mail", TEACH_ONLY);
  await expect(app(page, "Mail").getByText("Asks the first time")).toBeVisible();
  // "Use" says that risky steps still ask first.
  await expect(sw(page, "Notes", "Use")).toHaveAccessibleDescription("Asks first for risky steps");
  await expect(app(page, "Notes").getByText("Asks first for risky steps")).toBeVisible();

  // One switch is one call carrying all five; the reply is the list read again.
  const seen: AiPapReply = {
    ...RIGHTS,
    apps: RIGHTS.apps.map((a) => (a.id === "org.example.Mail" ? { ...a, rights: { ...TEACH_ONLY, see: true }, asks_first: false } : a)),
  };
  await setReply(page, "ai_pap_set", seen);
  await sw(page, "Mail", "See").click();
  await expect
    .poll(() => calls(page, "ai_pap_set"))
    .toEqual([{ call: "ai_pap_set", args: { app_id: "org.example.Mail", rights: { ...TEACH_ONLY, see: true } } }]);
  await expectSwitches(page, "Mail", { ...TEACH_ONLY, see: true });
  await expect(app(page, "Mail").getByText("Asks the first time")).toHaveCount(0);
  // Keyed for the assistant to read (the page is see-only to it).
  await expect(sw(page, "Mail", "Read text")).toHaveAttribute("data-pap-key", "settings.ai.pap.org.example.Mail.see_text");
});

test("sites_are_listed_under_their_browser_and_changed_like_apps", async ({ page }) => {
  // Task 44a: each site saved, under the browser it was allowed in; a site
  // whose browser isn't listed goes under "Sites".
  const MAIL_SITE = { see: true, see_text: true, act: true, pixels: false, teach: true };
  const withSites: AiPapReply = {
    ...RIGHTS,
    apps: [...RIGHTS.apps, { id: "firefox", name: "Firefox", rights: BUILT_IN, never_shown: false, asks_first: false }],
    sites: [
      { site: "https://mail.example.com", name: "mail.example.com", browser: "firefox", rights: MAIL_SITE, never_shown: false },
      { site: "http://localhost:8080", name: "localhost:8080", browser: null, rights: TEACH_ONLY, never_shown: false },
      { site: "https://vault.bitwarden.com", name: "vault.bitwarden.com", browser: "firefox", rights: NONE, never_shown: true },
    ],
  };
  await open(page, withSites);
  const inFirefox = section(page).getByRole("list", { name: "Sites in Firefox" });
  await inFirefox.scrollIntoViewIfNeeded();
  await expect(inFirefox.getByRole("group")).toHaveText([/mail\.example\.com/, /vault\.bitwarden\.com/]);
  const others = section(page).getByRole("list", { name: "Sites", exact: true });
  await expect(others.getByRole("group")).toHaveText([/localhost:8080/]);
  // Its own five switches; a never-show site is locked, greyed and omitted.
  const mail = inFirefox.getByRole("group", { name: "mail.example.com" });
  await expect(mail.getByRole("switch")).toHaveCount(5);
  await expect(mail.getByRole("switch", { name: "Use", exact: true })).toBeChecked();
  const vault = inFirefox.getByRole("group", { name: "vault.bitwarden.com" });
  await expect(vault.getByText("Never shown")).toBeVisible();
  for (const s of await vault.getByRole("switch").all()) await expect(s).toBeDisabled();
  await expect(page.locator("li.ai-pap-site.never")).toHaveAttribute("data-pap-omit", "");
  // Keyed by its host for the assistant to read.
  await expect(mail.getByRole("switch", { name: "See", exact: true })).toHaveAttribute(
    "data-pap-key",
    "settings.ai.pap.site.https___mail.example.com.see",
  );
  // http and https on the same host and port are two keys.
  await expect(others.getByRole("switch", { name: "See", exact: true })).toHaveAttribute(
    "data-pap-key",
    "settings.ai.pap.site.http___localhost_8080.see",
  );
  // A switch is one call, the site for the id, as for an app.
  await setReply(page, "ai_pap_set", withSites);
  await mail.getByRole("switch", { name: "Use", exact: true }).click();
  await expect
    .poll(() => calls(page, "ai_pap_set"))
    .toEqual([{ call: "ai_pap_set", args: { app_id: "https://mail.example.com", rights: { ...MAIL_SITE, act: false } } }]);
});

test("never_show_rows_cannot_be_switched_on", async ({ page }) => {
  await open(page);
  const keepass = app(page, "KeePassXC");
  await keepass.scrollIntoViewIfNeeded();
  await expect(keepass.getByText("Never shown")).toBeVisible();
  for (const label of LABELS) {
    await expect(sw(page, "KeePassXC", label)).toBeDisabled();
    await expect(sw(page, "KeePassXC", label)).not.toBeChecked();
  }
  // Greyed, and left out of what the assistant reads.
  const row = page.locator("li.ai-pap-app.never");
  await expect(row).toHaveCount(1);
  expect(await row.evaluate((e) => Number(getComputedStyle(e).opacity))).toBeLessThan(1);
  await expect(row).toHaveAttribute("data-pap-omit", "");
  // A click changes nothing and asks nothing.
  await sw(page, "KeePassXC", "See").click({ force: true });
  await expect(sw(page, "KeePassXC", "See")).not.toBeChecked();
  expect(await calls(page, "ai_pap_set")).toEqual([]);
  // The others can be.
  await expect(sw(page, "Mail", "See")).toBeEnabled();
});

test("a refusal is shown in the host's words and the list read again", async ({ page }) => {
  await open(page);
  await setReply(page, "ai_pap_set", { err: "That app is never shown to the assistant." });
  const before = (await calls(page, "ai_pap_rights")).length;
  await sw(page, "Mail", "Use").click();
  await expect(page.getByRole("alert")).toHaveText("That app is never shown to the assistant.");
  await expect.poll(async () => (await calls(page, "ai_pap_rights")).length).toBeGreaterThan(before);
  await expect(sw(page, "Mail", "Use")).not.toBeChecked();
});

test("a damaged list says so and nothing can be changed", async ({ page }) => {
  const words = "The list of apps the assistant can use isn't written correctly, so I left it as it is.";
  await open(page, { ...RIGHTS, damaged: words });
  await expect(section(page).getByRole("alert")).toHaveText(words);
  await expect(section(page).getByRole("switch")).toHaveCount(15);
  for (const s of await section(page).getByRole("switch").all()) await expect(s).toBeDisabled();
});

test("an older host has no list, and the page shows no section", async ({ page }) => {
  await open(page, null);
  await expect(page.getByRole("heading", { name: "Apps it never looks at" })).toBeVisible();
  await expect(section(page)).toHaveCount(0);
});

test("a row waits for its answer, so a quick second flip can't undo the first", async ({ page }) => {
  await open(page);
  await page.evaluate(() => {
    window.__mockApp!.delays["ai_pap_set"] = 1500;
  });
  const seen: AiPapReply = {
    ...RIGHTS,
    apps: RIGHTS.apps.map((a) => (a.id === "org.example.Mail" ? { ...a, rights: { ...TEACH_ONLY, see: true }, asks_first: false } : a)),
  };
  await setReply(page, "ai_pap_set", seen);
  await sw(page, "Mail", "See").click();
  // While the call is on its way the row's switches are locked; other rows aren't.
  for (const label of LABELS) await expect(sw(page, "Mail", label)).toBeDisabled();
  await expect(sw(page, "Notes", "See")).toBeEnabled();
  await sw(page, "Mail", "Read text").click({ force: true });
  await expect(sw(page, "Mail", "See")).toBeEnabled({ timeout: 5000 });
  expect(await calls(page, "ai_pap_set")).toHaveLength(1);
  await expectSwitches(page, "Mail", { ...TEACH_ONLY, see: true });
});
