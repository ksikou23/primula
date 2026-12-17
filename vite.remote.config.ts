import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

export default defineConfig({
  plugins: [
    react(),
    {
      // Embedded in the page, as the server serves only a fixed set of files.
      name: "remote-favicon",
      transformIndexHtml() {
        const icon = readFileSync(resolve("src-tauri/icons/icon-small.svg")).toString("base64");
        return [
          {
            tag: "link",
            attrs: { rel: "icon", type: "image/svg+xml", href: `data:image/svg+xml;base64,${icon}` },
            injectTo: "head",
          },
        ];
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
