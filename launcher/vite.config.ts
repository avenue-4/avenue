import { defineConfig } from "vite";
import preact from "@preact/preset-vite";
import tailwindcss from "@tailwindcss/vite";

// The Avenue registry (`website/`, FastAPI) sends no CORS headers, so the browser preview reaches it through
// this same-origin proxy: `/__registry/api/v1/mods` -> `${AVENUE_REGISTRY_URL}/api/v1/mods`. Inside Tauri the
// Rust backend (`src-tauri/src/registry.rs`) talks to the registry directly and the proxy is unused.
const registry = process.env.AVENUE_REGISTRY_URL || "http://127.0.0.1:8000";
const host = process.env.TAURI_DEV_HOST;
const proxy = {
  "/__registry": { target: registry, changeOrigin: true, rewrite: (p: string) => p.replace(/^\/__registry/, "") },
};

export default defineConfig({
  plugins: [preact(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
    proxy,
  },
  preview: { port: 4173, strictPort: true, proxy },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
  },
});
