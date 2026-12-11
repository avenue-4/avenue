// Builds the frontend tests (`tests/*.test.ts`) for Node: each test file becomes one ES module that `node --test`
// runs (`pnpm test`). The app's own code is bundled as the app is; packages are loaded from node_modules, except
// `@avenue/ui`, which ships TypeScript sources and is bundled with the app's code.

import { readdirSync } from "node:fs";

import preact from "@preact/preset-vite";
import { defineConfig } from "vite";

const tests = readdirSync("tests").filter((f) => f.endsWith(".test.ts"));

export default defineConfig({
  plugins: [preact()],
  logLevel: "warn",
  publicDir: false,
  ssr: { noExternal: ["@avenue/ui"] },
  build: {
    ssr: true,
    target: "node22",
    outDir: "test-build",
    emptyOutDir: true,
    rollupOptions: {
      input: Object.fromEntries(tests.map((f) => [f.replace(/\.ts$/, ""), `tests/${f}`])),
      output: { format: "es", entryFileNames: "[name].mjs", chunkFileNames: "[name]-[hash].mjs" },
    },
  },
});
