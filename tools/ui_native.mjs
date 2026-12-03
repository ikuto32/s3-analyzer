// `s3 app` or `s3 live --http` for the states of tools/ui_check.mjs that need one, started from a
// scratch project folder so that what the pages write (the stream layout, battles, readings) lands
// there and never in the real data folder:
//   <dir>/data/app, battles, reviews   its own (empty at the start)
//   <dir>/data/assets, glyphs, models, position, stage, <dir>/rust, <dir>/.venv
//                                      junctions to the project's (read only: the pages, the models,
//                                      the CUDA libraries of the native reader)
//   <dir>/video/<the test recording>   the only recording `s3 app` offers (a hard link)
//   <dir>/home                         USERPROFILE: empty, so nothing of the player's is listed
// It listens on a free port of 127.0.0.1. Stopping it ends the program with everything it started
// and removes the folder (its links first, see qc_links.mjs).
//
//   node tools/ui_native.mjs host|live [--dir FOLDER] [--s3 FILE] [--clip FILE]
//     prints the address, runs until stopped (Ctrl+C), then cleans up
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { removeTree } from "./qc_links.mjs";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/// A port nobody listens on now (the system's choice).
export function freePort() {
  return new Promise((resolve, reject) => {
    const s = net.createServer();
    s.unref();
    s.on("error", reject);
    s.listen(0, "127.0.0.1", () => { const { port } = s.address(); s.close(() => resolve(port)); });
  });
}

/// End a process and every process it started.
export async function killTree(proc) {
  if (!proc || proc.exitCode != null) return;
  if (process.platform === "win32") {
    await new Promise((r) => { const k = spawn("taskkill", ["/PID", String(proc.pid), "/T", "/F"], { stdio: "ignore" }); k.on("exit", r); k.on("error", r); });
  } else {
    try { proc.kill("SIGKILL"); } catch (e) { /* gone */ }
  }
  for (let i = 0; i < 50 && proc.exitCode == null && proc.signalCode == null; i++) await sleep(100);
}

/// Start `s3 app` (kind "host") or `s3 live --http` (kind "live", reading `clip` at its own speed)
/// in `dir` (made anew). Returns { url, log, stop() }.
export async function startNative(kind, { root, dir, exe, clip, log = null }) {
  exe = exe || path.join(root, "rust", "target", "release", process.platform === "win32" ? "s3.exe" : "s3");
  if (!fs.existsSync(exe)) throw new Error(`no ${exe} (build it: cargo build --release in rust/)`);
  removeTree(dir);
  const data = path.join(dir, "data");
  for (const d of ["app", "battles", "reviews"]) fs.mkdirSync(path.join(data, d), { recursive: true });
  const link = (from, to) => { if (fs.existsSync(from)) fs.symlinkSync(path.resolve(from), to, "junction"); };
  for (const d of ["assets", "glyphs", "models", "position", "stage"]) link(path.join(root, "data", d), path.join(data, d));
  link(path.join(root, "rust"), path.join(dir, "rust"));
  link(path.join(root, ".venv"), path.join(dir, ".venv"));
  const video = path.join(dir, "video");
  fs.mkdirSync(video, { recursive: true });
  const rec = path.join(video, path.basename(clip));
  try { fs.linkSync(clip, rec); } catch (e) { fs.copyFileSync(clip, rec); }
  const home = path.join(dir, "home");
  fs.mkdirSync(home, { recursive: true });
  const port = await freePort();
  const addr = `127.0.0.1:${port}`;
  log = log || path.join(path.dirname(dir), `${kind}.log`);
  const fd = fs.openSync(log, "w");
  const argv = kind === "host" ? ["app", "--addr", addr] : ["live", "--http", addr, "--source", rec];
  // (USERPROFILE only for this program: a browser started with it would break)
  const proc = spawn(exe, argv, { cwd: dir, env: { ...process.env, USERPROFILE: home }, stdio: ["ignore", fd, fd], windowsHide: true });
  fs.closeSync(fd);
  const url = `http://${addr}/`;
  const stop = async () => {
    await killTree(proc);
    // (the files it had open are let go a moment after it ends)
    for (let i = 0; i < 10; i++) {
      try { removeTree(dir); break; } catch (e) { if (i === 9) throw e; await sleep(500); }
    }
  };
  const t0 = Date.now();
  for (;;) {
    if (proc.exitCode != null) { await stop().catch(() => {}); throw new Error(`s3 ${argv[0]} ended at once (exit ${proc.exitCode}); see ${log}`); }
    try { const r = await fetch(url + "api/host"); if (r.ok) break; } catch (e) { /* not yet */ }
    if (Date.now() - t0 > 60000) { await stop().catch(() => {}); throw new Error(`s3 ${argv[0]} does not answer at ${url}; see ${log}`); }
    await sleep(300);
  }
  return { url, log, proc, stop };
}

// ------------------------------------------------------------------------------ as a program
if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  const opt = (n, d) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : d; };
  const kind = args[0];
  if (kind !== "host" && kind !== "live") { console.error("usage: node tools/ui_native.mjs host|live [--dir FOLDER] [--s3 FILE] [--clip FILE]"); process.exit(2); }
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
  const dir = path.resolve(opt("--dir", path.join(root, "data", "ui_check", `${kind}_root`)));
  const s = await startNative(kind, { root, dir, exe: opt("--s3", null), clip: path.resolve(opt("--clip", path.join(root, "rust/web/app/test/clips/battle.mp4"))) });
  console.log(s.url);
  let stopping = false;
  const end = async () => { if (stopping) return; stopping = true; await s.stop(); process.exit(0); };
  process.on("SIGINT", end);
  process.on("SIGTERM", end);
  s.proc.on("exit", (c) => { console.log(`s3 ended (exit ${c})`); end(); });
  // (stdin closed by whoever started this: stop too)
  process.stdin.on("end", end);
  process.stdin.resume();
}
