// Build the browser app's analysis core (rust/wasm -> rust/web/app/pkg), the same way every time.
//
//   node tools/build_wasm.mjs [--offline] [--names]
//
// What the build pins down:
// - the dependencies' versions are the ones in rust/wasm/Cargo.lock (`--locked`);
// - the places of the sources, of cargo's registry and of the build folder on this computer are
//   kept out of the binary (`--remap-path-prefix`: they would otherwise be in its panic messages);
// - the function names are left out of the wasm (`wasm-bindgen --remove-name-section`: 0.6 MB of
//   4.6, and each name carries an id of its crate that cargo derives from where the crate lies).
//   A panic still names its file and line; a stack trace in the browser's console has function
//   numbers in place of names (to read one, build once with --names: the same code with its
//   names, for this computer and not for a site);
// - wasm-bindgen's command line tool must be the version of the `wasm-bindgen` crate in Cargo.lock.
// What that gives (measured 2026-11-16 with rustc 1.99.0, printed below: the compiler matters too):
// - built again in the same folder, from nothing and into another build folder, the two files are
//   the same, byte for byte;
// - built in another folder (a second checkout of the same commit), s3_web.js is the same and the
//   wasm has the same size and sections, but 254 of its 3,997,718 bytes differ (at f582f86; the same
//   254 of 3,997,226 at 68c5a23): a few constants lie in another order (188 bytes of data) and the
//   code holds their addresses (66 bytes). The one
//   input that differs is the id cargo gives the main crate (rust/, a path dependency from outside
//   rust/wasm: libs3-8f8c99202dce5e5e in one folder, libs3-58a50cb7d03b6cb1 in the other), which
//   depends on where the crate lies. Both files read the test battle to the same numbers.
//
// The wasm must hold vector code (WebAssembly SIMD: the readers' pixel loops are written for it):
// the build fails when the file does not name simd128 among its target features or holds no
// f32x4.add. Without the check a build that lost the flag would go unseen: it reads the same values,
// only more slowly (every build from 2026-11-13 to 2026-11-15 was one).
//
// `CARGO_TARGET_DIR` chooses the build folder (default rust/wasm/target). --offline: cargo uses
// only what is already on this computer. Prints the SHA-256 of the two files the pages load.
import { spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(here, "..");
const WASM = path.join(ROOT, "rust", "wasm");
const PKG = path.join(ROOT, "rust", "web", "app", "pkg");
const USAGE = "usage: node tools/build_wasm.mjs [--offline] [--names]   (builds rust/wasm into rust/web/app/pkg; see the head of the file)";

const fail = (msg) => { console.error(msg); process.exit(1); };
/// A folder as the compiler names it (links followed, as far as the folder exists).
const real = (p) => { try { return fs.realpathSync.native(p); } catch (e) { return path.resolve(p); } };

function lockedVersion(name) {
  const lock = fs.readFileSync(path.join(WASM, "Cargo.lock"), "utf8");
  const m = new RegExp(`\\[\\[package\\]\\]\\s+name = "${name}"\\s+version = "([^"]+)"`).exec(lock);
  return m ? m[1] : null;
}

/// What a wasm file says of itself: { simd128 (named among its target features), adds (the
/// f32x4.add in its code), names (it has a name section) }.
export function inspect(data) {
  const leb = (i) => { let r = 0, s = 1; for (;;) { const x = data[i++]; r += (x & 0x7f) * s; s *= 128; if (x < 0x80) return [r, i]; } };
  const ADD = Buffer.from([0xfd, 0xe4, 0x01]);
  let i = 8, code = null, features = null, names = false;
  while (i < data.length) {
    const sid = data[i];
    let n;
    [n, i] = leb(i + 1);
    if (sid === 10) code = data.subarray(i, i + n);
    else if (sid === 0) {
      const [ln, j] = leb(i);
      const name = data.subarray(j, j + ln).toString("latin1");
      if (name === "target_features") features = data.subarray(j + ln, i + n);
      if (name === "name") names = true;
    }
    i += n;
  }
  let adds = 0;
  if (code) for (let k = code.indexOf(ADD); k >= 0; k = code.indexOf(ADD, k + 1)) adds++;
  return { simd128: !!features && features.includes("simd128"), adds, names };
}

function main() {
  const args = process.argv.slice(2);
  if (args.some((a) => !["--offline", "--names"].includes(a))) {
    console.log(USAGE);
    process.exit(args.every((a) => ["--offline", "--names", "-h", "--help"].includes(a)) ? 0 : 2);
  }
  const offline = args.includes("--offline"), keepNames = args.includes("--names");
  const target = real(process.env.CARGO_TARGET_DIR || path.join(WASM, "target"));
  const cargoHome = real(process.env.CARGO_HOME || path.join(os.homedir(), ".cargo"));
  const remap = [[target, "/target"], [cargoHome, "/cargo"], [real(ROOT), "/s3"]];
  // WebAssembly SIMD (every Chromium since 91, OBS's browser source included): the pixel and
  // template loops vectorise. It is also in rust/wasm/.cargo/config.toml, but cargo takes its
  // flags from one source only, and CARGO_ENCODED_RUSTFLAGS (set below) replaces that file's
  const flags = ["-Ctarget-feature=+simd128", ...remap.map(([a, b]) => `--remap-path-prefix=${a}=${b}`)];
  const env = { ...process.env };
  // (separated by the unit separator, so folders with spaces in their names work)
  const old = env.CARGO_ENCODED_RUSTFLAGS || "";
  env.CARGO_ENCODED_RUSTFLAGS = [...(old ? [old] : []), ...flags].join("\x1f");
  for (const k of Object.keys(env)) if (k.toUpperCase() === "RUSTFLAGS") delete env[k];
  console.log((spawnSync("rustc", ["--version"], { encoding: "utf8" }).stdout || "").trim());
  const build = spawnSync("cargo", ["build", "--target", "wasm32-unknown-unknown", "--release", "--locked", ...(offline ? ["--offline"] : [])], { cwd: WASM, env, stdio: "inherit" });
  if (build.error || build.status !== 0) process.exit(build.status || 1);

  const want = lockedVersion("wasm-bindgen");
  let exe = "wasm-bindgen";
  let v = spawnSync(exe, ["--version"], { encoding: "utf8" });
  if (v.error || v.status !== 0) {
    exe = path.join(cargoHome, "bin", process.platform === "win32" ? "wasm-bindgen.exe" : "wasm-bindgen");
    v = spawnSync(exe, ["--version"], { encoding: "utf8" });
  }
  if (v.error || v.status !== 0) fail(`wasm-bindgen is not installed (needed: ${want}; cargo install wasm-bindgen-cli --version ${want})`);
  const have = v.stdout.trim().split(/\s+/).pop();
  if (want && have !== want) fail(`wasm-bindgen ${have} is installed but Cargo.lock has ${want}: cargo install wasm-bindgen-cli --version ${want}`);
  const built = path.join(target, "wasm32-unknown-unknown", "release", "s3_web.wasm");
  const bind = spawnSync(exe, ["--target", "web", ...(keepNames ? [] : ["--remove-name-section"]), "--out-dir", PKG, built], { stdio: "inherit" });
  if (bind.error || bind.status !== 0) process.exit(bind.status || 1);

  const wasm = fs.readFileSync(path.join(PKG, "s3_web_bg.wasm"));
  const w = inspect(wasm);
  if (!w.simd128 || !w.adds) {
    fail(`the wasm has no vector code (simd128 ${w.simd128 ? "is" : "is not"} among its target features, ${w.adds} f32x4.add): `
      + "it would read the same values, only more slowly. Is -Ctarget-feature=+simd128 still passed to rustc?");
  }
  if (w.names && !keepNames) fail("the wasm still has its name section (the function names, 0.6 MB): is --remove-name-section still passed to wasm-bindgen?");
  console.log(`SIMD: simd128 among the target features, ${w.adds} f32x4.add; ${w.names ? "with the function names (--names: build again without it before a site is made)" : "no name section"}`);
  for (const name of ["s3_web_bg.wasm", "s3_web.js"]) {
    const data = fs.readFileSync(path.join(PKG, name));
    console.log(`${crypto.createHash("sha256").update(data).digest("hex")}  ${name}  (${data.length} bytes)`);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) main();
