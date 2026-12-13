// Playwright for the phone app. Chromium with a phone-sized screen.
//   screens.spec.ts  the screens on made-up state, with goldens in tests/goldens/
//   e2e.spec.ts      the real app in a browser against the real relay and
//                    pikko-linkd (needs cargo; see tests/interop/rig.ts)
// Goldens are drawn with the bundled fonts, so they do not depend on the
// machine's fonts; a small tolerance absorbs anti-aliasing between operating
// systems. Update them with `npx playwright test screens --update-snapshots`.
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "tests",
  testMatch: ["screens/*.spec.ts", "e2e/*.spec.ts"],
  globalSetup: "./tests/global-setup.ts",
  snapshotPathTemplate: "{testDir}/goldens/{arg}{ext}",
  forbidOnly: true,
  reporter: "list",
  workers: 1,
  timeout: 90_000,
  webServer: {
    command: "node tests/serve.mjs",
    // The server starts before the global setup builds dist/, so it answers /ready on its own.
    url: "http://127.0.0.1:4173/ready",
    reuseExistingServer: false,
  },
  use: {
    baseURL: "http://127.0.0.1:4173",
    browserName: "chromium",
    viewport: { width: 390, height: 844 },
    deviceScaleFactor: 2,
    isMobile: true,
    hasTouch: true,
    colorScheme: "dark",
    reducedMotion: "reduce",
  },
  expect: {
    toHaveScreenshot: { animations: "disabled", caret: "hide", maxDiffPixelRatio: 0.02, threshold: 0.25 },
  },
});
