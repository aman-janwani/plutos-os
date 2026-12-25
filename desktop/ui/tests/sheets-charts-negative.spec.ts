// Charts draw a negative number below the zero line, and a chart with only
// positive numbers looks as it did.
import { expect, test, type FrameLocator, type Page } from "@playwright/test";
import { appCalls, mountApp } from "./harness";

const BOOK = { name: "Untitled", saved: false, dirty: false, sheets: [{ name: "Sheet1", rows: 100, cols: 26 }] };
const series = (values: number[]) => [{ name: "Sales", values, labels: values.map((_, i) => `L${i + 1}`) }];

async function chartsOf(page: Page, charts: unknown[]): Promise<FrameLocator> {
  await mountApp(page, "office", {
    replies: { office_recent: { files: [] }, sheets_current: { open: false }, sheets_new: BOOK, sheets_charts: { charts } },
  });
  await expect.poll(async () => (await appCalls(page)).some((c) => c.call === "office_dirty")).toBe(true);
  await page.getByRole("button", { name: "New spreadsheet", exact: true }).click();
  const frame = page.frameLocator('iframe[title^="Spreadsheet"]');
  await expect(frame.getByText("Opening…")).toHaveCount(0);
  await frame.getByRole("button", { name: "Charts", exact: true }).click();
  return frame;
}

const box = async (rect: ReturnType<FrameLocator["locator"]>) => ({
  y: Number(await rect.getAttribute("y")),
  h: Number(await rect.getAttribute("height")),
});

test("Bar chart: a negative number is drawn below the zero line", async ({ page }) => {
  const frame = await chartsOf(page, [{ kind: "bar", title: "Swing", anchor: [0, 3], series: series([50, -50, 25]) }]);
  const svg = frame.getByRole("img", { name: "bar chart: Swing" });
  const zero = svg.locator('[data-part="zero"]');
  await expect(zero).toHaveCount(1);
  const zy = Number(await zero.getAttribute("y1"));
  const [up, down] = [await box(svg.locator("rect").nth(0)), await box(svg.locator("rect").nth(1))];
  expect(up.y + up.h).toBeCloseTo(zy, 1); // 50 stands on the line
  expect(down.y).toBeCloseTo(zy, 1); // -50 hangs from it
  expect(down.h).toBeCloseTo(up.h, 1); // as long as 50
});

test("Line chart: a negative number is below the zero line", async ({ page }) => {
  const frame = await chartsOf(page, [{ kind: "line", title: "Trend", anchor: [0, 3], series: series([50, -50]) }]);
  const svg = frame.getByRole("img", { name: "line chart: Trend" });
  const zy = Number(await svg.locator('[data-part="zero"]').getAttribute("y1"));
  const pts = ((await svg.locator("polyline").getAttribute("points")) ?? "").split(" ").map((p) => Number(p.split(",")[1]));
  expect(pts[0]).toBeLessThan(zy);
  expect(pts[1]).toBeGreaterThan(zy);
});

test("Bar chart: only positive numbers look as before, with no zero line", async ({ page }) => {
  const frame = await chartsOf(page, [{ kind: "bar", title: "Plain", anchor: [0, 3], series: series([10, 20]) }]);
  const svg = frame.getByRole("img", { name: "bar chart: Plain" });
  await expect(svg.locator('[data-part="zero"]')).toHaveCount(0);
  const [a, b] = [await box(svg.locator("rect").nth(0)), await box(svg.locator("rect").nth(1))];
  expect(a.y + a.h).toBeCloseTo(156, 1);
  expect(b.y + b.h).toBeCloseTo(156, 1);
  expect(a.h).toBeCloseTo(66, 1);
  expect(b.h).toBeCloseTo(132, 1);
});
