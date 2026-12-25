// Command bar: an empty search is announced as "No results." by a status
// region that is always on the page (#348).
import { expect, test, type Page } from "@playwright/test";
import type { Event } from "../src/gen/Event";
import type { ResultGroup } from "../src/gen/ResultGroup";
import { emit, mount } from "./harness";

const GROUPS: ResultGroup[] = [
  {
    kind: "apps",
    items: [
      { token: "t-app", title: "TestApp", detail: "Application", open_with: [], copyable: false, pinnable: true },
      { token: "t-edit", title: "Text Editor", detail: "Application", open_with: [], copyable: false, pinnable: false },
    ],
  },
];

function results(groups: ResultGroup[], queryId = 3): Event {
  return { event: "results", data: { query_id: queryId, groups } };
}

const field = (page: Page) => page.getByRole("combobox", { name: "Search" });

test("an empty search is announced as No results, and the announcement goes with results", async ({ page }) => {
  await mount(page, "cmdbar", [results([], 0)]);
  // The region is on the page before anything is typed, so a screen reader
  // hears what is put in it later.
  const found = page.locator('[role="status"].found');
  await expect(found).toHaveCount(1);
  await expect(found).toHaveText("");
  await field(page).fill("zzz");
  await emit(page, results([]));
  await expect(found).toHaveText("No results.");
  await field(page).fill("te");
  await emit(page, results(GROUPS, 4));
  await expect(page.getByRole("option")).toHaveCount(2);
  await expect(found).toHaveText("");
});
