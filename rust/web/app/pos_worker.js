// Stage position in the browser: ALIKED (keypoints) and LightGlue (matching) run in
// onnxruntime-web on the GPU (WebGPU; the CPU when there is none), the rest (which model images
// to match, the camera pose, the place on the stage drawing) in the s3 core compiled to
// WebAssembly. Two kinds of work:
//   job     one 1280x720 RGBA frame of a live capture (from the analysis worker)
//   battle  a whole battle of a recording: this worker decodes the recording itself (`media.js`)
//           and places the player once a second, four times a second in the seconds before a
//           splat (the review page, after the battles have been read)
import * as ort from "./vendor/ort/ort.webgpu.bundle.min.mjs";
import init, { StageLocalizer, BattlePositions, set_data_file } from "./pkg/s3_web.js";
import { fetchBytes, has, appInParts, fetchAppBytes } from "./data.js";
import { openVideo, decoderConfig, frames, FrameReader } from "./media.js";

const W = 1280, H = 720;
ort.env.wasm.wasmPaths = new URL("./vendor/ort/", import.meta.url).href;
// (the runtime's remarks about how it placed a network's parts are not errors: only errors are told)
ort.env.logLevel = "error";
const ORT_WASM = "vendor/ort/ort-wasm-simd-threaded.asyncify.wasm";
// several threads for the parts that run on the CPU when the page is cross-origin isolated (the
// host's headers, or the site's service worker where the host sends none)
ort.env.wasm.numThreads = self.crossOriginIsolated ? Math.max(1, Math.min(8, (navigator.hardwareConcurrency || 4) - 2)) : 1;
let aliked = null, lightglue = null, device = "";
const params = new URL(location.href).searchParams;
// model images matched per frame when the networks run on the CPU: 3 of the 6 keep the fixes
// within ~30 px of the native ones at ~4 s a frame (8 threads); with 2, some fixes land 100-200 px off
const maxCpuCandidates = 3;
const locs = new Map(); // stage -> StageLocalizer | null (no model)
let stages = null;

const withTimeout = (p, ms, msg) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error(msg)), ms))]);

// whether a WebGPU device can be made, tried once before any network is loaded (once
// onnxruntime-web has tried WebGPU and failed, its CPU sessions never finish loading either).
// OBS 33's browser source (CEF 150) lists the GPU but cannot make a device: its Dawn compiles the
// shaders with DXC by default, and OBS ships neither dxil.dll nor dxcompiler.dll ("DynamicLib.Open:
// dxil.dll Windows Error: 87"). OBS started with `--disable-dawn-features=use_dxc` makes Dawn use
// FXC (d3dcompiler_47.dll, which Chromium has already loaded from System32 for ANGLE): the
// networks then run on the GPU there too, as fast as with DXC (~0.8 s a fix) and with the same
// fixes; only the first fix after loading takes longer (5-10 s, the shaders compile).
let gpuOk = null;
async function webgpuUsable() {
  if (gpuOk != null) return gpuOk;
  gpuOk = false;
  if (!("gpu" in navigator) || params.get("pos") === "cpu") return false;
  try {
    const ad = await withTimeout(navigator.gpu.requestAdapter(), 10000, "the adapter does not answer");
    if (!ad) return false;
    const dev = await withTimeout(ad.requestDevice(), 10000, "the device does not answer");
    dev.destroy();
    gpuOk = true;
  } catch (e) {
    const why = String(e.message || e).split("\n")[0].slice(0, 160);
    // the DXC DLLs OBS does not ship (see above)
    const hint = /dxil\.dll|dxcompiler\.dll/i.test(why) ? " (OBS: start it with --disable-dawn-features=use_dxc for the GPU)" : "";
    postMessage({ type: "log", msg: `positions: no usable GPU, on the CPU (${why})${hint}` });
  }
  return gpuOk;
}

// a network on the GPU (WebGPU) when a device can be made, else on the CPU
async function session(path) {
  const bytes = await fetchBytes(path);
  const eps = (await webgpuUsable()) ? ["webgpu", "wasm"] : ["wasm"];
  for (const ep of eps) {
    try {
      const create = ort.InferenceSession.create(bytes.slice(), { executionProviders: [ep], graphOptimizationLevel: "all", logSeverityLevel: 3 });
      const s = ep === "webgpu" ? await withTimeout(create, 30000, "WebGPU not ready after 30 s") : await create;
      return { s, ep };
    } catch (e) {
      postMessage({ type: "log", msg: `positions: ${path.split("/").pop()} does not open on ${ep} (${e.message || e})` });
      if (ep === "wasm") throw e;
    }
  }
}

// which GPU the page gets (reported once, for the shared status)
async function gpuName() {
  if (!("gpu" in navigator)) return "no WebGPU";
  try {
    const ad = await withTimeout(navigator.gpu.requestAdapter(), 10000, "no answer");
    if (!ad) return "no WebGPU adapter";
    const i = ad.info || {};
    return `WebGPU ${[i.vendor, i.architecture, i.description].filter(Boolean).join(" ") || "yes"}`;
  } catch (e) {
    return `WebGPU error (${e.message || e})`;
  }
}

async function boot() {
  await init({ module_or_path: new URL("./pkg/s3_web_bg.wasm", import.meta.url) });
  const stagesJson = await fetchBytes("stage/stages.json");
  set_data_file("stage/stages.json", stagesJson);
  stages = JSON.parse(new TextDecoder().decode(stagesJson)).stages || [];
  // the map screen's marks (a battle of a recording: frames with the map open are no stage views)
  for (const f of ["position/templates/map_close.png", "position/templates/map_start_button.png"]) {
    try { set_data_file(f, await fetchBytes(f)); } catch (e) { /* map screens are then localised too */ }
  }
  // the runtime's own WebAssembly file (29 MB): a site on a host that caps the size of a file
  // holds it in parts, and the runtime is handed the whole instead of fetching it by its name
  if (await appInParts(ORT_WASM)) ort.env.wasm.wasmBinary = (await fetchAppBytes(ORT_WASM)).buffer;
  // without a GPU the networks take the CPU from everything else (OBS, the game capture): half the
  // threads, a fix every several seconds instead of a busy machine
  if (!(await webgpuUsable())) ort.env.wasm.numThreads = Math.min(4, ort.env.wasm.numThreads);
  postMessage({ type: "log", msg: `positions: ${await gpuName()} / ${gpuOk ? "GPU" : "CPU"} / threads ${ort.env.wasm.numThreads}${self.crossOriginIsolated ? "" : " (not isolated)"}` });
  // the WebGPU export (tools/stage3d/export_onnx_gpu.py: no SELU, no int64 gathers; the same
  // keypoints and descriptors), else the original
  let a;
  if (await has("models/position/aliked_full_gpu.onnx")) {
    try { a = await session("models/position/aliked_full_gpu.onnx"); } catch (e) { a = await session("models/position/aliked_full.onnx"); }
  } else {
    a = await session("models/position/aliked_full.onnx");
  }
  const l = await session("models/position/lightglue_aliked.onnx");
  aliked = a.s; lightglue = l.s;
  device = a.ep === l.ep ? (a.ep === "webgpu" ? "GPU" : "CPU") : `ALIKED ${a.ep} / LightGlue ${l.ep}`;
  postMessage({ type: "ready", device });
}

// the stage's model files and drawing (for the stage outline), once
async function localizer(stage) {
  if (locs.has(stage)) return locs.get(stage);
  locs.set(stage, null);
  try {
    for (const f of ["model.json", "centroids.f32", "points.bin", "frames.bin"]) {
      set_data_file(`position/models/${stage}/${f}`, await fetchBytes(`position/models/${stage}/${f}`));
    }
    const sm = stages.find(s => s.key === stage);
    if (sm && sm.file) {
      // the stage drawing (the stage's outline: fixes off the stage are refused), when the site has it
      const rel = sm.file.replace(/\\/g, "/").replace(/^\/?data\//, "");
      try { set_data_file(rel, await fetchBytes(rel)); } catch (e) { /* no outline check */ }
    }
    const loc = new StageLocalizer(stage);
    locs.set(stage, loc);
    postMessage({ type: "log", msg: `positions: ${stage} model loaded (${loc.model_images()} images)` });
    return loc;
  } catch (e) {
    postMessage({ type: "warn", id: "ui.warn.pos_model", params: { stage, err: String(e.message || e) } });
    return null;
  }
}

function imageTensor(rgba) {
  const plane = W * H;
  const data = new Float32Array(3 * plane);
  for (let i = 0, p = 0; i < plane; i++, p += 4) {
    data[i] = rgba[p] / 255;
    data[plane + i] = rgba[p + 1] / 255;
    data[2 * plane + i] = rgba[p + 2] / 255;
  }
  return new ort.Tensor("float32", data, [1, 3, H, W]);
}

// one frame: the fixes the track releases for it, as JSON `[[t, fix], ...]`
async function locate(loc, rgba, t, resets) {
  const t0 = performance.now();
  const out = await aliked.run({ image: imageTensor(rgba) });
  const t1 = performance.now();
  const kp = out.keypoints.data, sc = out.scores.data, de = out.descriptors.data;
  const nc = loc.prepare(rgba, kp, sc, de, resets);
  if (nc === 0) return "[]";
  const k0 = loc.frame_kp(), d0 = loc.frame_desc();
  const n = k0.length / 2;
  const kpts0 = new ort.Tensor("float32", k0, [1, n, 2]);
  const desc0 = new ort.Tensor("float32", d0, [1, n, 128]);
  // on the CPU only the best-ranked model images are matched (each costs about a second there)
  const use = device === "GPU" ? nc : Math.min(nc, maxCpuCandidates);
  for (let c = 0; c < use; c++) {
    const k1 = loc.cand_kp(c);
    const m = k1.length / 2;
    if (m < 8) continue;
    const r = await lightglue.run({ kpts0, desc0, kpts1: new ort.Tensor("float32", k1, [1, m, 2]), desc1: new ort.Tensor("float32", loc.cand_desc(c), [1, m, 128]) });
    const la = r.log_assignment;
    loc.add_matches(c, la.data, n, m, la.dims[2]);
  }
  const t2 = performance.now();
  const fixes = loc.solve(t);
  postMessage({ type: "timing", ms: performance.now() - t0, aliked: t1 - t0, glue: t2 - t1, candidates: use, of: nc, keypoints: n });
  return fixes;
}

// a battle of a recording: `{ file, hints, crop, white, battle (JSON text of the battle without its
// readings), fps }`. Reports progress and, at the end, the positions as JSON (`BattlePositions`).
let cancelled = new Set();
async function battle(m) {
  const plan = new BattlePositions(m.battle, m.fps || 1, m.white || 0);
  const stage = plan.stage();
  const loc = await localizer(stage);
  if (!loc) return null;
  const { video, info } = openVideo(m.file, m.hints || "");
  const cfg = await decoderConfig(video, info, m.decoder || "software");
  if (!cfg.ok) throw new Error("the video cannot be decoded here");
  const reader = new FrameReader(m.crop || null, W, H);
  const [start, end] = [plan.start(), plan.end()];
  let done = 0, lastNote = 0;
  // (the localiser's track is this battle's alone: a count it has never seen starts it afresh)
  const base = (Math.random() * 1e9) | 0;
  for await (const f of frames(video, cfg.config, start)) {
    const t = f.timestamp / 1e6;
    if (t > end || cancelled.has(m.id)) { f.close(); break; }
    if (!plan.wants(t)) { f.close(); continue; }
    const px = await reader.read(f);
    f.close();
    const rgba = new Uint8Array(px.data);
    // (brightens a dimmed recording; false: the map is open, no stage view)
    if (!plan.check(t, rgba)) continue;
    plan.add(await locate(loc, rgba, t, base + plan.resets()));
    done++;
    const now = performance.now();
    if (now - lastNote > 500) {
      lastNote = now;
      postMessage({ type: "battle_progress", id: m.id, index: m.index, part: Math.min(1, (t - start) / Math.max(1, end - start)), fixes: plan.count(), frames: done });
    }
  }
  video.free();
  return cancelled.has(m.id) ? null : plan.finish();
}

let ready = boot().catch(e => { postMessage({ type: "error", id: "ui.warn.pos_start", params: { err: String(e.message || e) } }); throw e; });

// one piece of work at a time (the networks are not re-entrant)
let chain = Promise.resolve();
onmessage = (e) => {
  const m = e.data;
  if (m.type === "cancel") { cancelled.add(m.id); return; }
  chain = chain.then(async () => {
    if (m.type === "job") {
      let fixes = "[]";
      try {
        await ready;
        const loc = await localizer(m.stage);
        if (loc) fixes = await locate(loc, new Uint8Array(m.rgba), m.t, m.resets);
      } catch (err) {
        postMessage({ type: "log", msg: "positions: " + (err.message || err) });
      }
      postMessage({ type: "result", stage: m.stage, t: m.t, fixes });
    } else if (m.type === "battle") {
      let result = null, error = null;
      try {
        await ready;
        result = await battle(m);
      } catch (err) {
        error = String(err && err.message || err);
      }
      postMessage({ type: "battle_done", id: m.id, index: m.index, result, error });
    }
  });
};
