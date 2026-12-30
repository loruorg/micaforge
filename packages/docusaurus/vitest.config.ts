import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

// The SDK's source, so no build step is needed first.
export default defineConfig({
  resolve: { alias: { "@micaforge/sdk/tag": fileURLToPath(new URL("../sdk/src/tag.ts", import.meta.url)) } },
  test: { include: ["src/**/*.test.ts"] },
});
