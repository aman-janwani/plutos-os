// The menu bar's background items: now playing, tray icons, and the "»"
// overflow. Everything the player and the apps say is outside text, so it
// must show as text and never act as markup.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { BackgroundView } from "../src/gen/BackgroundView";
import type { Event } from "../src/gen/Event";
import type { MediaView } from "../src/gen/MediaView";
import type { TrayMenuRow } from "../src/gen/TrayMenuRow";
import type { TrayView } from "../src/gen/TrayView";
import { calls, clearCalls, emit, mount } from "./harness";

const BAR: Event = {
  event: "menu_bar",
  data: {
    front_app: "Firefox",
    front_detail: null,
    clock: "Fri 27 Nov  10:42",
    wifi: { ssid: "Home", strength: 74 },
    network: "wifi",
    battery: { percent: 82, charging: false },
    looking: false,
  },
};

const MEDIA: MediaView = {
  title: "Blue in Green",
  artist: "Miles Davis",
  app: "Plutos Music",
  icon: null,
  state: "playing",
  can_play: true,
  can_pause: true,
  can_next: true,
  can_previous: true,
  can_open: true,
};

function tray(id: string, title: string, extra: Partial<TrayView> = {}): TrayView {
  return { id, title, tooltip: "", icon: null, attention: false, has_menu: true, ...extra };
}

function bg(media: MediaView | null, items: TrayView[]): Event {
  const data: BackgroundView = { media, tray: items };
  return { event: "background", data };
}

async function open(page: Page, view: Event = bg(null, []), replies: Record<string, { ok?: unknown; err?: string }> = {}) {
  await mount(page, "menubar", [BAR, view], { replies });
}

const items = (page: Page) => page.locator('[data-part="bg-media"], [data-part="bg-tray"]');
const more = (page: Page) => page.locator('[data-part="bg-more"]');
const popover = (page: Page) => page.locator('[data-part="bg-popover"]');

/** Makes the screen `width` wide and waits until the bar has measured itself there. */
async function resizeTo(page: Page, width: number) {
  await page.setViewportSize({ width, height: 900 });
  await page.waitForFunction((w) => innerWidth === w, width);
  await page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done, 50)))));
}

test("items appear and disappear with the host's events", async ({ page }) => {
  await open(page);
  await expect(page.locator('[data-part="bg-items"]')).toHaveCount(0);

  await emit(page, bg(MEDIA, []));
  await expect(items(page)).toHaveCount(1);
  await expect(page.getByRole("button", { name: "Music, playing: Blue in Green" })).toBeVisible();

  await emit(page, bg(MEDIA, [tray("t1", "Nextcloud"), tray("t2", "Telegram")]));
  await expect(items(page)).toHaveCount(3);

  // The player stops: its note goes; the tray icons stay.
  await emit(page, bg(null, [tray("t1", "Nextcloud"), tray("t2", "Telegram")]));
  await expect(items(page)).toHaveCount(2);
  await expect(page.locator('[data-part="bg-media"]')).toHaveCount(0);

  // An app quits: its icon goes with it.
  await emit(page, bg(null, [tray("t2", "Telegram")]));
  await expect(items(page)).toHaveCount(1);
  await emit(page, bg(null, []));
  await expect(items(page)).toHaveCount(0);
});

test("nothing is drawn, and no call is made, while there are no items", async ({ page }) => {
  await open(page);
  expect((await calls(page)).filter((c) => c.call.startsWith("background_"))).toEqual([]);
  await expect(page.locator(".bg-items, .bg-popover")).toHaveCount(0);
});

test("a paused player still has its item, labelled as paused", async ({ page }) => {
  await open(page, bg({ ...MEDIA, state: "paused" }, []));
  await expect(page.getByRole("button", { name: "Music, paused: Blue in Green" })).toBeVisible();
});

test("the player's popover shows the track and only the buttons the player allows", async ({ page }) => {
  await open(page, bg(MEDIA, []));
  await page.locator('[data-part="bg-media"]').click();
  const pop = popover(page);
  await expect(pop).toBeVisible();
  await expect(pop.getByText("Blue in Green")).toBeVisible();
  await expect(pop.getByText("Miles Davis")).toBeVisible();
  await expect(pop.getByText("Plutos Music", { exact: true })).toBeVisible();
  await expect(pop.getByRole("button", { name: "Previous track" })).toBeVisible();
  await expect(pop.getByRole("button", { name: "Pause" })).toBeVisible();
  await expect(pop.getByRole("button", { name: "Next track" })).toBeVisible();
  await expect(pop.getByRole("button", { name: "Open Plutos Music" })).toBeVisible();

  // A player that can't skip or open has no such buttons.
  await emit(page, bg({ ...MEDIA, can_next: false, can_previous: false, can_open: false, state: "paused" }, []));
  await expect(pop.getByRole("button", { name: "Play" })).toBeVisible();
  await expect(pop.getByRole("button", { name: "Next track" })).toHaveCount(0);
  await expect(pop.getByRole("button", { name: "Previous track" })).toHaveCount(0);
  await expect(pop.getByRole("button", { name: /^Open / })).toHaveCount(0);
  // No CanPause while playing, no CanPlay while paused: no toggle at all.
  await emit(page, bg({ ...MEDIA, can_pause: false }, []));
  await expect(pop.getByRole("button", { name: "Pause" })).toHaveCount(0);
});

test("the popover's buttons call the host with an action and nothing else", async ({ page }) => {
  await open(page, bg(MEDIA, []));
  await page.locator('[data-part="bg-media"]').click();
  await clearCalls(page);
  await page.getByRole("button", { name: "Previous track" }).click();
  await page.getByRole("button", { name: "Pause" }).click();
  await page.getByRole("button", { name: "Next track" }).click();
  await page.getByRole("button", { name: "Open Plutos Music" }).click();
  const made = (await calls(page)).filter((c) => c.call === "background_media");
  expect(made).toEqual([
    { call: "background_media", args: { action: "previous" } },
    { call: "background_media", args: { action: "play_pause" } },
    { call: "background_media", args: { action: "next" } },
    { call: "background_media", args: { action: "open" } },
  ]);
  // Open gets out of the way.
  await expect(popover(page)).toBeHidden();
});

test("a refusal from the host is shown in its own words", async ({ page }) => {
  await open(page, bg(MEDIA, []), { background_media: { err: "That player doesn't allow that." } });
  await page.locator('[data-part="bg-media"]').click();
  await page.getByRole("button", { name: "Next track" }).click();
  await expect(popover(page).getByRole("alert")).toHaveText("That player doesn't allow that.");
});

test("the popover grows the surface while open and gives the room back", async ({ page }) => {
  await open(page, bg(MEDIA, []));
  await clearCalls(page);
  await page.locator('[data-part="bg-media"]').click();
  await expect(popover(page)).toBeVisible();
  let made = await calls(page);
  const grow = made.find((c) => c.call === "surface_request_height");
  expect(grow && grow.call === "surface_request_height" && grow.args.px > 32).toBe(true);
  const rects = made.filter((c) => c.call === "surface_set_input_rects").at(-1);
  expect(rects?.call === "surface_set_input_rects" && rects.args.rects.length).toBe(2);

  await clearCalls(page);
  await page.keyboard.press("Escape");
  await expect(popover(page)).toBeHidden();
  made = await calls(page);
  expect(made).toContainEqual({ call: "surface_request_height", args: { px: 32 } });
  expect(made).toContainEqual({
    call: "surface_set_input_rects",
    args: { rects: [{ x: 0, y: 0, width: 1440, height: 32 }] },
  });
});

test("the player's words are text, never markup", async ({ page }) => {
  const evil = '<img src=x onerror="document.title=\'pwned\'"><b>bold</b>';
  await open(
    page,
    bg({ ...MEDIA, title: evil, artist: "<script>document.title='pwned'</script>", app: "<i>App</i>" }, [
      tray("t1", '<img src=x onerror="document.title=\'pwned\'">Tray', { tooltip: "<b>tip</b>" }),
    ]),
  );
  await page.locator('[data-part="bg-media"]').click();
  const pop = popover(page);
  await expect(pop.getByText(evil, { exact: true })).toBeVisible();
  await expect(pop.getByText("<script>document.title='pwned'</script>", { exact: true })).toBeVisible();
  await expect(pop.getByText("<i>App</i>", { exact: true })).toBeVisible();
  // No element was made from any of it, in the popover or the bar.
  await expect(page.locator("img[src='x'], .bg-popover b, .bg-popover i, .bg-popover script, .bar b")).toHaveCount(0);
  expect(await page.title()).not.toBe("pwned");
  // The accessible names carry the text too, and a tooltip stays a title.
  await expect(page.locator('[data-part="bg-media"]')).toHaveAttribute("aria-label", `Music, playing: ${evil}`);
  await expect(page.locator('[data-part="bg-tray"]')).toHaveAttribute("title", "<b>tip</b>");
});

test("a tray menu is plain rows: toggles, disabled, headings and separators", async ({ page }) => {
  const rows: TrayMenuRow[] = [
    { id: 1, label: "Open <b>Nextcloud</b>", separator: false, enabled: true, checked: null, heading: false, depth: 0 },
    { id: 2, label: "", separator: true, enabled: false, checked: null, heading: false, depth: 0 },
    { id: 3, label: "Pause syncing", separator: false, enabled: true, checked: true, heading: false, depth: 0 },
    { id: 4, label: "Quit", separator: false, enabled: false, checked: null, heading: false, depth: 0 },
    { id: 5, label: "Accounts", separator: false, enabled: false, checked: null, heading: true, depth: 0 },
    { id: 6, label: "Work", separator: false, enabled: true, checked: null, heading: false, depth: 1 },
  ];
  await open(page, bg(null, [tray("t1", "Nextcloud")]), { background_tray_menu: { ok: { rows } } });
  await page.locator('[data-part="bg-tray"]').click({ button: "right" });
  const menu = page.getByRole("menu", { name: "Nextcloud" });
  await expect(menu).toBeVisible();
  await expect(menu.getByRole("menuitem", { name: "Open <b>Nextcloud</b>" })).toBeVisible();
  await expect(menu.locator("b")).toHaveCount(0);
  await expect(menu.getByRole("separator")).toHaveCount(1);
  const toggle = menu.getByRole("menuitemcheckbox", { name: "Pause syncing" });
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await expect(menu.getByRole("menuitem", { name: "Quit" })).toHaveAttribute("aria-disabled", "true");
  await expect(menu.getByText("Accounts")).toBeVisible();

  // A disabled row sends nothing; an enabled one sends its number.
  await clearCalls(page);
  await menu.getByRole("menuitem", { name: "Quit" }).click({ force: true });
  expect((await calls(page)).filter((c) => c.call === "background_tray_choose")).toEqual([]);
  await menu.getByRole("menuitem", { name: "Work" }).click();
  expect((await calls(page)).filter((c) => c.call === "background_tray_choose")).toEqual([
    { call: "background_tray_choose", args: { id: "t1", row: 6 } },
  ]);
  await expect(popover(page)).toBeHidden();
});

test("a left click is the app's own action; a menu-only item shows its menu", async ({ page }) => {
  const rows: TrayMenuRow[] = [
    { id: 1, label: "Connect", separator: false, enabled: true, checked: null, heading: false, depth: 0 },
  ];
  await open(page, bg(null, [tray("t1", "VPN"), tray("t2", "Chat")]), {
    background_tray_menu: { ok: { rows } },
    background_tray_activate: { ok: { menu: false } },
  });
  await clearCalls(page);
  await page.getByRole("button", { name: "VPN" }).click();
  expect((await calls(page)).filter((c) => c.call.startsWith("background_"))).toEqual([
    { call: "background_tray_activate", args: { id: "t1" } },
  ]);
  await expect(popover(page)).toBeHidden();

  // The host says this one is menu-only: the page asks for its menu.
  await page.evaluate(() => {
    window.__mockBridge!.replies.background_tray_activate = { ok: { menu: true } };
  });
  await clearCalls(page);
  await page.getByRole("button", { name: "Chat" }).click();
  await expect(page.getByRole("menu", { name: "Chat" })).toBeVisible();
  expect((await calls(page)).map((c) => c.call).filter((c) => c.startsWith("background_"))).toEqual([
    "background_tray_activate",
    "background_tray_menu",
  ]);
});

test("an app that shows its own menu leaves nothing open", async ({ page }) => {
  await open(page, bg(null, [tray("t1", "Telegram", { has_menu: false })]), {
    background_tray_menu: { ok: { rows: [] } },
  });
  await page.locator('[data-part="bg-tray"]').click({ button: "right" });
  await expect(popover(page)).toBeHidden();
  expect((await calls(page)).filter((c) => c.call === "background_tray_menu")).toHaveLength(1);
});

test("a menu closes when its item goes away", async ({ page }) => {
  const rows: TrayMenuRow[] = [
    { id: 1, label: "Quit", separator: false, enabled: true, checked: null, heading: false, depth: 0 },
  ];
  await open(page, bg(null, [tray("t1", "Nextcloud")]), { background_tray_menu: { ok: { rows } } });
  await page.locator('[data-part="bg-tray"]').click({ button: "right" });
  await expect(popover(page)).toBeVisible();
  await emit(page, bg(null, []));
  await expect(popover(page)).toBeHidden();
});

test("needs-attention items have a dot and say so", async ({ page }) => {
  await open(page, bg(null, [tray("t1", "Mail", { attention: true }), tray("t2", "Sync")]));
  const mail = page.getByRole("button", { name: "Mail, needs attention" });
  await expect(mail).toBeVisible();
  await expect(mail.locator('[data-part="bg-attention"]')).toHaveCount(1);
  await expect(page.getByRole("button", { name: "Sync", exact: true }).locator('[data-part="bg-attention"]')).toHaveCount(0);
});

function many(n: number, attention?: number): TrayView[] {
  return Array.from({ length: n }, (_, i) => tray(`t${i + 1}`, `App ${i + 1}`, { attention: i + 1 === attention }));
}

test("at 1440 px at most four items sit inline; the rest are under »", async ({ page }) => {
  await open(page, bg(MEDIA, many(6)));
  await expect(items(page)).toHaveCount(4);
  await expect(more(page)).toBeVisible();
  await expect(more(page)).toHaveAttribute("aria-label", "3 more background items");
  await more(page).click();
  const list = page.getByRole("menu", { name: "More background items" });
  await expect(list.locator(".bg-row-label")).toHaveText(["App 4", "App 5", "App 6"]);
  // Four fit exactly, so nothing is hidden behind a button.
  await emit(page, bg(MEDIA, many(3)));
  await expect(items(page)).toHaveCount(4);
  await expect(more(page)).toHaveCount(0);
});

test("a narrower screen, or longer app menus, fit fewer", async ({ page }) => {
  await open(page, bg(MEDIA, many(5)));
  await expect(items(page)).toHaveCount(4);
  const before = await items(page).count();
  await resizeTo(page, 520);
  const at520 = await items(page).count();
  expect(at520).toBeLessThan(before);
  await resizeTo(page, 400);
  expect(await items(page).count()).toBeLessThanOrEqual(at520);
  // Whatever is not inline is in the list, so nothing is lost.
  const inline = await items(page).count();
  const label = await more(page).getAttribute("aria-label");
  expect(label).toBe(`${6 - inline} more background ${6 - inline === 1 ? "item" : "items"}`);
  await more(page).click();
  await expect(page.getByRole("menu", { name: "More background items" }).getByRole("menuitem")).toHaveCount(6 - inline);

  // At full width again, but the front app has a long menu bar.
  await page.setViewportSize({ width: 1440, height: 900 });
  await expect(items(page)).toHaveCount(4);
  const groups = Array.from({ length: 12 }, (_, i) => ({
    label: `A long menu name ${i}`,
    items: [{ id: `i${i}`, label: "Item", shortcut: null, enabled: true, checked: null, separator: false }],
  }));
  await resizeTo(page, 1000);
  const roomy = await items(page).count();
  await emit(page, { event: "app_menu", data: { app_id: "notes", groups } });
  await expect.poll(() => items(page).count()).toBeLessThan(roomy);
});

test("app menus that show up later get their room", async ({ page }) => {
  await open(page, bg(MEDIA, many(5)));
  // The bar has measured itself: only the menus can make it do so again.
  await resizeTo(page, 1000);
  await expect(items(page)).toHaveCount(4);
  const groups = Array.from({ length: 12 }, (_, i) => ({
    label: `A long menu name ${i}`,
    items: [{ id: `i${i}`, label: "Item", shortcut: null, enabled: true, checked: null, separator: false }],
  }));
  await emit(page, { event: "app_menu", data: { app_id: "notes", groups } });
  await expect.poll(() => items(page).count()).toBeLessThan(4);
});

test("an item that needs attention stays in the bar, and » says one does", async ({ page }) => {
  await open(page, bg(MEDIA, many(7, 7)));
  await expect(items(page)).toHaveCount(4);
  await expect(page.getByRole("button", { name: "App 7, needs attention" })).toBeVisible();
  await expect(page.getByRole("button", { name: "App 1", exact: true })).toBeVisible();
  // Another one needing attention that does not fit: » carries the dot.
  await emit(page, bg(MEDIA, many(7, 7).map((t) => (t.id === "t6" ? { ...t, attention: true } : t))));
  await emit(page, bg(MEDIA, many(12).map((t) => ({ ...t, attention: t.id === "t12" || t.id === "t11" || t.id === "t10" || t.id === "t9" || t.id === "t8" }))));
  await expect(more(page)).toHaveAttribute("aria-label", /needs attention/);
  await expect(more(page).locator('[data-part="bg-attention"]')).toHaveCount(1);
});

test("an item chosen from » opens under it", async ({ page }) => {
  const rows: TrayMenuRow[] = [
    { id: 9, label: "Hidden one's menu", separator: false, enabled: true, checked: null, heading: false, depth: 0 },
  ];
  await open(page, bg(MEDIA, many(6)), { background_tray_menu: { ok: { rows } }, background_tray_activate: { ok: { menu: true } } });
  await more(page).click();
  await page.getByRole("menuitem", { name: "App 6" }).click();
  await expect(page.getByRole("menu", { name: "App 6" })).toBeVisible();
});

test("items are keyboard reachable: Tab, arrows, Enter, Down, Escape", async ({ page }) => {
  const rows: TrayMenuRow[] = [
    { id: 1, label: "First", separator: false, enabled: true, checked: null, heading: false, depth: 0 },
    { id: 2, label: "Second", separator: false, enabled: true, checked: null, heading: false, depth: 0 },
  ];
  await open(page, bg(MEDIA, [tray("t1", "Nextcloud"), tray("t2", "Telegram")]), {
    background_tray_menu: { ok: { rows } },
  });
  const note = page.locator('[data-part="bg-media"]');
  const nc = page.getByRole("button", { name: "Nextcloud" });
  const tg = page.getByRole("button", { name: "Telegram" });
  await note.focus();
  await page.keyboard.press("ArrowRight");
  await expect(nc).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(tg).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(tg).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(nc).toBeFocused();

  // Down opens the item's menu with focus on its first row; Up and Down
  // move; Escape closes it and gives focus back to the item.
  await page.keyboard.press("ArrowDown");
  const first = page.getByRole("menuitem", { name: "First" });
  const second = page.getByRole("menuitem", { name: "Second" });
  await expect(first).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(second).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(first).toBeFocused();
  await page.keyboard.press("End");
  await expect(second).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(popover(page)).toBeHidden();
  await expect(nc).toBeFocused();

  // The player: Enter opens its controls, focus on the first button.
  await note.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("button", { name: "Previous track" })).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByRole("button", { name: "Pause" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(note).toBeFocused();
});

test("Tab goes through the items in order, and back", async ({ page }) => {
  await open(page, bg(MEDIA, [tray("t1", "Nextcloud")]));
  const note = page.locator('[data-part="bg-media"]');
  await note.focus();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Nextcloud" })).toBeFocused();
  await page.keyboard.press("Shift+Tab");
  await expect(note).toBeFocused();
});

test("the overflow list is keyboard reachable too", async ({ page }) => {
  await open(page, bg(MEDIA, many(6)));
  await more(page).focus();
  await page.keyboard.press("Enter");
  const list = page.getByRole("menu", { name: "More background items" });
  await expect(list.getByRole("menuitem").first()).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect(list.getByRole("menuitem").nth(1)).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(more(page)).toBeFocused();
});

test("only the host's own icon addresses are loaded", async ({ page }) => {
  const requested: string[] = [];
  page.on("request", (r) => requested.push(r.url()));
  await open(
    page,
    bg(null, [
      tray("t1", "Evil", { icon: "https://example.invalid/steal.png" }),
      tray("t2", "Path", { icon: "../../etc/passwd" }),
      tray("t3", "Fine", { icon: "bgicon/0123456789abcdef.png" }),
    ]),
  );
  await expect(items(page)).toHaveCount(3);
  expect(requested.some((u) => u.includes("example.invalid") || u.includes("passwd"))).toBe(false);
  // The first two show the title's letter instead.
  await expect(page.getByRole("button", { name: "Evil" }).locator(".bg-letter")).toHaveText("E");
  await expect(page.getByRole("button", { name: "Path" }).locator(".bg-letter")).toHaveText("P");
  // The third is asked for under the page's own address.
  expect(requested.some((u) => u.endsWith("/menubar/bgicon/0123456789abcdef.png"))).toBe(true);
});

test("an item's letter is a whole letter, with its vowel sign", async ({ page }) => {
  // நிலா starts with ந and the vowel sign ி: one letter, two code points.
  await open(page, bg(null, [tray("t1", "நிலா")]));
  await expect(page.getByRole("button", { name: "நிலா" }).locator(".bg-letter")).toHaveText("நி");
});

test("the bar with background items and an open popover has no accessibility violations", async ({ page }) => {
  await open(page, bg(MEDIA, [tray("t1", "Nextcloud", { attention: true }), tray("t2", "Telegram")]));
  const serious = async () =>
    (await new AxeBuilder({ page }).analyze()).violations
      .filter((v) => v.impact === "serious" || v.impact === "critical")
      .map((v) => v.id);
  expect(await serious()).toEqual([]);
  await page.locator('[data-part="bg-media"]').click();
  await expect(popover(page)).toBeVisible();
  expect(await serious()).toEqual([]);
});

test("the bar with background items looks as designed", async ({ page }) => {
  await open(page, bg(MEDIA, [tray("t1", "Nextcloud", { attention: true }), tray("t2", "Telegram"), tray("t3", "Discord"), tray("t4", "VPN"), tray("t5", "Sync")]));
  await expect(more(page)).toBeVisible();
  await expect(page.locator(".bar")).toHaveScreenshot("menubar-background.png");
});

test("the player's popover looks as designed", async ({ page }) => {
  await open(page, bg(MEDIA, [tray("t1", "Nextcloud")]));
  await page.locator('[data-part="bg-media"]').click();
  await expect(popover(page)).toBeVisible();
  await expect(popover(page)).toHaveScreenshot("menubar-media.png");
});
