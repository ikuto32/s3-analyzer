// A recording's frames in a worker: the file is taken apart by the analysis core (`VideoFile`: the
// MP4 / MKV demuxers compiled to WebAssembly, reading the File through FileReaderSync) and its
// coded frames are decoded by WebCodecs. Nothing is uploaded and the file is never loaded whole.
import { VideoFile } from "./pkg/s3_web.js";

/// Open a recording (a File or Blob) in a worker: `{ video, info }` (`info`: the track,
/// `{container, codec_name, codec, width, height, duration, fps, frames}`). `hints`: the index
/// another worker's `video.hints_json()` gave for the same file ("" for none).
export function openVideo(file, hints) {
  const sync = new FileReaderSync();
  const read = (offset, length) => new Uint8Array(sync.readAsArrayBuffer(file.slice(offset, offset + length)));
  const video = new VideoFile(read, file.size, hints || "");
  return { video, info: JSON.parse(video.info_json()) };
}

/// Whether this browser can decode the track: `{ ok, config, hardware }`. Hardware decoding is
/// tried first unless `prefer` says "software".
export async function decoderConfig(video, info, prefer) {
  if (typeof VideoDecoder === "undefined") return { ok: false, why: "no-webcodecs" };
  const desc = video.description();
  const base = { codec: info.codec, codedWidth: info.width, codedHeight: info.height };
  if (desc.length) base.description = desc;
  const order = prefer === "software" ? ["prefer-software", "no-preference"] : prefer === "hardware" ? ["prefer-hardware", "no-preference"] : ["no-preference", "prefer-software"];
  for (const hardwareAcceleration of order) {
    const config = { ...base, hardwareAcceleration };
    try {
      const s = await VideoDecoder.isConfigSupported(config);
      if (s.supported) return { ok: true, config };
    } catch (e) { /* not a config this browser knows */ }
  }
  return { ok: false, why: "codec", codec: info.codec };
}

/// The recording's frames from the key frame at or before `from` seconds, in order of time, as an
/// async iterator of VideoFrames (close each one; frames before `from` are not handed out). The
/// decoder runs a few frames ahead of the reader and no further.
export async function* frames(video, config, from) {
  const queue = [];
  let wake = null, failure = null, flushed = false, more = true;
  const poke = () => { if (wake) { const w = wake; wake = null; w(); } };
  const dec = new VideoDecoder({
    output: (f) => { queue.push(f); poke(); },
    error: (e) => { failure = e; poke(); },
  });
  dec.addEventListener("dequeue", poke);
  dec.configure(config);
  video.seek(from);
  const AHEAD = 12;
  try {
    for (;;) {
      while (more && !failure && dec.decodeQueueSize < AHEAD && queue.length < AHEAD) {
        if (!video.next()) {
          more = false;
          dec.flush().then(() => { flushed = true; poke(); }, (e) => { failure = failure || e; poke(); });
          break;
        }
        dec.decode(new EncodedVideoChunk({ type: video.key() ? "key" : "delta", timestamp: Math.round(video.pts() * 1e6), data: video.data() }));
      }
      if (queue.length) {
        const f = queue.shift();
        if (f.timestamp / 1e6 < from - 1e-3) { f.close(); continue; }
        yield f;
        continue;
      }
      if (failure) throw failure;
      if (!more && flushed) return;
      await new Promise((r) => { wake = r; });
    }
  } finally {
    for (const f of queue) f.close();
    queue.length = 0;
    if (dec.state !== "closed") { try { dec.close(); } catch (e) { /* closed by an error */ } }
  }
}

/// One frame near `t` seconds: the key frame at or before it (decoding one frame is enough for a
/// look at the recording). Null when it cannot be decoded.
export async function keyFrameAt(video, config, t) {
  const it = frames(video, config, Number.isFinite(video.key_before(t)) ? video.key_before(t) : t);
  try {
    const r = await it.next();
    return r.done ? null : r.value;
  } catch (e) {
    return null;
  } finally {
    await it.return();
  }
}

/// Reads VideoFrames back as RGBA pixels: the whole frame, or a part of it (the game's rectangle
/// of a stream recording) scaled to a fixed size.
export class FrameReader {
  /// `crop`: [x, y, w, h] in video pixels or null (the whole picture); `width` x `height`: the
  /// size handed to the analysis (0: the source's own).
  constructor(crop, width, height) {
    this.crop = crop || null;
    this.w = width || 0;
    this.h = height || 0;
    this.canvas = null;
    this.ctx = null;
    this.direct = null; // whether copyTo can hand out RGBA itself (tried on the first frame)
    this.buf = null;
  }

  /// `{ data, width, height }` of a frame (the buffer is reused by the next call).
  async read(frame) {
    const sx = this.crop ? this.crop[0] : 0, sy = this.crop ? this.crop[1] : 0;
    const sw = this.crop ? this.crop[2] : frame.displayWidth, sh = this.crop ? this.crop[3] : frame.displayHeight;
    const w = this.w || sw, h = this.h || sh;
    // no scaling needed: the decoder converts and copies the pixels itself
    if (w === sw && h === sh && this.direct !== false && frame.displayWidth === frame.codedWidth) {
      try {
        const n = w * h * 4;
        if (!this.buf || this.buf.length !== n) this.buf = new Uint8Array(n);
        await frame.copyTo(this.buf, { rect: { x: sx, y: sy, width: sw, height: sh }, format: "RGBA", colorSpace: "srgb" });
        this.direct = true;
        return { data: this.buf, width: w, height: h };
      } catch (e) {
        this.direct = false;
      }
    }
    if (!this.canvas || this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas = new OffscreenCanvas(w, h);
      this.ctx = this.canvas.getContext("2d", { willReadFrequently: true, alpha: false });
      this.ctx.imageSmoothingQuality = "medium";
    }
    this.ctx.drawImage(frame, sx, sy, sw, sh, 0, 0, w, h);
    const img = this.ctx.getImageData(0, 0, w, h);
    return { data: img.data, width: w, height: h };
  }
}
