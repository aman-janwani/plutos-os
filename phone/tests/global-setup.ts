import { execFileSync } from "node:child_process";

// Builds dist/ once, with the test page.
export default function setup() {
  execFileSync("node", ["build.mjs"], { stdio: "inherit", env: { ...process.env, PLUTOS_PHONE_TEST: "1" } });
}
