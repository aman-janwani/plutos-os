// The stores' limits for listing text (checked 17 December 2026):
// https://developer.apple.com/help/app-store-connect/reference/app-information/platform-version-information
// https://support.google.com/googleplay/android-developer/answer/9859152
import { readFileSync } from "node:fs";
import { join } from "node:path";

const text = (f: string) => readFileSync(join(__dirname, "../../store", f), "utf8").trim();

it.each([
  ["ios/name.txt", 30],
  ["ios/subtitle.txt", 30],
  ["ios/promotional-text.txt", 170],
  ["ios/description.txt", 4000],
  ["android/title.txt", 30],
  ["android/short-description.txt", 80],
  ["android/full-description.txt", 4000],
])("%s is at most %i characters", (f, max) => {
  expect(text(f).length).toBeGreaterThan(1);
  expect(text(f).length).toBeLessThanOrEqual(max);
});

it.each([
  ["ios/keywords.txt", 100],
  ["ios/review-notes.txt", 4000],
])("%s is at most %i bytes", (f, max) => expect(Buffer.byteLength(text(f))).toBeLessThanOrEqual(max));

it("doesn't name another phone system in either store's listing", () => {
  expect(text("ios/description.txt") + text("ios/promotional-text.txt") + text("ios/keywords.txt") + text("ios/review-notes.txt")).not.toMatch(/android|google/i);
  expect(text("android/full-description.txt") + text("android/short-description.txt")).not.toMatch(/iphone|ios\b|apple/i);
});
