// Where the app is served from and what its host can do. The app is a static site: every page,
// worker and data file is fetched relative to this folder, so it runs from any web host and any
// path on it (https://example.org/, https://user.github.io/s3/, http://127.0.0.1:8765/).
const BASE = new URL("./", import.meta.url);

/// A file of the app (a page, a worker, a text catalog) by its path in the app folder.
export const appUrl = (rel) => new URL(rel, BASE).href;

/// A data file by its path under the data folder (`glyphs/fonts.json`, `stage/area/amabi.jpg`).
export const dataUrl = (rel) => new URL("data/" + rel.split("/").map(encodeURIComponent).join("/"), BASE).href;

/// A path as the stage index and the icon lists write it ("data/stage/..." from the project
/// folder, or a path under the data folder) as a URL.
export const fileUrl = (path) => dataUrl(String(path).replace(/\\/g, "/").replace(/^\/?data\//, ""));

/// Whether the app runs from this computer (localhost or an address typed as numbers): only there
/// can the optional local host `s3 app` be behind it.
function local() {
  const h = BASE.hostname;
  return h === "localhost" || h.endsWith(".localhost") || /^\d{1,3}(\.\d{1,3}){3}$/.test(h) || h.startsWith("[");
}

/// A file fetched (`url`, `init`). A page asks for its first files before its modules have loaded
/// (`head.js`, written into the page's head: the texts, the languages, the site's list of data
/// files): one of those is taken from there, once; anything else, and everything in a worker, is
/// fetched now.
export function early(url, init) {
  const pre = globalThis.__s3pre;
  const asked = pre && pre[url];
  if (!asked) return fetch(url, init);
  delete pre[url];
  return asked.then((r) => r, () => fetch(url, init));
}

let manifestPromise = null;
/// The site's list of data files (`data/manifest.json`: `{ files: { "<path>": { size, gz? } },
/// static?, without? }`), or null when the site has none (a local host: files are fetched by name).
/// Asked once per page (and once per worker).
export function manifest() {
  if (!manifestPromise) {
    manifestPromise = (async () => {
      try {
        const r = await early(dataUrl("manifest.json"), { cache: "no-cache" });
        if (!r.ok) return null;
        const m = await r.json();
        return m && typeof m.files === "object" ? m : null;
      } catch (e) {
        return null;
      }
    })();
  }
  return manifestPromise;
}

let hostPromise = null;
/// What a local `s3 app` adds to the site, or null on a plain web host:
/// `{relay, layout, recordings, insights}` (see README "s3 app"). Asked once per page.
export function host() {
  if (!hostPromise) {
    hostPromise = (async () => {
      if (!local()) return null;
      // a built site (`s3 site build`) says in its list of files that it is nothing but files:
      // there is no local host behind it to ask (and no failed request for one in the console)
      const m = await manifest();
      if (m && m.static === true) return null;
      try {
        const c = new AbortController();
        const timer = setTimeout(() => c.abort(), 2500);
        const r = await fetch(appUrl("api/host"), { cache: "no-store", signal: c.signal });
        clearTimeout(timer);
        if (!r.ok || !(r.headers.get("content-type") || "").includes("json")) return null;
        const j = await r.json();
        return j && j.app === "s3" ? j : null;
      } catch (e) {
        return null;
      }
    })();
  }
  return hostPromise;
}

/// Make the page cross-origin isolated (shared memory for the position networks' CPU fallback).
/// A host that sends the two headers does it by itself; on one that cannot (GitHub Pages) the
/// service worker `sw.js` adds them, which takes one more load of the page the first time the
/// site is opened. Resolves to whether the page is isolated (after that load it never resolves:
/// the page is gone).
/// Only the position networks need it: a site built without them (the public one) registers no
/// worker and loads once. A worker not ready within `wait` ms is left to serve the next load: by
/// then the page is the player's, and is not loaded again under their hands.
export async function isolate(wait = 3000) {
  const workers = typeof navigator !== "undefined" && "serviceWorker" in navigator && self.isSecureContext;
  const m = await manifest();
  if (m && Array.isArray(m.without) && m.without.includes("positions")) {
    // (a worker an earlier build of the site registered here has nothing left to do: it goes,
    // and the pages load without it from then on)
    if (workers) navigator.serviceWorker.getRegistration(BASE.pathname).then((r) => { if (r && r.active && r.active.scriptURL === appUrl("sw.js")) r.unregister(); }).catch(() => {});
    return self.crossOriginIsolated === true;
  }
  if (self.crossOriginIsolated) return true;
  if (!workers) return false;
  try {
    const ready = (async () => {
      await navigator.serviceWorker.register(appUrl("sw.js"), { scope: BASE.pathname });
      await navigator.serviceWorker.ready;
      return true;
    })().catch(() => false);
    if (!(await Promise.race([ready, new Promise((r) => setTimeout(() => r(false), wait))]))) return false;
    // the worker serves this page from the next load on; once per tab, never in a loop
    let tried = false;
    try { tried = sessionStorage.getItem("s3.isolating") === "1"; sessionStorage.setItem("s3.isolating", "1"); } catch (e) { tried = true; }
    if (!tried) {
      // loaded in place of this page, not reloaded: Chrome keeps a page it leaves for an isolated
      // one in its back-forward cache under the same history entry, and the tab's next reload
      // brought that first load back (the old version, not isolated) instead of the site anew.
      // A page brought back that way all the same loads itself again.
      window.addEventListener("pageshow", (ev) => { if (ev.persisted) location.reload(); });
      if (location.hash) location.reload(); else location.replace(location.href);
      await new Promise(() => {});
    }
  } catch (e) { /* no service worker here (a private window, an embedded browser): go on without */ }
  return false;
}
