import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

const src = (path: string) => fileURLToPath(new URL(path, import.meta.url));

// The SDKs' sources, so no build step is needed first.
export default defineConfig({
  resolve: { alias: { "@micaforge/sdk/tag": src("../sdk/src/tag.ts"), "@micaforge/sdk-server": src("../sdk-server/src/index.ts") } },
  test: { include: ["src/**/*.test.ts"] },
});
