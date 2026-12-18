// Playwright for the shell's surfaces, run in the UI image:
//   desktop/docker/ui-run.sh npx playwright test [name]
// WebKit, like the shell. tests/harness.ts serves the built dist/ (rebuilt
// once by the global setup) with the shell's CSP and a mock bridge.
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "tests",
  globalSetup: "./tests/global-setup.ts",
  // Goldens sit next to the tests by name: tests/goldens/menubar.png.
  snapshotPathTemplate: "{testDir}/goldens/{arg}{ext}",
  forbidOnly: true,
  reporter: "list",
  use: {
    browserName: "webkit",
    viewport: { width: 1440, height: 900 },
    deviceScaleFactor: 1,
    colorScheme: "dark",
    reducedMotion: "no-preference",
  },
  expect: {
    // A full-size photo behind glass takes about a second a picture on a busy computer.
    timeout: 10_000,
    toHaveScreenshot: { animations: "disabled", caret: "hide", maxDiffPixelRatio: 0.002 },
  },
});
