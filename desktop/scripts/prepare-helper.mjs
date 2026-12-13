import { execFileSync } from "node:child_process";
import { mkdirSync, copyFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const options = {
  cwd: root,
  encoding: "utf8",
  stdio: ["ignore", "pipe", "inherit"],
};
const host = execFileSync("rustc", ["--print", "host-tuple"], options).trim();
const triple = process.env.TAURI_ENV_TARGET_TRIPLE || host;
const debug =
  process.env.TAURI_ENV_DEBUG === "true" || process.argv.includes("--debug");

// Native dev and the unbundled test app need Cargo's CLI beside the desktop
// executable. Explicit targets put it in a separate target/<triple>/ tree.
const output = execFileSync(
  "cargo",
  [
    "build",
    "--locked",
    "-p",
    "ratatoskr-skill-sync",
    "--bin",
    "ratatoskr",
    "--message-format=json-render-diagnostics",
    ...(debug && triple === host ? [] : ["--target", triple]),
    ...(debug ? [] : ["--release"]),
  ],
  options,
);
const artifact = output
  .trim()
  .split("\n")
  .map((line) => JSON.parse(line))
  .find(
    (message) =>
      message.reason === "compiler-artifact" &&
      message.target.name === "ratatoskr" &&
      message.executable,
  );
if (!artifact) throw new Error("Cargo did not produce the ratatoskr CLI");

const extension = triple.includes("windows") ? ".exe" : "";
const destination = resolve(
  root,
  "desktop/src-tauri/binaries",
  `ratatoskr-${triple}${extension}`,
);
mkdirSync(dirname(destination), { recursive: true });
copyFileSync(artifact.executable, destination);
console.log(`Prepared helper for ${triple}`);
