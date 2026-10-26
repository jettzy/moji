import { defineConfig } from "vite";
import { fileURLToPath } from "node:url";

// Точка входа — src/index.html. primitives/ и serega/ лежат в корне проекта, выше rust-app/.
const projectRoot = fileURLToPath(new URL("..", import.meta.url));

export default defineConfig({
  root: "src",
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    fs: { allow: [projectRoot] },
  },
  build: {
    outDir: "../dist",
    emptyOutDir: true,
  },
});
