import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";
import { dockviewThemes } from "./tools/dockviewThemes";

export default defineConfig({
  plugins: [react(), dockviewThemes()],
  clearScreen: false,
  resolve: { preserveSymlinks: true },
  server: { port: 1420, strictPort: true, fs: { allow: ["../.."] } },
  build: { target: "es2022", sourcemap: false },
  // The workspace's own packages are source, not prebuilt dependencies: pre-bundling them would serve a stale copy after an edit.
  optimizeDeps: { exclude: ["@mint-studio/ui", "@mint-studio/theme"] },
  test: {
    environment: "jsdom",
    // One jsdom per worker, a fresh context per file: environment setup stops dominating the run and loaded workers stop timing out.
    pool: "vmThreads",
    globals: true,
    setupFiles: ["./src/test-setup.ts"],
    include: ["src/**/*.test.{ts,tsx}", "tools/**/*.test.ts", "../../packages/*/src/**/*.test.{ts,tsx}"],
    server: { deps: { inline: [/@mint-studio\//] } },
  },
});
