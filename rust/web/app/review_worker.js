// One worker of a recording's analysis: it reads its time range of the file (demuxed by the
// analysis core, decoded by WebCodecs: `media.js`) through its own instance of the core
// (`RangeAnalyzer`) and hands back the battles that started in the range. Several of these run
// side by side (`review_job.js`); nothing leaves the browser.
import init, { RangeAnalyzer, RecordingProbe, probe_times, set_data_file } from "./pkg/s3_web.js";
import { handCore } from "./data.js";
import { openVideo, decoderConfig, frames, keyFrameAt, FrameReader } from "./media.js";

const W = 1280, H = 720;
let cancelled = false;
let wasm = null;
const boot = () => (wasm = wasm || init({ module_or_path: new URL("./pkg/s3_web_bg.wasm", import.meta.url) }));

// What the file is and whether it can be read here; where the game is in its picture and how
// bright it is (a couple of dozen key frames spread over the recording).
async function probe(m) {
  await boot();
  let video, info;
  try {
    ({ video, info } = openVideo(m.file, ""));
  } catch (e) {
    return { error: "container", detail: String(e && e.message || e) };
  }
  const hints = video.hints_json();
  const dc = await decoderConfig(video, info, m.decoder);
  if (!dc.ok) {
    video.free();
    return { error: dc.why === "no-webcodecs" ? "webcodecs" : "codec", detail: info.codec_name, info };
  }
  const rp = new RecordingProbe();
  const times = probe_times(info.duration);
  const reader = new FrameReader(null, 0, 0);
  let got = 0;
  for (let i = 0; i < times.length && !cancelled; i++) {
    const f = await keyFrameAt(video, dc.config, times[i]);
    if (!f) continue;
    try {
      const px = await reader.read(f);
      rp.add(i, px.data, px.width, px.height);
      got++;
    } catch (e) { /* a frame that cannot be read back says nothing */ } finally {
      f.close();
    }
    postMessage({ type: "progress", part: (i + 1) / times.length });
  }
  const res = JSON.parse(rp.result_json());
  rp.free();
  video.free();
  if (!got) return { error: "decode", detail: info.codec_name, info };
  return { info, hints, crop: res.crop, white: res.white, hardware: dc.config.hardwareAcceleration };
}

async function run(m) {
  await boot();
  await handCore(set_data_file, { positions: false });
  const { video, info } = openVideo(m.file, m.hints || "");
  const dc = await decoderConfig(video, info, m.cfg.decoder);
  if (!dc.ok) throw new Error("the video cannot be decoded here");
  const an = new RangeAnalyzer(m.cfg.label, JSON.stringify(m.range), m.cfg.hud, m.cfg.between, m.cfg.white || 0, m.cfg.epoch || 0);
  const reader = new FrameReader(m.cfg.crop || null, W, H);
  let lastNote = 0, decoded = 0;
  const t0 = performance.now();
  try {
    for await (const f of frames(video, dc.config, m.range.start)) {
      decoded++;
      const t = f.timestamp / 1e6;
      if (cancelled) { f.close(); break; }
      if (!an.wants(t)) { f.close(); continue; }
      const px = await reader.read(f);
      f.close();
      if (an.feed(t, px.data, px.width, px.height)) break;
      const now = performance.now();
      if (now - lastNote > 400) {
        lastNote = now;
        postMessage({ type: "progress", done: an.progress() });
      }
    }
  } finally {
    video.free();
  }
  if (cancelled) { an.free(); return null; }
  const bytes = an.finish();
  const stats = JSON.parse(an.stats_json());
  stats.decoded = decoded;
  stats.wall_ms = performance.now() - t0;
  stats.direct = reader.direct;
  an.free();
  return { bytes, stats };
}

onmessage = async (e) => {
  const m = e.data;
  if (m.type === "cancel") { cancelled = true; return; }
  try {
    if (m.type === "probe") {
      postMessage({ type: "probed", result: await probe(m) });
    } else if (m.type === "run") {
      const r = await run(m);
      if (!r) postMessage({ type: "cancelled" });
      else postMessage({ type: "done", bytes: r.bytes, stats: r.stats }, [r.bytes.buffer]);
    }
  } catch (err) {
    postMessage({ type: "failed", error: String(err && err.message || err) });
  }
};
