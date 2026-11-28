import { defineConfig } from "vitest/config";
import { fileURLToPath } from "node:url";

const rootDir = fileURLToPath(new URL(".", import.meta.url));

export default defineConfig({
  test: {
    environment: "node",
    globals: true,
    include: ["tests/**/*.test.ts", "tests/**/*.test.tsx"],
    // Every dictionary up front (the app loads all but the build default on demand).
    setupFiles: ["./tests/setup/dictionaries.ts"]
  },
  resolve: {
    alias: {
      "@": rootDir
    }
  }
});
