// A plain static file server for trying the built site (`dist/`) the way a web host serves it: no
// API, nothing but files.
//
//   node tools/serve.mjs [--root dist] [--root more ...] [--port 8770] [--coi] [--cors]
//
// --root   folders to serve (the first that has the file wins: a later root can stand under an
//          earlier one, e.g. `--root rust/web/app --root dist` serves the working copy of the pages
//          over the built site's data)
// --coi    send Cross-Origin-Opener-Policy / Cross-Origin-Embedder-Policy (a host that allows
//          headers); without it the pages' service worker has to add them (GitHub Pages)
// --cors   let pages of other origins read the files (test clips fetched by a site on another
//          port: Access-Control-Allow-Origin and Cross-Origin-Resource-Policy)
// Listens on 127.0.0.1 only. Byte ranges are served (videos).
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

const args = process.argv.slice(2);
const roots = [];
let port = 8770, coi = false, cors = false;
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--root") roots.push(path.resolve(args[++i]));
  else if (args[i] === "--port") port = parseInt(args[++i], 10);
  else if (args[i] === "--coi") coi = true;
  else if (args[i] === "--cors") cors = true;
}
if (!roots.length) roots.push(path.resolve("dist"));

const MIME = {
  ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8", ".json": "application/json; charset=utf-8", ".wasm": "application/wasm",
  ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".svg": "image/svg+xml", ".ico": "image/x-icon",
  ".webmanifest": "application/manifest+json", ".txt": "text/plain; charset=utf-8", ".md": "text/markdown; charset=utf-8",
  ".mp4": "video/mp4", ".mkv": "video/x-matroska", ".webm": "video/webm", ".gz": "application/gzip",
};

function resolve(urlPath) {
  let rel;
  try { rel = decodeURIComponent(urlPath); } catch (e) { return null; }
  if (rel.includes("\0")) return null;
  for (const root of roots) {
    let p = path.join(root, rel);
    // nothing outside the root
    if (p !== root && !p.startsWith(root + path.sep)) continue;
    try {
      let st = fs.statSync(p);
      if (st.isDirectory()) { p = path.join(p, "index.html"); st = fs.statSync(p); }
      if (st.isFile()) return { p, st };
    } catch (e) { /* next root */ }
  }
  return null;
}

const server = http.createServer((req, res) => {
  const url = new URL(req.url, "http://x");
  const head = { "Cache-Control": "no-cache", "Accept-Ranges": "bytes" };
  if (coi) { head["Cross-Origin-Opener-Policy"] = "same-origin"; head["Cross-Origin-Embedder-Policy"] = "require-corp"; }
  if (cors) { head["Access-Control-Allow-Origin"] = "*"; head["Access-Control-Expose-Headers"] = "Content-Range, Content-Length, Accept-Ranges"; head["Cross-Origin-Resource-Policy"] = "cross-origin"; }
  if (req.method !== "GET" && req.method !== "HEAD") { res.writeHead(405, head); res.end("static files only"); return; }
  const hit = resolve(url.pathname);
  if (!hit) { res.writeHead(404, { ...head, "Content-Type": "text/plain" }); res.end("not found"); return; }
  const { p, st } = hit;
  head["Content-Type"] = MIME[path.extname(p).toLowerCase()] || "application/octet-stream";
  head["Last-Modified"] = st.mtime.toUTCString();
  let start = 0, end = st.size - 1, status = 200;
  const m = /^bytes=(\d*)-(\d*)$/.exec(req.headers.range || "");
  if (m && st.size > 0) {
    if (m[1] === "") { start = Math.max(0, st.size - parseInt(m[2] || "0", 10)); }
    else { start = parseInt(m[1], 10); if (m[2] !== "") end = Math.min(end, parseInt(m[2], 10)); }
    if (start > end || start >= st.size) { res.writeHead(416, { ...head, "Content-Range": `bytes */${st.size}` }); res.end(); return; }
    status = 206;
    head["Content-Range"] = `bytes ${start}-${end}/${st.size}`;
  }
  head["Content-Length"] = st.size ? end - start + 1 : 0;
  res.writeHead(status, head);
  if (req.method === "HEAD" || !st.size) { res.end(); return; }
  fs.createReadStream(p, { start, end }).on("error", () => res.destroy()).pipe(res);
});
server.listen(port, "127.0.0.1", () => {
  // (--port 0: any free port; the line says which)
  console.log(`serving ${roots.join(", ")} at http://127.0.0.1:${server.address().port}/ ${coi ? "(with COOP/COEP headers)" : "(no extra headers)"}`);
});
