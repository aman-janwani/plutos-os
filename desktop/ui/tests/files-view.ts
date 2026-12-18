// What Files shows in its drawing (board PvFiles, the "Files window"), for its
// tests: a Documents folder in a list, a file chosen, a USB drive, the Bin.
import type { Page } from "@playwright/test";
import type { JobEnd } from "../src/gen/apps/JobEnd";
import type { JobView } from "../src/gen/apps/JobView";
import { emitApp, type MockFs } from "./harness";

const HOME = "c0000000000000000000000000000001";
export const DOCUMENTS = "c0000000000000000000000000000002";
const DOWNLOADS = "c0000000000000000000000000000003";
const PICTURES = "c0000000000000000000000000000004";
const BAKERY = "c0000000000000000000000000000005";
const TAXES = "c0000000000000000000000000000006";
const USB = "c0000000000000000000000000000007";
export const TRIP = "c0000000000000000000000000000008";
const MADE = "c0000000000000000000000000000009";

const IN_DOCUMENTS = [
  "Bakery plan.docx",
  "Holiday budget 2027.xlsx",
  "March orders.xlsx",
  "Rental contract 2026.docx",
  "Menu, winter.pdf",
  "Letter to landlord.docx",
];

export function filesView(): MockFs {
  return {
    places: [
      { id: "home", label: "Home", token: HOME },
      { id: "documents", label: "Documents", token: DOCUMENTS },
      { id: "downloads", label: "Downloads", token: DOWNLOADS },
      { id: "pictures", label: "Pictures", token: PICTURES },
    ],
    items: [
      { token: HOME, name: "Home", parent: null, is_dir: true },
      { token: DOCUMENTS, name: "Documents", parent: HOME, is_dir: true },
      { token: DOWNLOADS, name: "Downloads", parent: HOME, is_dir: true },
      { token: PICTURES, name: "Pictures", parent: HOME, is_dir: true },
      { token: TRIP, name: "Goa trip.zip", parent: HOME, is_dir: false },
      { token: BAKERY, name: "Bakery", parent: DOCUMENTS, is_dir: true },
      { token: TAXES, name: "Taxes 2026", parent: DOCUMENTS, is_dir: true },
      ...IN_DOCUMENTS.map((name, i) => ({ token: `c00000000000000000000000000001${String(i).padStart(2, "0")}`, name, parent: DOCUMENTS, is_dir: false })),
    ],
    bin: [{ token: "c0000000000000000000000000000200", name: "Old notes.txt", parent: HOME, is_dir: false }],
    opened: [],
    drives: [{ label: "USB drive", token: USB, mounted: true, removable: true, network: false }],
    zips: {
      [TRIP]: {
        inside: {
          files: 120,
          folders: 3,
          size: 486_000_000,
          names: ["Beach at sunrise.jpg", "Boat ride.mp4", "Hotel booking.pdf", "Old Goa church.jpg", "Spice farm.jpg"],
        },
      },
    },
  };
}

/** The drawing: Documents, as a list, with Bakery plan.docx chosen. */
export async function showDocuments(page: Page) {
  await page.getByRole("navigation", { name: "Places" }).getByRole("button", { name: "Documents", exact: true }).click();
  await page.getByRole("button", { name: "List", exact: true }).click();
  await page.getByRole("option", { name: "Bakery plan.docx," }).click();
}

/** Home with Goa trip.zip chosen, one zip coming out and one that is done. */
export async function showZipLines(page: Page) {
  await page.getByRole("option", { name: "Goa trip.zip," }).click();
  const running: JobView = { job: 2, state: "running", title: "Extracting Goa trip.zip", files: 42, of: 120, percent: 35 };
  const ready: JobEnd = {
    job: 1,
    message: "Photos 2025 is ready.",
    undoable: true,
    made: { token: MADE, name: "Photos 2025", kind: "folder", size: 0, modified: 1_700_000_000, is_dir: true, hidden: false, link_outside: false },
    place: HOME,
    rename: false,
  };
  await page.evaluate(
    ([jobs, ended]) => {
      const fs = window.__mockApp!.fs!;
      fs.jobs = jobs;
      fs.ended = ended;
      for (const { made, place } of ended) {
        if (made) fs.items.push({ token: made.token, name: made.name, parent: place, is_dir: made.is_dir });
      }
    },
    [[running], [ready]] as const,
  );
  await emitApp(page, { event: "files_jobs", data: null });
}
