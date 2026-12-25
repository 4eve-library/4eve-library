import path from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

const here = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  resolve: {
    alias: [
      { find: /^@4eve\/i18n\/format$/, replacement: path.join(here, "../../packages/i18n/src/format.ts") },
      { find: /^@4eve\/i18n$/, replacement: path.join(here, "../../packages/i18n/src/index.ts") },
      { find: /^@\//, replacement: `${here}/` },
    ],
  },
  test: {
    environment: "jsdom",
    include: ["tests/**/*.test.ts"],
  },
});
