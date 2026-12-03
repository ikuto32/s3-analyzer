// The list of the Rust libraries compiled into the browser build's analysis core, with their
// licences: rust/web/app/licenses/rust-crates.txt (the about page links to it). Made from what
// the wasm build really links (cargo tree for the wasm target, without build scripts, tests and
// procedural macros), so it follows the dependencies instead of being kept by hand.
//
//   node tools/crate_licenses.mjs            write the list
//   node tools/crate_licenses.mjs --check    say whether the list is out of step and exit 1
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = path.join(root, "rust", "web", "app", "licenses", "rust-crates.txt");
const r = spawnSync("cargo", ["tree", "--offline", "--target", "wasm32-unknown-unknown", "-e", "no-build,no-dev,no-proc-macro", "--prefix", "none", "--format", "{p}|{l}"], { cwd: path.join(root, "rust", "wasm"), encoding: "utf8" });
if (r.status !== 0) {
  console.error(r.stderr || "cargo tree failed");
  process.exit(2);
}
const crates = new Map();
for (const line of r.stdout.split(/\r?\n/)) {
  const [pkg, licence] = line.replace(" (*)", "").split("|");
  // (the project's own two crates have a path after their version)
  const m = /^(\S+) v(\S+)$/.exec((pkg || "").trim());
  if (m && licence) crates.set(`${m[1]} ${m[2]}`, licence.trim());
}
const names = [...crates.keys()].sort((a, b) => a.localeCompare(b, "en"));
const text = [
  "Rust libraries compiled into the analysis core (pkg/s3_web_bg.wasm), with their licences.",
  "The texts of the MIT and Apache-2.0 licences: MIT.txt (each library has its own copyright holders) and Apache-2.0.txt.",
  "",
  ...names.map((n) => `${n}  ${crates.get(n)}`),
  "",
].join("\n");
if (process.argv.includes("--check")) {
  const now = fs.existsSync(out) ? fs.readFileSync(out, "utf8") : "";
  if (now !== text) {
    console.error("rust/web/app/licenses/rust-crates.txt is out of step with the wasm build's libraries: run node tools/crate_licenses.mjs");
    process.exit(1);
  }
  console.log(`rust-crates.txt: ${names.length} libraries, in step`);
} else {
  fs.writeFileSync(out, text);
  console.log(`rust-crates.txt: ${names.length} libraries`);
}
