// The win/loss analysis page's worker: reads the player's own stat.ink export (the file chosen
// on the page; it stays in the browser) and explains its battles against what the site ships of
// everyone's battles: one file per band of X power (`data/models/statink/`), of which the band
// nearest to the player's own range is fetched.
//   in:  { type: "run", file }
//   out: { type: "progress", step: "read" | "model" | "explain" }
//        { type: "done", json, summary }     the analysis as the page shows it
//        { type: "failed", code, detail }    code: not_export | no_model | no_ranked | failed
import init, { MyExport } from "./pkg/s3_web.js";
import { fetchBytes, has } from "./data.js";

let booted = null;
const boot = () => booted || (booted = init({ module_or_path: new URL("./pkg/s3_web_bg.wasm", import.meta.url) }));

class Failed extends Error {
  constructor(code, detail) { super(code); this.code = code; this.detail = detail || ""; }
}

onmessage = async (e) => {
  const m = e.data;
  if (m.type !== "run") return;
  let ex = null;
  try {
    await boot();
    postMessage({ type: "progress", step: "read" });
    const bytes = new Uint8Array(await m.file.arrayBuffer());
    try { ex = new MyExport(bytes); } catch (err) { throw new Failed("not_export", String(err && err.message || err)); }
    const summary = JSON.parse(ex.summary_json());
    if (!summary.ranked) throw new Failed("no_ranked");
    postMessage({ type: "progress", step: "model" });
    if (!(await has("models/statink/global.json"))) throw new Failed("no_model");
    let band;
    try {
      const index = new TextDecoder().decode(await fetchBytes("models/statink/global.json"));
      const file = ex.pick_band(index);
      if (!file) throw new Error("no band");
      band = await fetchBytes("models/statink/" + file);
    } catch (err) { throw new Failed("no_model", String(err && err.message || err)); }
    postMessage({ type: "progress", step: "explain" });
    // (the time of day is by this computer's clock)
    const json = ex.explain(band, -new Date().getTimezoneOffset());
    postMessage({ type: "done", json, summary });
  } catch (err) {
    postMessage({ type: "failed", code: err instanceof Failed ? err.code : "failed", detail: err instanceof Failed ? err.detail : String(err && err.message || err) });
  } finally {
    if (ex) ex.free();
  }
};
