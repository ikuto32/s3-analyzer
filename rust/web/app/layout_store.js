// Where the stream layout is kept, and how it travels to another browser (a layout code, a file).
import { host, appUrl } from "./env.js";
import { saveAs } from "./dom.js";
import { pack, unpack } from "./zip.js";
import { normalize } from "./layout_model.js";

// ------------------------------------------------------------------ the saved layout
// Where the layout lives:
//   - in this browser (localStorage `s3.layout`): all there is on a plain web host. Pages of the
//     same browser follow each other's changes at once (a storage event and a BroadcastChannel).
//     OBS's browser source is a browser of its own and keeps its own copy: a layout made
//     elsewhere gets there as a layout code in the page's address (`stream.html?l=<code>`,
//     the editor shows it) or is edited in the OBS page itself (OBS's "Interact" window).
//   - in the local host's file (`s3 app`: data/app/stream_layout.json) when the pages are served
//     by one: every browser on this PC then shares it, and the OBS page follows an editor in any
//     of them within a second.
const KEY = "s3.layout";
const CODE_KEY = "s3.layout.code";
// (made when a layout is first saved or watched: a page that only reads it, the first page, opens none)
let channel;
const lchan = () => (channel !== undefined ? channel : (channel = "BroadcastChannel" in self ? new BroadcastChannel("s3-layout") : null));

function localGet() {
  try {
    const s = localStorage.getItem(KEY);
    return s ? JSON.parse(s) : null;
  } catch (e) {
    return null;
  }
}

function localSet(l) {
  try {
    localStorage.setItem(KEY, JSON.stringify(l));
    return true;
  } catch (e) {
    return false;
  }
}

async function hostLayout() {
  const h = await host();
  return !!(h && h.layout);
}

const b64url = (bytes) => {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
};
const unb64url = (s) => {
  const b = atob(s.replace(/-/g, "+").replace(/_/g, "/"));
  const out = new Uint8Array(b.length);
  for (let i = 0; i < b.length; i++) out[i] = b.charCodeAt(i);
  return out;
};

/// A layout as a short text that fits in a page address (to carry it to another browser).
export async function layoutCode(l) {
  const packed = new Uint8Array(await (await pack(JSON.stringify(normalize(l)), "deflate-raw")).arrayBuffer());
  return "s3l1." + b64url(packed);
}

/// The layout of a layout code, or null when the text is not one.
export async function parseLayoutCode(code) {
  try {
    const m = /^s3l1\.([A-Za-z0-9_-]+)$/.exec(String(code || "").trim());
    if (!m) return null;
    // (a layout is a few kilobytes: a code that unpacks to more than a megabyte is not one)
    const json = new TextDecoder().decode(await unpack(unb64url(m[1]), "deflate-raw", 1 << 20));
    const l = JSON.parse(json);
    return l && Array.isArray(l.panels) ? normalize(l) : null;
  } catch (e) {
    return null;
  }
}

/// The saved layout, or null (none saved yet). On the stage's pages (`o.address`) a layout code in
/// the page's address is taken the first time this browser sees it (and kept from then on: later
/// edits here are not undone by the same address being loaded again).
export async function loadLayout(o = {}) {
  const code = o.address ? new URLSearchParams(location.search).get("l") : null;
  if (code) {
    let seen = null;
    try { seen = localStorage.getItem(CODE_KEY); } catch (e) { /* no storage */ }
    if (seen !== code) {
      const l = await parseLayoutCode(code);
      if (l) {
        await saveLayout(l);
        try { localStorage.setItem(CODE_KEY, code); } catch (e) { /* no storage */ }
        return l;
      }
    }
  }
  if (await hostLayout()) {
    try {
      const r = await fetch(appUrl("api/layout"), { cache: "no-store" });
      if (r.status === 200) return await r.json();
      if (r.status === 204) return localGet();
    } catch (e) { /* the host has gone: this browser's own copy */ }
  }
  return localGet();
}

/// Save the layout; resolves to true when it was stored.
export async function saveLayout(l) {
  let ok = localSet(l);
  if (lchan()) lchan().postMessage({ t: "layout", json: JSON.stringify(l) });
  if (await hostLayout()) {
    try {
      const r = await fetch(appUrl("api/layout"), { method: "PUT", headers: { "Content-Type": "application/json" }, body: JSON.stringify(l) });
      ok = r.ok;
    } catch (e) {
      ok = false;
    }
  }
  return ok;
}

/// Call `fn(layout)` whenever the saved layout is changed by another page.
export function watchLayout(fn, first) {
  let last = first ? JSON.stringify(first) : null;
  const take = (txt) => {
    if (!txt || txt === last) return;
    last = txt;
    try { fn(JSON.parse(txt)); } catch (e) { /* half-written or not JSON: next time */ }
  };
  window.addEventListener("storage", (ev) => { if (ev.key === KEY) take(ev.newValue); });
  if (lchan()) lchan().addEventListener("message", (ev) => { if (ev.data && ev.data.t === "layout") take(ev.data.json); });
  // the local host's file, changed from another browser
  hostLayout().then((yes) => {
    if (!yes) return;
    const tick = async () => {
      try {
        const r = await fetch(appUrl("api/layout"), { cache: "no-store" });
        if (r.status === 200) take(await r.text());
      } catch (e) { /* the host is restarting */ }
      setTimeout(tick, 1000);
    };
    setTimeout(tick, 1000);
  });
}

/// The layout as a file to keep or to carry to another browser.
export function downloadLayout(l) {
  saveAs(new Blob([JSON.stringify(normalize(l), null, 1)], { type: "application/json" }), "s3_stream_layout.json");
}

/// A layout from a file written by `downloadLayout` (or a layout code in a text file), or null.
export async function readLayoutFile(file) {
  try {
    if (file.size > 1 << 20) return null;
    const txt = (await file.text()).trim();
    if (txt.startsWith("s3l1.")) return await parseLayoutCode(txt);
    const l = JSON.parse(txt);
    return l && Array.isArray(l.panels) ? normalize(l) : null;
  } catch (e) {
    return null;
  }
}
