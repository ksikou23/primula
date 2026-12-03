import { execFileSync } from "node:child_process";
import { existsSync } from "node:fs";
import { mkdir, readdir, readFile, realpath, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const projectRoot = fileURLToPath(new URL("../", import.meta.url));
const target = path.join(projectRoot, "public", "third-party-notices.txt");
const noticeFilePattern = /^(licen[cs]e|copying|notice|copyright)([.\-_].*)?$/i;

async function readNoticeFiles(directory) {
  const entries = await readdir(directory, { withFileTypes: true });
  const names = entries
    .filter((entry) => entry.isFile() && noticeFilePattern.test(entry.name))
    .map((entry) => entry.name)
    .sort();
  const texts = [];
  for (const name of names) {
    const text = (await readFile(path.join(directory, name), "utf8")).replace(/\r\n?/g, "\n").trim();
    if (text) {
      texts.push(text);
    }
  }
  return texts;
}

function npmLicense(manifest) {
  if (typeof manifest.license === "string") {
    return manifest.license;
  }
  if (manifest.license?.type) {
    return manifest.license.type;
  }
  if (Array.isArray(manifest.licenses)) {
    return manifest.licenses.map((license) => license.type ?? license).join(" OR ");
  }
  return "UNKNOWN";
}

function findNodeModule(fromDirectory, name) {
  let directory = fromDirectory;
  while (true) {
    if (path.basename(directory) !== "node_modules") {
      const candidate = path.join(directory, "node_modules", name);
      if (existsSync(path.join(candidate, "package.json"))) {
        return candidate;
      }
    }
    const parent = path.dirname(directory);
    if (parent === directory) {
      return null;
    }
    directory = parent;
  }
}

async function collectNpmPackages() {
  const rootManifest = JSON.parse(await readFile(path.join(projectRoot, "package.json"), "utf8"));
  const packages = new Map();
  const visited = new Set();
  const queue = Object.keys(rootManifest.dependencies ?? {}).map((name) => ({ name, from: projectRoot, required: true }));

  while (queue.length > 0) {
    const { name, from, required } = queue.shift();
    const location = findNodeModule(from, name);
    if (!location) {
      if (required) {
        throw new Error(`npm package not found: ${name} (required from ${from})`);
      }
      continue;
    }
    const directory = await realpath(location);
    if (visited.has(directory)) {
      continue;
    }
    visited.add(directory);
    const manifest = JSON.parse(await readFile(path.join(directory, "package.json"), "utf8"));
    packages.set(`npm:${manifest.name}@${manifest.version}`, {
      name: manifest.name,
      version: manifest.version,
      license: npmLicense(manifest),
      repository: typeof manifest.repository === "string" ? manifest.repository : manifest.repository?.url,
      texts: await readNoticeFiles(directory),
    });
    for (const dependency of Object.keys(manifest.dependencies ?? {})) {
      queue.push({ name: dependency, from: directory, required: true });
    }
    for (const dependency of Object.keys({ ...manifest.optionalDependencies, ...manifest.peerDependencies })) {
      queue.push({ name: dependency, from: directory, required: false });
    }
  }
  return [...packages.values()];
}

function hostTarget() {
  const output = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const host = output.match(/^host: (.+)$/m)?.[1];
  if (!host) {
    throw new Error("Could not determine the Rust host target");
  }
  return host.trim();
}

async function collectCargoPackages(manifest, target) {
  const output = execFileSync(
    "cargo",
    [
      "metadata",
      "--format-version", "1",
      "--filter-platform", target,
      "--manifest-path", manifest,
    ],
    { encoding: "utf8", maxBuffer: 512 * 1024 * 1024 },
  );
  const metadata = JSON.parse(output);
  const packagesById = new Map(metadata.packages.map((item) => [item.id, item]));
  const nodesById = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
  const reachable = new Set();
  const queue = [metadata.resolve.root];

  while (queue.length > 0) {
    const id = queue.shift();
    if (reachable.has(id)) {
      continue;
    }
    reachable.add(id);
    for (const dependency of nodesById.get(id)?.deps ?? []) {
      if (dependency.dep_kinds.some((kind) => kind.kind === null)) {
        queue.push(dependency.pkg);
      }
    }
  }
  reachable.delete(metadata.resolve.root);

  const packages = [];
  for (const id of reachable) {
    const item = packagesById.get(id);
    const directory = path.dirname(item.manifest_path);
    const texts = await readNoticeFiles(directory);
    if (item.license_file) {
      const licenseFile = path.resolve(directory, item.license_file);
      if (existsSync(licenseFile)) {
        const text = (await readFile(licenseFile, "utf8")).replace(/\r\n?/g, "\n").trim();
        if (text && !texts.includes(text)) {
          texts.push(text);
        }
      }
    }
    packages.push({
      id: item.id,
      name: item.name,
      version: item.version,
      license: item.license ?? (item.license_file ? "SEE LICENSE FILE" : "UNKNOWN"),
      repository: item.repository,
      texts,
    });
  }
  return packages;
}

function renderSection(title, packages) {
  const groups = new Map();
  for (const item of packages) {
    const key = item.texts.length > 0 ? item.texts.join("\n\n") : `\0${item.license}`;
    const group = groups.get(key) ?? { texts: item.texts, packages: [] };
    group.packages.push(item);
    groups.set(key, group);
  }

  const blocks = [...groups.values()]
    .map((group) => {
      group.packages.sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
      return group;
    })
    .sort((a, b) => a.packages[0].name.localeCompare(b.packages[0].name))
    .map((group) => {
      const header = group.packages
        .map((item) => `- ${item.name} ${item.version} (${item.license})`)
        .join("\n");
      if (group.texts.length > 0) {
        return `${header}\n\n${group.texts.join("\n\n")}`;
      }
      const repositories = group.packages
        .filter((item) => item.repository)
        .map((item) => `  ${item.name}: ${item.repository}`)
        .join("\n");
      return `${header}\n\nNo license file is included in the package. See the license identifier above${repositories ? ` and the repository:\n${repositories}` : "."}`;
    });

  return `${"#".repeat(80)}\n# ${title} (${packages.length} packages)\n${"#".repeat(80)}\n\n${blocks.join(`\n\n${"=".repeat(80)}\n\n`)}`;
}

const cargoTarget = process.env.TAURI_ENV_TARGET_TRIPLE ?? hostTarget();
const manifests = [path.join(projectRoot, "src-tauri", "Cargo.toml")];
if (cargoTarget.includes("-windows-")) {
  manifests.push(path.join(projectRoot, "primula-remote", "Cargo.toml"));
}
const [npmPackages, ...cargoGroups] = await Promise.all([
  collectNpmPackages(),
  ...manifests.map((manifest) => collectCargoPackages(manifest, cargoTarget)),
]);
const cargoPackages = [...new Map(cargoGroups.flat().map((item) => [item.id, item])).values()];
const content = [
  "Primula includes the following third-party software.",
  "Each component is distributed under the license shown with it.",
  "",
  renderSection("npm packages", npmPackages),
  "",
  renderSection("Rust crates", cargoPackages),
  "",
].join("\n");

await mkdir(path.dirname(target), { recursive: true });
await writeFile(target, content, "utf8");
console.log(`Wrote ${path.relative(projectRoot, target)} (${npmPackages.length} npm packages, ${cargoPackages.length} Rust crates)`);
