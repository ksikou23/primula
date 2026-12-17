import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "node:path";

export default defineConfig({
  plugins: [react()],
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
