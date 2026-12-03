import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

export default defineConfig({
  plugins: [
    react(),
    {
      name: "remote-icons",
      generateBundle() {
        this.emitFile({
          type: "asset",
          fileName: "remote-icon-512.png",
          source: readFileSync(resolve("src-tauri/icons/icon.png")),
        });
      },
    },
  ],
  publicDir: "src/features/remote/public",
  build: {
    outDir: "primula-remote/remote-dist",
    emptyOutDir: true,
    cssCodeSplit: false,
    rollupOptions: {
      input: resolve("remote.html"),
      output: {
        entryFileNames: "remote.js",
        assetFileNames: "remote.[ext]",
      },
    },
  },
});
