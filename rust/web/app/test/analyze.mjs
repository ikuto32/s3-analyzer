// A recording analysed in full by the browser build (the wasm analysis core) in Node, the way the
// review page does it: the recording split into time ranges, one worker with its own wasm instance
// per range (`RangeAnalyzer`), the workers' battles merged (`merge_ranges`). Frames come from
// ffmpeg instead of WebCodecs; everything after the frame is the page's own code path. For
// checking accuracy (tools/accuracy.py) and speed without a browser.
//
//   node rust/web/app/test/analyze.mjs VIDEO --out FILE [--jobs N] [--hud 10] [--between 0]
//        [--start S] [--end E] [--crop X:Y:W:H] [--white W] [--tail 600]
//        [--review FILE [--lang ja]]   (also write the review data the page shows)
//        [--fonts FILE]                (glyph fonts instead of data/glyphs/fonts.json)
// Run it from PowerShell for recordings with Japanese names (Git Bash mangles them for ffmpeg).
import { spawn, execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { Worker, isMainThread, parentPort, workerData } from "node:worker_threads";

import { initSync, RangeAnalyzer, set_data_file, plan_ranges, merge_ranges, build_review, analysis_summary, version } from "../pkg/s3_web.js";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../../../..");
const data = path.join(root, "data");
const W = 1280, H = 720, FRAME = W * H * 4;

function boot(fonts) {
  initSync({ module: fs.readFileSync(path.join(here, "../pkg/s3_web_bg.wasm")) });
  const hand = (rel) => set_data_file(rel, fs.readFileSync(path.join(data, rel)));
  if (fonts) set_data_file("glyphs/fonts.json", fs.readFileSync(fonts));
  else hand("glyphs/fonts.json");
  for (const f of ["stage/stages.json", "models/hud/sb_icons.json", "models/hud/gear_icons.json", "models/hud/overtime_label.json", "models/eval/live.json", "models/eval/players.json"]) {
    if (fs.existsSync(path.join(data, f))) hand(f);
  }
  // the icons and the table that names the weapon icons' files (S3_NO_ICONS=1: as a site built
  // without the icons, `s3 site build --without icons`)
  if (!process.env.S3_NO_ICONS) {
    if (fs.existsSync(path.join(data, "assets/WeaponInfoMain.json"))) hand("assets/WeaponInfoMain.json");
    const flat = path.join(data, "assets/weapon_flat");
    if (fs.existsSync(flat)) for (const f of fs.readdirSync(flat)) hand(`assets/weapon_flat/${f}`);
  }
}

if (!isMainThread) {
  // ---------------------------------------------------------------- one range
  const { video, range, cfg, index } = workerData;
  boot(cfg.fonts);
  const an = new RangeAnalyzer(path.basename(video), JSON.stringify(range), cfg.hud, cfg.between, cfg.white);
  const fps = cfg.hud * (cfg.between + 1);
  const ff = ["-v", "error", "-ss", String(range.start), "-i", video, "-t", String(range.hard_end - range.start)];
  const cropF = cfg.crop ? (([x, y, w, h]) => `crop=${w}:${h}:${x}:${y},`)(cfg.crop.split(":")) : "";
  ff.push("-an", "-vf", `fps=${fps},${cropF}scale=${W}:${H}`, "-f", "rawvideo", "-pix_fmt", "rgba", "-");
  const proc = spawn("ffmpeg", ff, { stdio: ["ignore", "pipe", "inherit"] });
  try { os.setPriority(proc.pid, os.constants.priority.PRIORITY_BELOW_NORMAL); } catch (e) { /* gone already */ }
  const frame = Buffer.alloc(FRAME);
  let fill = 0, n = 0, done = false, lastNote = Date.now();
  const end = () => {
    if (done) return;
    done = true;
    const bytes = an.finish();
    parentPort.postMessage({ type: "done", index, bytes, stats: JSON.parse(an.stats_json()) }, [bytes.buffer]);
  };
  proc.stdout.on("data", (chunk) => {
    if (done) return;
    let off = 0;
    while (off < chunk.length) {
      const take = Math.min(FRAME - fill, chunk.length - off);
      chunk.copy(frame, fill, off, off + take);
      fill += take;
      off += take;
      if (fill < FRAME) break;
      fill = 0;
      const t = range.start + n / fps;
      n += 1;
      if (an.feed(t, frame, W, H)) {
        proc.kill();
        end();
        return;
      }
      if (Date.now() - lastNote > 1000) {
        lastNote = Date.now();
        parentPort.postMessage({ type: "progress", index, done: an.progress() });
      }
    }
  });
  proc.on("close", end);
} else {
  // ---------------------------------------------------------------- the recording
  const args = process.argv.slice(2);
  const opt = (name, def) => {
    const i = args.indexOf(name);
    return i >= 0 ? args[i + 1] : def;
  };
  let video = args[0];
  if (!video || video.startsWith("--")) {
    console.error("usage: node analyze.mjs VIDEO --out FILE [--jobs N] [--hud 10] [--between 0] [--start S] [--end E] [--crop X:Y:W:H] [--review FILE]");
    process.exit(2);
  }
  // a part of a recording's name (its YouTube id, say) finds it in the recording folders: names
  // with Japanese in them need not pass through a shell
  if (!fs.existsSync(video)) {
    const dirs = [path.join(root, "video"), path.join(os.homedir(), "Videos", "s3_archive")];
    const hit = dirs.flatMap(d => (fs.existsSync(d) ? fs.readdirSync(d).filter(f => f.includes(video) && /\.(mp4|mkv|webm|mov)$/i.test(f)).map(f => path.join(d, f)) : []));
    if (hit.length !== 1) {
      console.error(hit.length ? `several recordings match ${video}` : `no recording matches ${video}`);
      process.exit(2);
    }
    video = hit[0];
  }
  try { os.setPriority(os.constants.priority.PRIORITY_BELOW_NORMAL); } catch (e) { /* not allowed */ }
  const cfg = {
    hud: parseFloat(opt("--hud", "10")),
    between: parseInt(opt("--between", "0"), 10),
    crop: opt("--crop", null),
    white: parseFloat(opt("--white", "0")),
    fonts: opt("--fonts", null),
  };
  const duration = parseFloat(execFileSync("ffprobe", ["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", video]).toString().trim());
  const start = parseFloat(opt("--start", "0"));
  const end = Math.min(duration, parseFloat(opt("--end", String(duration))));
  const jobs = parseInt(opt("--jobs", String(Math.max(1, Math.min(12, os.cpus().length - 2)))), 10);
  boot(cfg.fonts);
  const plan = JSON.parse(plan_ranges(start, end, jobs, parseFloat(opt("--tail", "600"))));
  console.error(`analysis core ${version()}: ${path.basename(video)} ${(end - start).toFixed(0)} s in ${plan.length} range(s), HUD ${cfg.hud}/s (+${cfg.between} between)`);
  const t0 = Date.now();
  const parts = new Array(plan.length);
  const progress = new Array(plan.length).fill(0);
  const stats = new Array(plan.length);
  let left = plan.length, lastLine = 0;
  await new Promise((resolve, reject) => {
    plan.forEach((range, index) => {
      const w = new Worker(new URL(import.meta.url), { workerData: { video, range, cfg, index } });
      w.on("message", (m) => {
        if (m.type === "progress") {
          progress[m.index] = m.done;
          if (Date.now() - lastLine > 15000) {
            lastLine = Date.now();
            const done = progress.reduce((a, b) => a + b, 0);
            console.error(`  ${(done / (end - start) * 100).toFixed(1)}%  ${((Date.now() - t0) / 1000).toFixed(0)} s`);
          }
        } else if (m.type === "done") {
          parts[m.index] = m.bytes;
          stats[m.index] = m.stats;
          progress[m.index] = range.end - range.start;
          if (--left === 0) resolve();
        }
      });
      w.on("error", reject);
    });
  });
  const file = merge_ranges(video, parts);
  const wall = (Date.now() - t0) / 1000;
  const sum = JSON.parse(analysis_summary(file));
  const busy = stats.reduce((a, s) => a + s.busy_ms, 0) / 1000;
  const hud = stats.reduce((a, s) => a + s.hud_frames, 0), frames = stats.reduce((a, s) => a + s.frames, 0);
  console.error(`done: ${sum.battles} battles (${sum.wins}-${sum.losses}) in ${wall.toFixed(0)} s = ${((end - start) / wall).toFixed(1)}x; analysis ${busy.toFixed(0)} s over ${frames} frames (${hud} HUD readings, ${(busy * 1000 / Math.max(1, frames)).toFixed(1)} ms a frame)`);
  const out = opt("--out", null);
  if (out) fs.writeFileSync(out, file);
  const review = opt("--review", null);
  if (review) fs.writeFileSync(review, build_review(file, opt("--lang", "ja")));
  process.exit(0);
}
