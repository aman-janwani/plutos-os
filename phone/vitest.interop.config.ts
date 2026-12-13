import { defineConfig } from "vitest/config";

// The interop test starts the real pikko-linkd and the real plutos-relay.
export default defineConfig({
  test: {
    include: ["tests/interop/**/*.test.ts"],
    environment: "node",
    testTimeout: 60_000,
    hookTimeout: 600_000, // the first run may compile the relay and the link
    fileParallelism: false,
  },
});
