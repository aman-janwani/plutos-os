// The built-in apps' drawn icons (AppIcon): the dock and the Apps grid show
// them by desktop id, the command bar by a built-in app's name; any other app
// keeps its letter tile. Several icons on one page never share an id.
import { expect, test, type Page } from "@playwright/test";
import type { AppGridItem } from "../src/gen/AppGridItem";
import type { Event } from "../src/gen/Event";
import { emit, mount } from "./harness";

const BUILTIN = ["Files", "Office", "Notes", "Photos", "Music", "Viewer", "Calculator", "Terminal", "Settings"];
const STORE = { id: "org.pikkoos.AppStore.desktop", name: "App store" };

function dockApp(desktop_id: string, name: string, windows: number[] = []) {
  return { desktop_id, name, detail: null, windows, active_window: null };
}

const DOCK: Event = {
  event: "dock",
  data: {
    pinned: [
      dockApp("org.pikkoos.Files.desktop", "Files", [2]),
      dockApp("org.pikkoos.Office.desktop", "Office"),
      // An old pin of Docs still draws Office's icon, not the old document.
      dockApp("org.pikkoos.Sheets.desktop", "Sheets"),
      dockApp("org.pikkoos.Photos.desktop", "Photos"),
      dockApp("org.pikkoos.Music.desktop", "Music"),
      dockApp("org.pikkoos.Terminal.desktop", "Terminal"),
      dockApp(STORE.id, STORE.name),
      // Someone else's app named like a built-in one keeps its letter.
      dockApp("org.gnome.Nautilus.desktop", "Files"),
    ],
    running: [dockApp("firefox_firefox.desktop", "Firefox", [5])],
  },
};

const GRID: Event = {
  event: "apps_grid",
  data: {
    builtin: [...BUILTIN.map((n) => ({ id: `org.pikkoos.${n}.desktop`, name: n })), STORE]
      .sort((a, b) => a.name.localeCompare(b.name))
      .map((a): AppGridItem => ({ desktop_id: a.id, name: a.name, pinned: a.name === "Files", kind: "builtin" })),
    made: [],
    web: [],
    can_make: false,
    store: true,
  },
};

/** Every id on the page, and how many are repeated. */
async function duplicateIds(page: Page) {
  return page.evaluate(() => {
    const ids = [...document.querySelectorAll("[id]")].map((e) => e.id);
    return ids.length - new Set(ids).size;
  });
}

/** Whether every drawn icon's references point inside its own <svg>. */
async function refsStayInside(page: Page) {
  return page.evaluate(() =>
    [...document.querySelectorAll(".art > svg")].every((svg) =>
      [...svg.querySelectorAll("*")].every((el) =>
        [...el.attributes].every((a) => {
          const m = /url\(#([\w-]+)\)/.exec(a.value) ?? (a.name === "href" ? /^#([\w-]+)$/.exec(a.value) : null);
          return !m || svg.querySelector(`[id="${m[1]}"]`) !== null;
        }),
      ),
    ),
  );
}

/** Whether every colour in the icons is still a colour (only ids get the
 * per-icon prefix). */
async function coloursIntact(page: Page) {
  return page.evaluate(() =>
    [...document.querySelectorAll(".art > svg *")].every((el) =>
      ["fill", "stroke", "stop-color", "flood-color"].every((n) => {
        const v = el.getAttribute(n);
        return v === null || !v.startsWith("#") || /^#[0-9A-Fa-f]{3,8}$/.test(v);
      }),
    ),
  );
}

test("dock: built-in apps show their drawn icons, others their letter", async ({ page }) => {
  await mount(page, "dock", [DOCK]);
  const apps = page.locator("ul.apps .app");
  await expect(apps).toHaveCount(9);
  await expect(page.locator("ul.apps .tile.art > svg")).toHaveCount(7);
  // GNOME's Files and Firefox are not Pikko's: letter tiles.
  await expect(apps.nth(7).locator(".tile")).toHaveText("F");
  await expect(apps.nth(8).locator(".tile")).toHaveText("F");
  // The art is decoration: the button keeps its name.
  await expect(apps.first()).toHaveAccessibleName("Files, open");
  expect(await duplicateIds(page)).toBe(0);
  expect(await refsStayInside(page)).toBe(true);
  expect(await coloursIntact(page)).toBe(true);
  await expect(page.locator("ul.apps")).toHaveScreenshot("appicons-dock.png");
});

test("Apps grid: every built-in app has its drawn icon", async ({ page }) => {
  await mount(page, "appsgrid", [GRID]);
  await expect(page.locator(".grid .cell")).toHaveCount(10);
  await expect(page.locator(".grid .icon.art > svg")).toHaveCount(10);
  expect(await duplicateIds(page)).toBe(0);
  expect(await refsStayInside(page)).toBe(true);
  expect(await coloursIntact(page)).toBe(true);
  await expect(page.locator(".grid").first()).toHaveScreenshot("appicons-grid.png");
});

test("Apps grid: the ready-made web apps have Plutos's own drawings, under From the web", async ({ page }) => {
  const web = [
    ["GitHub", "GitHub"],
    ["Gmail", "Gmail"],
    ["GoogleCalendar", "Google Calendar"],
    ["GoogleDrive", "Google Drive"],
    ["Wikipedia", "Wikipedia"],
    ["YouTube", "YouTube"],
  ].map(([part, name]): AppGridItem => ({ desktop_id: `org.pikkoos.WebApp.${part}.desktop`, name: name!, pinned: false, kind: "web" }));
  await mount(page, "appsgrid", [{ event: "apps_grid", data: { builtin: [], made: [], web, can_make: false, store: true } }]);
  const group = page.getByRole("region", { name: "From the web" });
  await expect(group.locator(".cell")).toHaveCount(web.length);
  await expect(group.locator(".icon.art > svg")).toHaveCount(web.length);
  expect(await duplicateIds(page)).toBe(0);
  expect(await coloursIntact(page)).toBe(true);
  await expect(group.locator(".grid")).toHaveScreenshot("appicons-web.png");
});

test("command bar: app results and windows of built-in apps show the icon", async ({ page }) => {
  await mount(page, "cmdbar", [{ event: "results", data: { query_id: 0, groups: [] } }]);
  await page.getByRole("combobox", { name: "Search" }).fill("s");
  await emit(page, {
    event: "results",
    data: {
      query_id: 3,
      groups: [
        {
          kind: "apps",
          items: ["Settings", "Office", "Docs", "Something Else"].map((title) => ({
            token: `t-${title}`,
            title,
            detail: "App",
            open_with: [],
            copyable: false,
            pinnable: true,
          })),
        },
      ],
    },
  });
  await expect(page.getByRole("option")).toHaveCount(4);
  await expect(page.getByRole("option").locator(".tile.art > svg")).toHaveCount(2);
  // The old names are no longer built-in apps: no old drawing, just a letter.
  await expect(page.getByRole("option").nth(2).locator(".tile")).toHaveText("D");
  await expect(page.getByRole("option").nth(3).locator(".tile")).toHaveText("S");
  expect(await duplicateIds(page)).toBe(0);
  await expect(page.getByRole("listbox")).toHaveScreenshot("appicons-cmdbar.png");
});
