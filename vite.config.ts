import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;

function serveKuromojiDictionaries(directory: string) {
  return (
    request: import("node:http").IncomingMessage,
    response: import("node:http").ServerResponse,
    next: (error?: unknown) => void,
  ) => {
    const pathname = new URL(request.url ?? "/", "http://localhost").pathname;
    const prefix = "/kuromoji-dict/";
    const filename = pathname.startsWith(prefix) ? pathname.slice(prefix.length) : "";
    if (!/^[\w.-]+\.dat\.gz$/.test(filename)) {
      next();
      return;
    }

    void readFile(path.join(directory, filename)).then(
      (content) => {
        response.statusCode = 200;
        response.setHeader("Content-Type", "application/octet-stream");
        response.setHeader("Content-Length", content.length);
        response.end(content);
      },
      (error: unknown) => {
        if (error instanceof Error && "code" in error && error.code === "ENOENT") {
          response.statusCode = 404;
          response.end();
          return;
        }
        next(error);
      },
    );
  };
}

// https://vite.dev/config/
export default defineConfig(() => ({
  plugins: [
    react(),
    tailwindcss(),
    {
      name: "kuromoji-dictionary-assets",
      configureServer(server) {
        server.middlewares.use(serveKuromojiDictionaries(path.join(server.config.publicDir, "kuromoji-dict")));
      },
      configurePreviewServer(server) {
        server.middlewares.use(
          serveKuromojiDictionaries(path.resolve(server.config.root, server.config.build.outDir, "kuromoji-dict")),
        );
      },
    },
  ],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
      path: "path-browserify",
      "zlibjs/bin/gunzip.min.js": fileURLToPath(new URL("./src/features/search/gunzipShim.cjs", import.meta.url)),
    },
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore Rust sources and build outputs
      ignored: ["**/src-tauri/**", "**/primula-remote/target/**"],
    },
  },
}));
