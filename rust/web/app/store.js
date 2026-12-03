// What the app keeps in the browser (IndexedDB `s3_analyzer`; nothing leaves the browser):
//   sessions    live sessions: the analysis file of every capture session, by its start time
//   recordings  recordings opened on the review page: name, size, length, the file's handle (so
//               it can be opened again without choosing it), what its analysis found
//   analyses    their analysis files, by recording id
//   kv          small things by name (the win/loss analysis of the player's own export)
//   live        a live session's open battle while it goes on (its state), by session key, and
//   livechunks  its readings, a piece at a time, by [session key, battle, first reading]
// Analysis files are kept gzip-compressed (the HUD readings in them compress about tenfold).
// Works in pages and in workers.
import { pack, unpack } from "./zip.js";

const DB = "s3_analyzer";
const VERSION = 3;

let dbPromise = null;
function open() {
  if (!dbPromise) {
    dbPromise = new Promise((resolve, reject) => {
      const r = indexedDB.open(DB, VERSION);
      r.onupgradeneeded = () => {
        const db = r.result;
        if (!db.objectStoreNames.contains("sessions")) db.createObjectStore("sessions");
        if (!db.objectStoreNames.contains("recordings")) db.createObjectStore("recordings", { keyPath: "id" });
        if (!db.objectStoreNames.contains("analyses")) db.createObjectStore("analyses");
        if (!db.objectStoreNames.contains("kv")) db.createObjectStore("kv");
        if (!db.objectStoreNames.contains("live")) db.createObjectStore("live");
        if (!db.objectStoreNames.contains("livechunks")) db.createObjectStore("livechunks");
      };
      r.onsuccess = () => {
        // another tab with a newer version of the app: let it upgrade
        r.result.onversionchange = () => { r.result.close(); dbPromise = null; };
        resolve(r.result);
      };
      r.onerror = () => { dbPromise = null; reject(r.error || new Error("storage is not available")); };
      r.onblocked = () => { dbPromise = null; reject(new Error("storage is in use by another tab of an older version")); };
    });
  }
  return dbPromise;
}

// A transaction on `stores`: `fn(tx, done)` makes its requests and hands what it found to `done`;
// resolves to that once the transaction is complete.
function transaction(stores, mode, fn) {
  return open().then((db) => new Promise((resolve, reject) => {
    const tx = db.transaction(stores, mode);
    let out;
    fn(tx, (v) => { out = v; });
    tx.oncomplete = () => resolve(out);
    tx.onerror = () => reject(tx.error);
    tx.onabort = () => reject(tx.error || new Error("storage write was aborted (is the disk full?)"));
  }));
}

function run(store, mode, fn) {
  return transaction(store, mode, (tx, done) => {
    const req = fn(tx.objectStore(store));
    if (req) req.onsuccess = () => done(req.result);
  });
}

export const get = (store, key) => run(store, "readonly", (s) => s.get(key));
export const put = (store, value, key) => run(store, "readwrite", (s) => (key === undefined ? s.put(value) : s.put(value, key)));
export const del = (store, key) => run(store, "readwrite", (s) => s.delete(key));
export const all = (store) => run(store, "readonly", (s) => s.getAll());

/// Bytes or text, gzip-compressed, as a Blob.
export const gzip = (data) => pack(data);

/// The bytes of a Blob written by `gzip` (or of a plain one: an imported file).
export async function gunzip(blob) {
  const head = new Uint8Array(await blob.slice(0, 2).arrayBuffer());
  if (head[0] !== 0x1f || head[1] !== 0x8b) return new Uint8Array(await blob.arrayBuffer());
  return unpack(blob);
}

/// Ask the browser not to clear this site's storage when the disk runs low (granted or not, the
/// app works the same; asked once something worth keeping is stored).
export async function persist() {
  try { return !!(navigator.storage && navigator.storage.persist && await navigator.storage.persist()); } catch (e) { return false; }
}

/// `{ usage, quota }` in bytes (null when the browser does not say).
export async function usage() {
  try { return navigator.storage && navigator.storage.estimate ? await navigator.storage.estimate() : null; } catch (e) { return null; }
}

// ------------------------------------------------------------------ live sessions
/// A session's record: `{ key, started, updated, epoch, battles, wins, losses, file }` (`epoch`:
/// the wall-clock time in ms of the session's time 0; `file`: the analysis file, gzip).
const sessionRecord = (v) => (v && typeof v === "object" && v.file instanceof Blob ? v : null);

/// Every stored session, newest first (without loading their files' contents).
export async function sessions() {
  return (await all("sessions")).map(sessionRecord).filter(Boolean).sort((a, b) => b.started - a.started);
}

export async function session(key) {
  return sessionRecord(await get("sessions", key));
}

export const putSession = (rec) => put("sessions", rec, rec.key);
export const deleteSession = (key) => del("sessions", key);

// ------------------------------------------------------------------ the open battle of a live session
// Kept while the battle goes on, so a page loaded again in the middle of it goes on with the same
// battle: `{ key, started, epoch, index, n, updated, state }` (`index`: the battle's number, `n`:
// readings kept, `state`: the analysis' state of the battle, gzip JSON) and the readings in pieces
// (JSON arrays). Written by the page that holds the session's lock only.
function both(mode, fn) {
  return transaction(["live", "livechunks"], mode, (tx, done) => fn(tx.objectStore("live"), tx.objectStore("livechunks"), done));
}
/// The open battle's state now, and the readings that came since the last piece (`{ from, json }`).
export const putLive = (head, piece) => both("readwrite", (live, chunks) => {
  live.put(head, head.key);
  if (piece) chunks.put(piece.json, [head.key, head.index, piece.from]);
});
/// A session's open battle: `{ head, pieces }` (pieces in order), or null.
export const getLive = (key) => both("readonly", (live, chunks, done) => {
  const r = live.get(key);
  r.onsuccess = () => {
    const head = r.result;
    if (!head) { done(null); return; }
    const p = chunks.getAll(IDBKeyRange.bound([key, head.index, 0], [key, head.index, Infinity]));
    p.onsuccess = () => done({ head, pieces: p.result });
  };
});
/// Every kept open battle's head, the latest first.
export async function lives() {
  return (await all("live")).filter((h) => h && h.key).sort((a, b) => b.updated - a.updated);
}
/// What is kept of a session's open battle goes (it ended, or it is too old to go on with).
export const clearLive = (key) => both("readwrite", (live, chunks) => {
  live.delete(key);
  chunks.delete(IDBKeyRange.bound([key], [key, []]));
});

// ------------------------------------------------------------------ recordings
/// A recording's id: its name, size and date (the same file chosen again is the same recording;
/// a browser never tells a page where a file is).
export function recordingId(name, size, modified) {
  let h = 0xcbf29ce484222325n;
  for (const b of new TextEncoder().encode(`${name}\n${size}\n${modified}`)) {
    h ^= BigInt(b);
    h = (h * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return h.toString(16).padStart(16, "0");
}

export const recordings = () => all("recordings").then((v) => v.sort((a, b) => (b.added || 0) - (a.added || 0)));
export const recording = (id) => get("recordings", id);

/// Change some fields of a recording's record (made if there is none), read and written in one
/// step: the page and its workers both write to it. Resolves to the record as written.
export function updateRecording(id, fields) {
  return transaction("recordings", "readwrite", (tx, done) => {
    const s = tx.objectStore("recordings");
    done(null);
    const g = s.get(id);
    g.onsuccess = () => {
      const next = { ...(g.result || { id, added: Date.now() }), ...fields };
      s.put(next);
      done(next);
    };
  });
}

export async function deleteRecording(id) {
  await del("analyses", id);
  await del("recordings", id);
}

/// A recording's analysis file (bytes of JSON), or null.
export async function analysis(id) {
  const b = await get("analyses", id);
  return b ? gunzip(b) : null;
}
export const putAnalysis = async (id, bytes) => put("analyses", await gzip(bytes), id);
