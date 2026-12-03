// What the player uses, built from the sources of this folder: the native program, its copy for
// the local app, the browser build's analysis core and the public site.
//
//   node tools/build.mjs [--offline]
//
//   1. rust/target/release/s3.exe      cargo build --release             (side by side with 2)
//   2. rust/web/app/pkg                tools/build_wasm.mjs
//   3. rust/target/release/s3_app.exe  a copy of s3.exe: the program `s3 app` is started from
//                                      (.claude/launch.json), so that s3.exe can be built again
//                                      while the app runs. Never replaced while it is running: the
//                                      player may be streaming with it. The build says so and goes
//                                      on; run it again once the app is stopped.
//   4. dist                            s3 site build --out dist --public
// (The stage map and the position estimate are off by default, `ENABLED` in rust/src/position/mod.rs,
// so the site with everything that the UI check ran its map and position states on is not built.)
// A step that fails stops the build: the end of its output is shown (all of it is in
// rust/target/build_logs/<step>.log), nothing after it is started, and the exit code is 1.
// --offline: cargo uses only what is already on this computer. Everything runs below normal priority.
//
// tools/qc.mjs builds its working copy with the same steps (`runBuild`), without the copy.
import { spawn, spawnSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { lowPriority } from "./low_priority.mjs";
import { killTree } from "./ui_native.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const EXE = process.platform === "win32" ? ".exe" : "";

/// The steps of the build of the project folder `root`, each { name, what, cmd, argv, cwd }
/// (`name`: its log's name; `what`: its line in a report), and `s3`, the program they build.
export function buildSteps(root, { offline = false } = {}) {
  const rust = path.join(root, "rust");
  const venv = path.join(root, ".venv", process.platform === "win32" ? "Scripts/python.exe" : "bin/python");
  const py = fs.existsSync(venv) ? venv : "python";
  const s3 = path.join(rust, "target", "release", `s3${EXE}`);
  const off = offline ? ["--offline"] : [];
  return {
    s3,
    native: { name: "build_native", what: "ビルド s3.exe (cargo build --release)", cmd: "cargo", argv: ["build", "--release", ...off], cwd: rust },
    // (a commit from before 2026-11-16 has this script in Python)
    wasm: fs.existsSync(path.join(root, "tools", "build_wasm.mjs"))
      ? { name: "build_wasm", what: "ビルド wasm (tools/build_wasm.mjs)", cmd: process.execPath, argv: ["tools/build_wasm.mjs", ...off], cwd: root }
      : { name: "build_wasm", what: "ビルド wasm (tools/build_wasm.py)", cmd: py, argv: ["-I", "tools/build_wasm.py", ...off], cwd: root },
    sitePublic: { name: "site_public", what: "サイト 公開版 (dist、s3 site build --public)", cmd: s3, argv: ["site", "build", "--out", "dist", "--public"], cwd: root },
  };
}

/// The build of `root`, in its order: the native program and the wasm side by side, then
/// (`between`, when given: what is done with the built program before the site) the public site.
/// `run(step)` runs one step and resolves with whether it went well; a step is only started when
/// the ones before it went well. Resolves with { nativeOk, wasmOk, sitesOk, s3 }.
export async function runBuild(root, { offline = false, run, between = null }) {
  const b = buildSteps(root, { offline });
  const [nativeOk, wasmOk] = await Promise.all([run(b.native), run(b.wasm)]);
  const sitesOk = nativeOk && wasmOk && (!between || (await between(b))) ? await run(b.sitePublic) : false;
  return { nativeOk, wasmOk, sitesOk, s3: b.s3 };
}

const sha256 = (file) => crypto.createHash("sha256").update(fs.readFileSync(file)).digest("hex");

/// Whether the program `file` is running now: true, false, or null when it cannot be told
/// (the copy itself then decides: Windows does not let a running program's file be written).
function running(file) {
  if (process.platform !== "win32") return null;
  const name = path.basename(file, ".exe").replace(/'/g, "''");
  const ps = `Get-Process -Name '${name}' -ErrorAction SilentlyContinue | ForEach-Object { 'P|' + $_.Path }`;
  const r = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", ps], { encoding: "utf8", windowsHide: true, timeout: 30000 });
  if (r.status !== 0 || r.error) return null;
  const want = path.resolve(file).toLowerCase();
  // (a process whose place is not told, one of another user say, counts as this program)
  return r.stdout.split(/\r?\n/).filter((l) => l.startsWith("P|")).some((l) => { const p = l.slice(2).trim().toLowerCase(); return !p || p === want; });
}

/// s3.exe copied to s3_app.exe beside it, unless that program is running. Returns what was done,
/// as a line for the player.
function copyApp(s3) {
  const app = path.join(path.dirname(s3), `s3_app${EXE}`);
  const name = path.basename(app);
  if (fs.existsSync(app) && fs.statSync(app).size === fs.statSync(s3).size && sha256(app) === sha256(s3)) return { done: true, line: `${name} は ${path.basename(s3)} と同じです (そのまま)` };
  const busy = `${name} は動いているので入れ替えていません (配信や s3 app に使っている間は上書きしません)。止めたあとで、もう一度 node tools/build.mjs を実行してください`;
  if (running(app)) return { done: false, line: busy };
  try {
    fs.copyFileSync(s3, app);
  } catch (e) {
    if (["EBUSY", "EPERM", "EACCES", "ETXTBSY"].includes(e.code)) return { done: false, line: busy };
    throw e;
  }
  return { done: true, line: `${name} を新しい ${path.basename(s3)} に入れ替えました` };
}

const tail = (file, n) => { try { return fs.readFileSync(file, "utf8").trimEnd().split(/\r?\n/).slice(-n).join("\n"); } catch (e) { return ""; } };
const mmss = (ms) => { const t = Math.round(ms / 1000); return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`; };

async function main() {
  const args = process.argv.slice(2);
  const unknown = args.filter((a) => a !== "--offline");
  if (unknown.length) {
    console.error(`分からない指定です: ${unknown.join(" ")}\n使い方: node tools/build.mjs [--offline]`);
    process.exit(2);
  }
  lowPriority();
  const root = path.resolve(here, "..");
  const logs = path.join(root, "rust", "target", "build_logs");
  fs.mkdirSync(logs, { recursive: true });
  const t0 = Date.now();
  const say = (s) => console.log(`[${mmss(Date.now() - t0)}] ${s}`);
  const live = new Set();
  let failed = null;
  // one step: its output into its log; the first that fails is shown and stops the others
  const run = (s) => new Promise((resolve) => {
    if (failed) return resolve(false);
    const log = path.join(logs, `${s.name}.log`);
    const fd = fs.openSync(log, "w");
    const t = Date.now();
    say(`${s.what} …`);
    const p = spawn(s.cmd, s.argv, { cwd: s.cwd, stdio: ["ignore", fd, fd], windowsHide: true });
    live.add(p);
    let ended = false;
    const end = async (code, err) => {
      if (ended) return;
      ended = true;
      fs.closeSync(fd);
      live.delete(p);
      if (err) fs.appendFileSync(log, `\n${err.message}\n`);
      if (code === 0) { say(`${s.what}: できました (${mmss(Date.now() - t)})`); return resolve(true); }
      if (!failed) {
        failed = s;
        console.error(`[${mmss(Date.now() - t0)}] ${s.what}: 失敗しました (終了コード ${code})。出力の終わり (全部は ${log}):\n`);
        console.error(tail(log, 40) + "\n");
        for (const q of [...live]) await killTree(q);
      }
      resolve(false);
    };
    p.on("error", (e) => end(-1, e));
    p.on("exit", (code) => end(code == null ? -1 : code));
  });
  let app = null;
  const r = await runBuild(root, {
    offline: args.includes("--offline"), run,
    between: async (b) => { app = copyApp(b.s3); say(app.line); return true; },
  });
  if (failed || !r.sitesOk) {
    console.error(`ビルドは「${failed ? failed.what : "サイト"}」で止まりました。その後の段階は行っていません。`);
    process.exit(1);
  }
  // what was built, from which sources
  const git = (...a) => { const g = spawnSync("git", ["-C", root, ...a], { encoding: "utf8" }); return g.status === 0 ? g.stdout.trim() : ""; };
  const commit = git("rev-parse", "--short", "HEAD");
  const dirty = git("status", "--porcelain") ? "＋まだコミットしていない変更" : "";
  const line = (log, re) => (tail(path.join(logs, log), 200).split("\n").find((l) => re.test(l)) || "").trim();
  console.log(`\nできたもの (${mmss(Date.now() - t0)}${commit ? `、コミット ${commit}${dirty}` : ""}):`);
  console.log(`  ${path.relative(root, r.s3)}`);
  console.log(`  ${app.line}`);
  console.log(`  rust/web/app/pkg: ${line("build_wasm.log", /s3_web_bg\.wasm/)}`);
  console.log(`  dist: ${line("site_public.log", /全部で/)}`);
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) main().catch((e) => { console.error(e.message || e); process.exit(2); });
