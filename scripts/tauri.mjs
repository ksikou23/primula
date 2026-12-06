import { execFileSync, spawnSync } from "node:child_process";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const args = process.argv.slice(2);
const runnerArgs = args.slice(0, args.indexOf("--") < 0 ? args.length : args.indexOf("--"));

if (runnerArgs[0] === "dev:remote") {
  if (runnerArgs.includes("--release")) {
    throw new Error("Remote development uses debug builds; omit --release");
  }
  args[0] = "dev";
  args.splice(1, 0, "--config", path.join(root, "src-tauri", "tauri.remote.dev.conf.json"));
}

if (["build", "bundle"].includes(runnerArgs[0]) && !runnerArgs.includes("--help") && !runnerArgs.includes("-h")) {
  const index = runnerArgs.findIndex((arg) => arg === "--target" || arg === "-t");
  const targetArg = runnerArgs.find((arg) => arg.startsWith("--target=") || arg.startsWith("-t="));
  const target = targetArg?.slice(targetArg.indexOf("=") + 1) ?? (index >= 0 ? runnerArgs[index + 1] : null);
  const host =
    target ??
    execFileSync("rustc", ["-vV"], { encoding: "utf8" })
      .match(/^host: (.+)$/m)?.[1]
      ?.trim();
  if (!host) throw new Error("Could not determine the Rust build target");
  if (host.includes("-windows-")) {
    args.splice(1, 0, "--config", path.join(root, "src-tauri", "tauri.remote.conf.json"));
  }
}

// `tauri dev` runs only the default binary, so the Sandboxie helper that Primula starts from its
// own directory is built here.
if (args[0] === "dev" && !runnerArgs.includes("--help") && !runnerArgs.includes("-h")) {
  const helper = spawnSync(
    "cargo",
    [
      "build",
      "--manifest-path",
      path.join(root, "src-tauri", "Cargo.toml"),
      "--bin",
      "primula-sandboxie",
      ...(runnerArgs.includes("--release") || runnerArgs.includes("-r") ? ["--release"] : []),
    ],
    { stdio: "inherit" },
  );
  if (helper.error) throw helper.error;
  if (helper.status !== 0) {
    process.exitCode = helper.status ?? 1;
    process.exit();
  }
}

const require = createRequire(import.meta.url);
const cli = require.resolve("@tauri-apps/cli/tauri.js");
const result = spawnSync(process.execPath, [cli, ...args], { stdio: "inherit" });
if (result.error) throw result.error;
process.exitCode = result.status ?? 1;
