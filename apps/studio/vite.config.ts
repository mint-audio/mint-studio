import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";
import { dockviewThemes } from "./tools/dockviewThemes.ts";

export default defineConfig({
  plugins: [react(), dockviewThemes()],
  clearScreen: false,
  resolve: { preserveSymlinks: true },
  server: { port: 1420, strictPort: true, fs: { allow: ["../.."] } },
  build: {
    target: "es2022",
    sourcemap: false,
    rolldownOptions: {
      output: {
        // The libraries change less often than the app, so their chunks stay cached across app updates, and no chunk passes Vite's
        // 500 kB warning. Sheets and the mock bridges already load on first use (dynamic imports).
        codeSplitting: {
          groups: [
            { name: "react", test: /node_modules[\\/](react|react-dom|scheduler)[\\/]/ },
            { name: "dockview", test: /node_modules[\\/]dockview(-core|-react)?[\\/]/ },
            // Each docked panel's own code in a chunk of its name ("panel-library"), loaded at startup with the rest so no panel shows empty
            // while its code arrives. Only modules the entry loads (`$initial`): a sheet's code stays in its on-demand chunk.
            {
              name: (id: string) => {
                const panel = /[\\/]src[\\/]panels[\\/]([\w-]+)[\\/]/.exec(id)?.[1];
                return panel ? `panel-${panel}` : null;
              },
              tags: ["$initial"],
              debugName: "panels",
            },
          ],
        },
      },
    },
  },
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
