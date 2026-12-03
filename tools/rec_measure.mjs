// What recording a battle costs the live page: the page reads one battle at its own speed (the site in
// dist/, a stand-in capture card playing a recording of the battle, its sound too), once with
// 「試合を録画する」 on and once off. For each: the browser's CPU (all its processes), the frames
// analysed a second, the HUD readings a second during the battle (`hudRate`: while the HUD shows;
// `readingsPerSec`: over the whole battle, whose death screens and map have none), the GPU's video
// encoder, the battle's numbers (kills, deaths, specials, counts, result) and the recording kept
// (format, whether the graphics hardware encoded it, size, length).
//   node tools/rec_measure.mjs <out folder> [--clip FILE] [--only rec|norec] [--label NAME] [--headless]
// --clip: a recording of a whole battle (default rust/web/app/test/clips/battle.mp4); S3_BROWSER
// chooses the browser (Edge by default). Windows only (CPU and GPU from its counters). Run nothing
// else heavy meanwhile: each run takes as long as the battle (about 7 minutes).
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { Browser, Page, serve } from "./ui_check.mjs";

const args = process.argv.slice(2);
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = path.resolve(args[0] && !args[0].startsWith("--") ? args[0] : "data/rec_measure");
const opt = (k, d) => { const i = args.indexOf(k); return i >= 0 ? args[i + 1] : d; };
const clip = path.resolve(opt("--clip", path.join(root, "rust/web/app/test/clips/battle.mp4")));
const only = opt("--only", null);
const label = opt("--label", path.basename(clip, path.extname(clip)));
const headless = args.includes("--headless");
fs.mkdirSync(out, { recursive: true });
process.chdir(root);
const site = await serve("dist");
const clips = await serve(path.dirname(clip), ["--cors"]);
const clipUrl = clips.url + encodeURIComponent(path.basename(clip));

// the capture card: the recording played at its own speed (picture and sound), its stream taken;
// the capturing page's state as the channel carries it, the battle's last state kept
const inject = (record) => `(() => {
  try { localStorage.setItem("s3.record", "${record ? "1" : "0"}"); } catch (e) {}
  const md = navigator.mediaDevices; if (!md) return;
  let named = false;
  const list = () => [
    { deviceId: named ? "v" : "", groupId: "g", kind: "videoinput", label: named ? "Test Capture (0000:0000)" : "" },
    { deviceId: named ? "a" : "", groupId: "g", kind: "audioinput", label: named ? "Test Capture Sound" : "" },
  ];
  md.enumerateDevices = async () => list().map((d) => ({ ...d, toJSON() { return d; } }));
  md.getUserMedia = async () => {
    named = true;
    const v = document.createElement("video");
    v.crossOrigin = "anonymous"; v.playsInline = true; v.loop = false; v.volume = 0.0001;
    v.src = ${JSON.stringify(clipUrl)};
    await new Promise((res, rej) => { v.onloadeddata = res; v.onerror = () => rej(new DOMException("clip", "NotReadableError")); });
    await v.play();
    window.__clip = v;
    return v.captureStream();
  };
  const ch = new BroadcastChannel("s3-live");
  window.__m = { n: 0 };
  ch.onmessage = (e) => {
    if (!e.data || e.data.t !== "state") return;
    try {
      const s = JSON.parse(e.data.json);
      window.__st = s;
      const b = s.battle;
      if (b && b.t_start != null && !b.finalized && s.timeline && s.timeline.length) {
        const tl = s.timeline.filter((r) => r[0] >= b.t_start);
        window.__m = { n: tl.length, first: tl.length ? tl[0][0] : null, last: tl.length ? tl[tl.length - 1][0] : null, index: b.index };
      }
    } catch (x) {}
  };
})();`;

// the CPU seconds of the browser's processes so far (all those started with its profile)
function cpuOf(profile) {
  const ps = `$t = 0; Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like '*${profile.replace(/'/g, "''")}*' } | ForEach-Object { $p = Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue; if ($p) { $t += $p.TotalProcessorTime.TotalSeconds } }; $t`;
  try { return parseFloat(execFileSync("powershell.exe", ["-NoProfile", "-Command", ps], { encoding: "utf8" }).trim()) || 0; } catch (e) { return NaN; }
}
// the GPU's video encoder and 3D use now (Windows' counters, percent; null when not told)
function gpuNow() {
  const ps = `$s = (Get-Counter '\\GPU Engine(*)\\Utilization Percentage' -ErrorAction SilentlyContinue).CounterSamples; $enc = ($s | Where-Object { $_.InstanceName -like '*videoencode*' } | Measure-Object CookedValue -Sum).Sum; $d3 = ($s | Where-Object { $_.InstanceName -like '*engtype_3d*' } | Measure-Object CookedValue -Sum).Sum; "$enc $d3"`;
  try { const [e, d] = execFileSync("powershell.exe", ["-NoProfile", "-Command", ps], { encoding: "utf8" }).trim().split(/\s+/).map(Number); return { encode: e, d3: d }; } catch (e) { return null; }
}

async function run(record) {
  const b = await Browser.launch({ headed: !headless });
  const p = await Page.open(b, { width: 1400, height: 900, inject: inject(record) });
  await p.goto(site.url + "live.html?lang=ja");
  await p.until(`!!document.querySelector("#ask_devices") || !!document.querySelector("#start")`, 30000);
  await new Promise((r) => setTimeout(r, 2500));
  if (await p.eval(`(() => { const e = document.querySelector("#ask_devices"); return !!e && e.offsetParent !== null; })()`)) await p.press("#ask_devices");
  await p.until(`document.querySelector("#start") && document.querySelector("#start").offsetParent !== null`, 10000);
  await p.press("#start");
  const t0 = Date.now(), cpu0 = cpuOf(b.dir);
  const rates = [], gpu = [], recText = [];
  // until the battle is over (in the session's list) or 10 minutes
  while (Date.now() - t0 < 10 * 60 * 1000) {
    await new Promise((r) => setTimeout(r, 5000));
    const s = await p.eval(`(() => { const s = window.__st || {}; const st = (document.querySelector("#status") || {}).textContent || ""; const m = /(\\d+(?:\\.\\d+)?)\\s*枚/.exec(st); return { history: (s.history || []).length, rate: m ? +m[1] : null, playing: window.__clip ? !window.__clip.paused : null, rec: (document.querySelector("#rec_state") || {}).textContent || "", problem: (document.querySelector("#rec_problem") || {}).textContent || "" }; })()`).catch(() => ({}));
    if (s.rate != null) rates.push(s.rate);
    const g = gpuNow();
    if (g) gpu.push(g);
    if (s.rec) recText.push(s.rec);
    if (s.history > 0) break;
  }
  const wall = (Date.now() - t0) / 1000;
  const cpu = cpuOf(b.dir) - cpu0;
  // a moment for the recording to be written whole
  await new Promise((r) => setTimeout(r, 5000));
  const res = await p.eval(`(async () => {
    const s = window.__st || {};
    const h = (s.history || [])[0] || null;
    let kept = [];
    try { const d = await (await navigator.storage.getDirectory()).getDirectoryHandle("live-rec"); for await (const [n, f] of d.entries()) if (n.endsWith(".json")) kept.push(JSON.parse(await (await f.getFile()).text())); } catch (e) {}
    // the HUD readings a second while the HUD shows (the finished battle's flow: breaks over 0.35 s
    // are the death screens and the map)
    const tl = s.timeline || [];
    let k = 0, dt = 0;
    for (let i = 1; i < tl.length; i++) { const d = tl[i][0] - tl[i - 1][0]; if (d > 0 && d < 0.35) { k++; dt += d; } }
    return { battle: h ? { kills: h.kills, deaths: h.deaths, specials: h.specials, count: [h.count_ours, h.count_theirs], result: h.result, finalized: h.finalized } : null, readings: window.__m, hudRate: dt ? k / dt : null, rec: document.querySelector("#rec_state").textContent, problem: document.querySelector("#rec_problem").textContent, kept, estimate: await navigator.storage.estimate(), ua: navigator.userAgent };
  })()`);
  await p.shot(path.join(out, `${label}_${record ? "rec" : "norec"}.png`), { full: false }).catch(() => {});
  const problems = p.events.filter((e) => e.kind === "console" || e.kind === "request").map((e) => e.kind + " " + e.text.slice(0, 200));
  await b.close();
  const m = res.readings || {};
  const perSec = m.n && m.last > m.first ? (m.n - 1) / (m.last - m.first) : null;
  const avg = (xs) => xs.length ? xs.reduce((a, x) => a + x, 0) / xs.length : null;
  return {
    label, record, wall, cpu, cores: cpu / wall, rateMean: avg(rates), rateMin: rates.length ? Math.min(...rates) : null,
    gpuEncode: avg(gpu.map((g) => g.encode).filter((x) => isFinite(x))), gpu3d: avg(gpu.map((g) => g.d3).filter((x) => isFinite(x))),
    readingsPerSec: perSec, ...res, recSeen: recText.filter((x, i, a) => a.indexOf(x) === i).slice(-4), problems,
  };
}

const results = [];
for (const record of only === "rec" ? [true] : only === "norec" ? [false] : [true, false]) {
  const r = await run(record);
  console.log(JSON.stringify(r, null, 1).slice(0, 2500));
  results.push(r);
  fs.writeFileSync(path.join(out, `measure_${label}.json`), JSON.stringify(results, null, 1));
}
site.stop(); clips.stop();
process.exit(0);
