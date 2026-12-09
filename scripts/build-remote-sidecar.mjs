import { execFileSync } from "node:child_process";
import { copyFile, mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const args = process.argv.slice(2);
if (args.length > 1 || (args.length === 1 && args[0] !== "--dev")) {
  throw new Error("Usage: node scripts/build-remote-sidecar.mjs [--dev]");
}
const dev = args[0] === "--dev";
const target = process.env.TAURI_ENV_TARGET_TRIPLE;
if (target !== "x86_64-pc-windows-msvc") {
  throw new Error(`Unsupported remote build target: ${target ?? "(not specified)"}`);
}

const gstreamer = process.env.GSTREAMER_1_0_ROOT_MSVC_X86_64;
if (!gstreamer) {
  throw new Error("GStreamer MSVC x86_64 development files are required to build the remote sidecar");
}
const env = {
  ...process.env,
  PATH: [path.join(gstreamer, "bin"), process.env.PATH].filter(Boolean).join(path.delimiter),
  PKG_CONFIG_PATH: [path.join(gstreamer, "lib", "pkgconfig"), process.env.PKG_CONFIG_PATH]
    .filter(Boolean)
    .join(path.delimiter),
};
const manifest = path.join(root, "primula-remote", "Cargo.toml");
const metadata = JSON.parse(
  execFileSync("cargo", ["metadata", "--locked", "--format-version", "1", "--no-deps", "--manifest-path", manifest], {
    encoding: "utf8",
    env,
  }),
);
const buildArgs = ["build", "--locked", "--target", target, "--manifest-path", manifest];
if (!dev) buildArgs.push("--release");
execFileSync("cargo", buildArgs, { stdio: "inherit", env });
// The hub-only sidecar runs in place of the remote sidecar on PCs without GStreamer.
for (const name of ["primula-remote", "primula-hub"]) {
  const source = path.join(metadata.target_directory, target, dev ? "debug" : "release", `${name}.exe`);
  const destination = path.join(root, "src-tauri", "binaries", `${name}-${dev ? "debug-" : ""}${target}.exe`);
  await mkdir(path.dirname(destination), { recursive: true });
  try {
    await copyFile(source, destination);
  } catch (error) {
    if (dev && ["EBUSY", "EACCES", "EPERM"].includes(error?.code)) {
      throw new Error(
        "Cannot update the remote development sidecar. Stop the previous development service and try again.",
        { cause: error },
      );
    }
    throw error;
  }
  console.log(`Prepared ${path.relative(root, destination)}`);
}
