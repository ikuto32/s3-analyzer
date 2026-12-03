// Test worker: opens a clip with the built-in demuxer, decodes it with WebCodecs and reports what
// came out (see decode.html).
import init from "../pkg/s3_web.js";
import { openVideo, decoderConfig, frames, keyFrameAt, FrameReader } from "../media.js";

const sum = (a) => { let s = 0; for (let i = 0; i < a.length; i += 97) s = (s * 31 + a[i]) >>> 0; return s; };

async function run(url, opts) {
  await init({ module_or_path: new URL("../pkg/s3_web_bg.wasm", import.meta.url) });
  const file = await (await fetch(url)).blob();
  const t0 = performance.now();
  const { video, info } = openVideo(file, "");
  const opened = performance.now() - t0;
  const cfg = await decoderConfig(video, info, opts.prefer);
  const out = { url, info, opened_ms: Math.round(opened), hints: video.hints_json().length, supported: cfg.ok, config: cfg.ok ? { codec: cfg.config.codec, hw: cfg.config.hardwareAcceleration } : cfg };
  if (!cfg.ok) return out;
  // every frame from the start: count, order, the time range
  const t1 = performance.now();
  let n = 0, last = -Infinity, unordered = 0, first = null, w = 0, h = 0, fmt = "";
  const direct = new FrameReader(null, 0, 0), scaled = new FrameReader(null, 1280, 720);
  let dsum = 0, ssum = 0, maxDiff = -1, readMs = 0, reads = 0;
  for await (const f of frames(video, cfg.config, 0)) {
    const t = f.timestamp / 1e6;
    if (first == null) { first = t; w = f.displayWidth; h = f.displayHeight; fmt = f.format; }
    if (t <= last) unordered++;
    last = t;
    if (n % 30 === 0) {
      const a = performance.now();
      const d = await direct.read(f);
      readMs += performance.now() - a;
      reads++;
      dsum = (dsum + sum(d.data)) >>> 0;
      if (n === 60) {
        // the same frame through the canvas: how far the two conversions are apart
        const copy = d.data.slice();
        scaled.direct = false;
        const s = await scaled.read(f);
        if (s.width === d.width && s.height === d.height) {
          let m = 0, tot = 0;
          for (let i = 0; i < copy.length; i += 4) for (let c = 0; c < 3; c++) { const x = Math.abs(copy[i + c] - s.data[i + c]); if (x > m) m = x; tot += x; }
          maxDiff = m;
          out.meanDiff = +(tot / (copy.length * 0.75)).toFixed(3);
        }
        ssum = sum(s.data);
      }
    }
    f.close();
    n++;
  }
  const secs = (performance.now() - t1) / 1000;
  Object.assign(out, { frames: n, first, last, unordered, size: [w, h], format: fmt, decode_fps: Math.round(n / secs), secs: +secs.toFixed(2), direct: direct.direct, read_ms: +(readMs / Math.max(1, reads)).toFixed(2), dsum, ssum, maxDiff });
  // a seek into the middle starts at a key frame and hands out frames from the asked time on
  const mid = info.duration / 2;
  let got = [];
  for await (const f of frames(video, cfg.config, mid)) {
    got.push(+(f.timestamp / 1e6).toFixed(3));
    f.close();
    if (got.length >= 3) break;
  }
  out.seek = { mid: +mid.toFixed(3), got };
  const k = await keyFrameAt(video, cfg.config, mid);
  out.key = k ? +(k.timestamp / 1e6).toFixed(3) : null;
  if (k) k.close();
  return out;
}

onmessage = async (e) => {
  try {
    postMessage({ ok: true, result: await run(e.data.url, e.data.opts || {}) });
  } catch (err) {
    postMessage({ ok: false, error: String(err && err.stack || err) });
  }
};
