import { rmSync } from "node:fs";
import { fileURLToPath } from "node:url";

// Everything here is ignored by Git and recreated by the next build.
for (const directory of [
  "dist",
  "primula-remote/remote-dist",
  "primula-remote/target",
  "src-tauri/binaries",
  "src-tauri/target",
]) {
  console.log(`Removing ${directory}`);
  rmSync(fileURLToPath(new URL(`../${directory}`, import.meta.url)), { recursive: true, force: true });
}
