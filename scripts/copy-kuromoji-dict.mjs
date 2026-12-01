import { copyFile, mkdir, readdir } from "node:fs/promises";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const analyzerEntry = require.resolve("kuroshiro-analyzer-kuromoji");
const analyzerRequire = createRequire(analyzerEntry);
const kuromojiPackage = analyzerRequire.resolve("kuromoji/package.json");
const source = path.join(path.dirname(kuromojiPackage), "dict");
const gunzip = analyzerRequire.resolve("zlibjs/bin/gunzip.min.js");
const projectRoot = fileURLToPath(new URL("../", import.meta.url));
const target = path.join(projectRoot, "public", "kuromoji-dict");

await mkdir(target, { recursive: true });
await copyFile(gunzip, path.join(target, "gunzip.min.js"));
for (const name of await readdir(source)) {
  if (name.endsWith(".dat.gz")) {
    await copyFile(path.join(source, name), path.join(target, name));
  }
}
