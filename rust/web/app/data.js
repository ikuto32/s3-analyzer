// The data files the analysis reads (glyph fonts, icon models, the stage index, stage 3D models,
// the networks), fetched from the site's `data/` folder. `data/manifest.json` lists what the site
// has (a static host cannot be asked what is in a folder): a file that is not listed is not
// fetched, so a site built without a group of files (icons, stage drawings, positions) simply
// works without them. Large JSON files are stored gzip-compressed and unpacked here. Hosts cap
// the size of a file (Cloudflare Pages: 25 MiB), so a site stores a larger file in parts
// (`<name>.p0`, `<name>.p1`, ...: the manifest lists their sizes and the SHA-256 of the whole) and
// they are put together here.
// Works in pages and in workers.
import { appUrl, dataUrl, manifest } from "./env.js";
import { unpack } from "./zip.js";

/// The site's list of data files (`env.js`): without one, files are fetched by name and a missing
/// one is a failed fetch.
export { manifest };

/// Whether the site has the data file (true when the site has no list to tell).
export async function has(rel) {
  const m = await manifest();
  return !m || !!m.files[rel];
}

/// The site's data files whose paths start with `prefix`.
export async function list(prefix) {
  const m = await manifest();
  return m ? Object.keys(m.files).filter((k) => k.startsWith(prefix)) : [];
}

const hex = (buf) => [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");

// the parts of the file stored at `url`, put together: each part must have the size the manifest
// lists and the whole its hash (a part the browser kept from an older build of the site would
// pass the sizes and make a broken file)
async function joinParts(url, sizes, sha256, name, onProgress, cache) {
  const total = sizes.reduce((a, b) => a + b, 0);
  const out = new Uint8Array(total);
  const at = [];
  let off = 0;
  for (const size of sizes) { at.push(off); off += size; }
  let loaded = 0;
  await Promise.all(sizes.map(async (size, k) => {
    const r = await fetch(`${url}.p${k}`, cache ? { cache } : undefined);
    if (!r.ok) throw new Error(`${name}: part ${k}: ${r.status}`);
    let n = 0;
    if (onProgress && r.body) {
      const reader = r.body.getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        if (n + value.length > size) throw new Error(`${name}: part ${k} is larger than listed`);
        out.set(value, at[k] + n);
        n += value.length;
        loaded += value.length;
        onProgress(loaded, total);
      }
    } else {
      const b = new Uint8Array(await r.arrayBuffer());
      if (b.length <= size) out.set(b, at[k]);
      n = b.length;
    }
    if (n !== size) throw new Error(`${name}: part ${k} is ${n} bytes, ${size} listed`);
  }));
  if (sha256 && self.crypto && crypto.subtle && hex(await crypto.subtle.digest("SHA-256", out)) !== sha256) {
    throw new Error(`${name}: the parts do not make the file the site lists`);
  }
  return out;
}

// (once more past the browser's cache when the parts did not fit: a site built again keeps the
// names of its parts)
async function fetchParts(url, sizes, sha256, name, onProgress) {
  try {
    return await joinParts(url, sizes, sha256, name, onProgress, null);
  } catch (e) {
    return joinParts(url, sizes, sha256, name, onProgress, "reload");
  }
}

/// A data file's bytes. `onProgress(loaded, total)` is called while a large file comes in.
export async function fetchBytes(rel, onProgress) {
  const m = await manifest();
  const entry = m ? m.files[rel] : null;
  if (m && !entry) throw new Error(`${rel}: not in this site`);
  const packed = !!(entry && entry.gz);
  if (entry && entry.parts) {
    const whole = await fetchParts(dataUrl(packed ? rel + ".gz" : rel), entry.parts, entry.sha256, rel, onProgress);
    return packed && whole[0] === 0x1f && whole[1] === 0x8b ? unpack(whole) : whole;
  }
  const r = await fetch(dataUrl(packed ? rel + ".gz" : rel));
  if (!r.ok) throw new Error(`${rel}: ${r.status}`);
  let bytes;
  const total = packed ? entry.gz : entry ? entry.size : +r.headers.get("content-length") || 0;
  if (onProgress && r.body && total > 1 << 20) {
    const reader = r.body.getReader();
    const parts = [];
    let n = 0;
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      parts.push(value);
      n += value.length;
      onProgress(n, total);
    }
    bytes = new Uint8Array(n);
    let at = 0;
    for (const p of parts) { bytes.set(p, at); at += p.length; }
  } else {
    bytes = new Uint8Array(await r.arrayBuffer());
  }
  // (a host that already unpacked the file on the way hands it over plain)
  if (packed && bytes[0] === 0x1f && bytes[1] === 0x8b) bytes = await unpack(bytes);
  return bytes;
}

/// Whether the site stores one of the app's own files (by its path in the app folder, as
/// `vendor/ort/...wasm`) in parts: such a file cannot be fetched by its name.
export async function appInParts(rel) {
  const m = await manifest();
  return !!(m && m.app && m.app[rel]);
}

/// One of the app's own files, whole (put together when the site stores it in parts).
export async function fetchAppBytes(rel, onProgress) {
  const m = await manifest();
  const e = m && m.app ? m.app[rel] : null;
  if (e) return fetchParts(appUrl(rel), e.parts, e.sha256, rel, onProgress);
  const r = await fetch(appUrl(rel));
  if (!r.ok) throw new Error(`${rel}: ${r.status}`);
  return new Uint8Array(await r.arrayBuffer());
}

async function fetchJson(rel) {
  return JSON.parse(new TextDecoder().decode(await fetchBytes(rel)));
}

// what the analysis core is handed besides the glyph fonts, when the site has it
const CORE_FILES = [
  "stage/stages.json", "assets/WeaponInfoMain.json",
  "models/hud/sb_icons.json", "models/hud/gear_icons.json", "models/hud/overtime_label.json",
  "models/eval/live.json", "models/eval/players.json",
];

let warmed = false;
/// What the live analysis asks for when it starts (the analysis core, the glyph fonts and the other
/// files `handCore` hands it: about 12 MB of a site's first visit), asked for ahead of time, so
/// that they wait in the browser's cache when the player presses start. Nothing is kept here, and
/// a file that cannot be had is the analysis' own to report. Only on a built site (a local host
/// answers at once), and never against the player's wish to save data.
export async function warmCore() {
  if (warmed) return;
  warmed = true;
  try {
    const m = await manifest();
    if (!m || m.static !== true || (navigator.connection && navigator.connection.saveData)) return;
    const urls = [appUrl("worker.js"), appUrl("pkg/s3_web.js"), appUrl("pkg/s3_web_bg.wasm")];
    for (const rel of ["glyphs/fonts.json", ...CORE_FILES]) {
      const e = m.files[rel];
      if (e && !e.parts) urls.push(dataUrl(e.gz ? rel + ".gz" : rel));
    }
    await Promise.all(urls.map((u) => fetch(u, { priority: "low" }).then((r) => (r.ok ? r.arrayBuffer() : null)).catch(() => null)));
  } catch (e) { /* the analysis fetches them itself */ }
}

/// Hand the analysis core its data files (`set(path, bytes)`: the wasm module's `set_data_file`).
/// The glyph fonts are needed (an error without them); the rest is used when the site has it.
/// Returns `{ missing: [paths the site lacks], stages: [stage keys that have a 3D model] }`.
export async function handCore(set, opts = {}) {
  const note = opts.onNote || (() => {});
  set("glyphs/fonts.json", await fetchBytes("glyphs/fonts.json", opts.onProgress));
  const optional = [...CORE_FILES, ...(opts.more || [])];
  const missing = [];
  await Promise.all(optional.map(async (p) => {
    try { set(p, await fetchBytes(p)); } catch (e) { missing.push(p); }
  }));
  // the flat weapon icons, on a site that has them (the scoreboard's weapons are read with them
  // only when the learnt reader `models/hud/sb_icons.json` is missing; a site built without the
  // icons lists none, and neither they nor the table that names them are asked for)
  let icons = await list("assets/weapon_flat/");
  if (!icons.length && !(await manifest()) && !missing.includes("assets/WeaponInfoMain.json")) {
    // a site without a list: the names come from the weapon table
    try {
      const info = await fetchJson("assets/WeaponInfoMain.json");
      icons = info.filter((w) => w.Type === "Versus" && w.__RowId).map((w) => `assets/weapon_flat/Path_Wst_${w.__RowId}.png`);
    } catch (e) { /* no table: no icons */ }
  }
  let n = 0;
  await Promise.all(icons.map(async (p) => { try { set(p, await fetchBytes(p)); n++; } catch (e) { /* one icon less */ } }));
  note("icons", n);
  // stages the site has a 3D model of
  let stages = (await list("position/models/")).filter((k) => k.endsWith("/model.json")).map((k) => k.split("/")[2]);
  if (opts.positions === false) stages = [];
  await Promise.all(stages.map(async (k) => { try { set(`position/models/${k}/model.json`, await fetchBytes(`position/models/${k}/model.json`)); } catch (e) { /* listed but unreadable */ } }));
  return { missing, stages };
}
