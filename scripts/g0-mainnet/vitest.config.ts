import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: ["test/**/*.test.ts"],
    environment: "node",
    // Every test is offline: fixtures are recorded files, the network is never touched.
    testTimeout: 10_000,
  },
});
