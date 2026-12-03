// Service worker of the s3 analyzer site: adds the two response headers that make the pages
// cross-origin isolated (Cross-Origin-Opener-Policy and Cross-Origin-Embedder-Policy) on web hosts
// that cannot be told to send them, such as GitHub Pages. Isolation gives the pages shared memory,
// which the position networks use for several CPU threads when there is no WebGPU. Everything the
// pages load comes from their own origin, so nothing else changes. A host that sends the headers
// itself never registers this worker (`env.js` `isolate`).
self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));

self.addEventListener("fetch", (e) => {
  const req = e.request;
  // (a request the browser would not send to the network anyway)
  if (req.cache === "only-if-cached" && req.mode !== "same-origin") return;
  // only the site's own files: anything else goes out untouched
  if (new URL(req.url).origin !== self.location.origin) return;
  e.respondWith(
    fetch(req).then((res) => {
      if (res.status === 0) return res;
      const headers = new Headers(res.headers);
      headers.set("Cross-Origin-Opener-Policy", "same-origin");
      headers.set("Cross-Origin-Embedder-Policy", "require-corp");
      headers.set("Cross-Origin-Resource-Policy", "same-origin");
      return new Response(res.body, { status: res.status, statusText: res.statusText, headers });
    }),
  );
});
