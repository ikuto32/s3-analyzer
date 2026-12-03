// Replay a recording through the browser analyzer (the wasm build) in Node, to check it against the
// native analysis and to time it:
//   node rust/web/app/test/replay.mjs VIDEO [--start S] [--duration D] [--fps 10] [--out FILE]
//        [--lang en] [--state FILE]   (the texts' language; the dashboard state at the end, as the page gets it)
//        [--crop X:Y:W:H]             (the game's part of each frame, e.g. 0:0:1440:810 for a recorded stream)
//        [--fonts FILE]               (glyph fonts to read with instead of data/glyphs/fonts.json)
//        [--gear FILE]                (gear icon model instead of data/models/hud/gear_icons.json)
//        [--no-assets]                (without the icons of data/assets, as the public site reads: names only)
// The layout editor's sample battle (sample/state.json, sample/state_en.json) is the state at the
// end of the test battle, read as the public site reads it:
//   node rust/web/app/test/replay.mjs rust/web/app/test/clips/battle.mp4 --no-assets --state rust/web/app/sample/state.json
//   node rust/web/app/test/replay.mjs rust/web/app/test/clips/battle.mp4 --no-assets --lang en --state rust/web/app/sample/state_en.json
// Frames come from ffmpeg (1280x720 RGBA); data files from the project's data/ folder.
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { initSync, Analyzer, set_data_file, version } from "../pkg/s3_web.js";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../../../..");
const data = path.join(root, "data");

const args = process.argv.slice(2);
const opt = (name, def) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : def;
};
const video = args[0];
const start = parseFloat(opt("--start", "0"));
const duration = opt("--duration", null);
const fps = parseFloat(opt("--fps", "10"));
const out = opt("--out", null);
const lang = opt("--lang", "ja");
const stateOut = opt("--state", null);
const crop = opt("--crop", null);
const fonts = opt("--fonts", null);
const gear = opt("--gear", null);

initSync({ module: fs.readFileSync(path.join(here, "../pkg/s3_web_bg.wasm")) });
console.error(`analysis core ${version()}`);

// the data files the page hands over
const hand = (rel) => set_data_file(rel, fs.readFileSync(path.join(data, rel)));
if (fonts) set_data_file("glyphs/fonts.json", fs.readFileSync(fonts));
else hand("glyphs/fonts.json");
hand("stage/stages.json");
const assets = !process.argv.includes("--no-assets");
if (assets) hand("assets/WeaponInfoMain.json");
for (const f of ["models/eval/live.json", "models/eval/players.json", "models/hud/sb_icons.json", "models/hud/gear_icons.json"]) if (fs.existsSync(path.join(data, f))) hand(f);
if (gear) set_data_file("models/hud/gear_icons.json", fs.readFileSync(gear));
if (assets) for (const f of fs.readdirSync(path.join(data, "assets/weapon_flat"))) hand(`assets/weapon_flat/${f}`);

const an = new Analyzer(fps, fps, path.basename(video), []);
an.set_lang(lang);
const W = 1280, H = 720, FRAME = W * H * 4;
const ff = ["-v", "error", "-ss", String(start), "-i", video];
if (duration) ff.push("-t", duration);
const cropF = crop ? (([x, y, w, h]) => `crop=${w}:${h}:${x}:${y},`)(crop.split(":")) : "";
ff.push("-vf", `fps=${fps},${cropF}scale=${W}:${H}`, "-f", "rawvideo", "-pix_fmt", "rgba", "-");
const proc = spawn("ffmpeg", ff, { stdio: ["ignore", "pipe", "inherit"] });

// one frame buffer filled chunk by chunk (concatenating 3.7 MB frames per chunk was the bottleneck)
const frame = Buffer.alloc(FRAME);
let fill = 0;
let n = 0;
let busy = 0;
const t0 = Date.now();
const step = 1 / fps;
proc.stdout.on("data", (chunk) => {
  let off = 0;
  while (off < chunk.length) {
    const take = Math.min(FRAME - fill, chunk.length - off);
    chunk.copy(frame, fill, off, off + take);
    fill += take;
    off += take;
    if (fill < FRAME) break;
    fill = 0;
    const t = start + n * step;
    const a = performance.now();
    an.feed(t, frame, W, H);
    busy += performance.now() - a;
    n += 1;
    if (n % 600 === 0) {
      const s = JSON.parse(an.stats_json());
      console.error(`t=${t.toFixed(0)}s frames ${n}  HUD ${s.hud_ms.toFixed(1)} ms  battles ${s.battles}  scene ${s.scene}`);
    }
  }
});
proc.on("close", () => {
  an.finish();
  const s = JSON.parse(an.stats_json());
  const wall = (Date.now() - t0) / 1000;
  console.error(`done: ${n} frames (${(n * step).toFixed(0)} s of video) in ${wall.toFixed(0)} s; analysis busy ${(busy / 1000).toFixed(1)} s = ${(busy / n).toFixed(2)} ms/frame; HUD ${s.hud_ms.toFixed(2)} ms`);
  const doc = JSON.parse(an.battles_json(false));
  for (const b of doc.battles) {
    console.error(`  battle ${b.index}: ${b.rule} ${b.stage} ${b.result} ${b.our_count}-${b.their_count} kills ${b.my_kills} deaths ${b.my_deaths} t ${b.t_start?.toFixed(1)}..${b.t_end?.toFixed(1)}`);
  }
  if (out) fs.writeFileSync(out, an.battles_json(true));
  if (stateOut) fs.writeFileSync(stateOut, an.state_json());
});
