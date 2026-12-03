// Compressed bytes, by the browser's own streams: the analysis files kept in the browser and the
// site's large data files (gzip), the stream layout's code (deflate-raw). Works in pages and in
// workers.

/// Bytes or text compressed (`format`: "gzip" or "deflate-raw"), as a Blob.
export function pack(data, format = "gzip") {
  return new Response(new Blob([data]).stream().pipeThrough(new CompressionStream(format))).blob();
}

/// The bytes of compressed data (a Blob, or bytes). `max`: an error when more than that many bytes
/// come out (for data from outside the site: a few bytes can unpack to gigabytes).
export async function unpack(data, format = "gzip", max = 0) {
  const blob = data instanceof Blob ? data : new Blob([data]);
  const stream = blob.stream().pipeThrough(new DecompressionStream(format));
  if (!max) return new Uint8Array(await new Response(stream).arrayBuffer());
  const reader = stream.getReader();
  const parts = [];
  let n = 0;
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    n += value.length;
    if (n > max) { reader.cancel().catch(() => {}); throw new Error("the data unpacks to more than is allowed"); }
    parts.push(value);
  }
  const out = new Uint8Array(n);
  let at = 0;
  for (const p of parts) { out.set(p, at); at += p.length; }
  return out;
}
