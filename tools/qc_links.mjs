// The large data a working copy needs, linked from the main folder instead of copied: a worktree
// of this repository holds only the files git tracks. Folders are linked with junctions, single
// files with hard links (same drive). Nothing is ever written through a link: what the checks
// write (data/ui_check, data/battles, data/app, ...) is never linked and stays in the working copy.
//
// Removing a working copy: its links go first (a junction removed with `rmdir`, which can only
// remove the link or an empty folder; a file link with unlink), then the count of links left is
// checked to be 0, and only then is the folder deleted. Deleting a folder recursively while it
// still holds a junction could reach through it into the user's real data.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

/// What is linked besides `data/`: the recordings, the ONNX Runtime cache of the native build
/// (its DLLs next to s3.exe point into it), the Python environment (the CUDA DLLs of the native
/// reader live in it) and the test recordings of the browser app.
export const TOP_LINKS = [".venv", "video", "rust/.ort-cache", "rust/web/app/test/clips"];
/// Under data/: what tools write by default (kept in the working copy, never linked into the
/// user's folders), what is private and not needed (cookies), and old backups.
export const DATA_KEEP_OUT = new Set(["ui_check", "qc", "accuracy", "app", "battles", "reviews", "logs", "payloads", "removed", "lamp_eval", "cookies.txt"]);
/// The list of what was linked, kept in the working copy (data/ is ignored by git).
const MANIFEST = "data/.qc-links.json";

const norm = (p) => p.replace(/\\/g, "/");

/// Files git tracks in `commit` (or in the working copy `dir` when no commit is given), with
/// every folder above them: a path in this set must not be a link (git writes there).
export function trackedSet(repoDir, commit) {
  const r = commit
    ? spawnSync("git", ["-C", repoDir, "ls-tree", "-r", "--name-only", "-z", commit], { encoding: "utf8", maxBuffer: 64 << 20 })
    : spawnSync("git", ["-C", repoDir, "ls-files", "-z"], { encoding: "utf8", maxBuffer: 64 << 20 });
  if (r.status !== 0) throw new Error(`git: ${r.stderr}`);
  const set = new Set();
  for (const f of r.stdout.split("\0").filter(Boolean)) {
    const parts = f.split("/");
    for (let i = 1; i <= parts.length; i++) set.add(parts.slice(0, i).join("/"));
  }
  return set;
}

/// The links a working copy of `commit` gets: [{ rel, from, kind: "dir" | "file" }].
export function linkPlan(main, tracked) {
  const plan = [];
  const add = (rel) => {
    const from = path.join(main, rel);
    let st;
    try { st = fs.statSync(from); } catch (e) { return; }
    plan.push({ rel, from, kind: st.isDirectory() ? "dir" : "file" });
  };
  for (const rel of TOP_LINKS) if (!tracked.has(rel)) add(rel);
  // data/: everything git does not track, folder by folder; where a folder holds tracked files
  // (data/models/hud, data/glyphs/fonts.json), its other entries one by one
  const walk = (rel) => {
    for (const name of fs.readdirSync(path.join(main, rel))) {
      const r = `${rel}/${name}`;
      if (rel === "data" && DATA_KEEP_OUT.has(name)) continue;
      if (name === MANIFEST.split("/").pop()) continue;
      if (!tracked.has(r)) { add(r); continue; }
      const full = path.join(main, r);
      if (fs.lstatSync(full).isDirectory()) walk(r);
    }
  };
  walk("data");
  return plan;
}

/// Is `p` a junction or a symbolic link (not followed)?
export function isLink(p) {
  try { return fs.lstatSync(p).isSymbolicLink(); } catch (e) { return false; }
}

/// Every junction and symbolic link under `dir`, without going through any of them (and without
/// looking into the folders `skip` names, relative to `dir`).
export function findLinks(dir, skip = []) {
  const out = [];
  const skipped = new Set(skip.map((s) => path.resolve(dir, s).toLowerCase()));
  const walk = (d) => {
    let names;
    try { names = fs.readdirSync(d); } catch (e) { return; }
    for (const n of names) {
      const p = path.join(d, n);
      let st;
      try { st = fs.lstatSync(p); } catch (e) { continue; }
      if (st.isSymbolicLink()) out.push(p);
      else if (st.isDirectory() && !skipped.has(path.resolve(p).toLowerCase())) walk(p);
    }
  };
  walk(dir);
  return out;
}

/// Remove one link (never what it points to): a folder link with `rmdir` (which removes only the
/// link, or an empty folder), a file link with unlink.
export function removeLink(p) {
  if (!isLink(p)) throw new Error(`not a link: ${p}`);
  let dirLike = false;
  try { dirLike = fs.statSync(p).isDirectory(); } catch (e) { /* a dangling link */ }
  if (dirLike && process.platform === "win32") {
    const r = spawnSync("cmd", ["/c", "rmdir", path.resolve(p)], { encoding: "utf8" });
    if (r.status !== 0 || isLink(p)) throw new Error(`rmdir ${p}: ${r.stderr || r.stdout}`);
  } else {
    fs.unlinkSync(p);
  }
}

function readManifest(wt) {
  try { return JSON.parse(fs.readFileSync(path.join(wt, MANIFEST), "utf8")); } catch (e) { return { links: [] }; }
}

/// Take out of the working copy `wt` the links that the plan of the commit about to be checked out
/// does not have (in particular any with files of that commit under it: git would write through
/// it). Call before `git checkout`; `applyLinks` after it. `tracked` (trackedSet of that commit):
/// also any other link found where the commit has files, listed or not (outside the build folders).
export function removeStaleLinks(wt, plan, log = () => {}, tracked = null) {
  if (tracked) {
    for (const p of findLinks(wt, ["rust/target", "rust/wasm/target"])) {
      const rel = norm(path.relative(wt, p));
      if (tracked.has(rel)) { removeLink(p); log(`unlinked ${rel} (the commit has files there)`); }
    }
  }
  const want = new Map(plan.map((p) => [p.rel, p]));
  const man = readManifest(wt);
  const kept = [];
  for (const l of man.links || []) {
    const p = path.join(wt, l.rel);
    if (want.has(l.rel) && want.get(l.rel).kind === l.kind) { kept.push(l); continue; }
    if (l.kind === "dir" ? isLink(p) : fs.existsSync(p) && sameFile(p, l.from)) {
      if (l.kind === "dir") removeLink(p);
      else fs.unlinkSync(p);
      log(`unlinked ${l.rel}`);
    }
  }
  if (man.links) fs.writeFileSync(path.join(wt, MANIFEST), JSON.stringify({ ...man, links: kept }, null, 1));
}

/// Link the plan into the working copy `wt`. A link already there and pointing at the same place is
/// kept; a link that the plan no longer has, or that now has tracked files under it, is removed
/// first (git would otherwise write through it). An empty folder in the way is replaced; a real
/// file or a folder with something in it is left alone and reported.
export function applyLinks(wt, plan, log = () => {}) {
  removeStaleLinks(wt, plan, log);
  const links = [];
  const skipped = [];
  for (const l of plan) {
    const p = path.join(wt, l.rel);
    fs.mkdirSync(path.dirname(p), { recursive: true });
    if (l.kind === "dir") {
      if (isLink(p)) {
        if (norm(path.resolve(fs.readlinkSync(p))).toLowerCase().replace(/\/$/, "") === norm(path.resolve(l.from)).toLowerCase()) { links.push(l); continue; }
        removeLink(p);
      } else if (fs.existsSync(p)) {
        if (!fs.statSync(p).isDirectory() || fs.readdirSync(p).length) { skipped.push(l.rel); continue; }
        fs.rmdirSync(p);
      }
      fs.symlinkSync(path.resolve(l.from), p, "junction");
    } else {
      if (fs.existsSync(p)) {
        if (sameFile(p, l.from)) { links.push(l); continue; }
        skipped.push(l.rel);
        continue;
      }
      fs.linkSync(l.from, p);
    }
    links.push(l);
  }
  fs.mkdirSync(path.join(wt, "data"), { recursive: true });
  fs.writeFileSync(path.join(wt, MANIFEST), JSON.stringify({ main: plan.length ? path.dirname(path.dirname(plan[0].from)) : "", links }, null, 1));
  if (skipped.length) log(`not linked (a real file or folder is there): ${skipped.join(", ")}`);
  return { links, skipped };
}

function sameFile(a, b) {
  try {
    const x = fs.statSync(a, { bigint: true }), y = fs.statSync(b, { bigint: true });
    return x.ino === y.ino && x.dev === y.dev;
  } catch (e) { return false; }
}

/// Take out the links `applyLinks` made (the manifest's), and nothing else: a working copy kept
/// between checks then holds no junction into the data while it is not in use (its builds, with
/// the ONNX Runtime DLL links of rust/target, stay). Returns the number of links taken out.
export function unlinkOwn(wt, log = () => {}) {
  const man = readManifest(wt);
  let n = 0;
  for (const l of man.links || []) {
    const p = path.join(wt, l.rel);
    if (l.kind === "dir" ? isLink(p) : fs.existsSync(p) && sameFile(p, l.from)) {
      if (l.kind === "dir") removeLink(p);
      else fs.unlinkSync(p);
      n++;
      log(`unlinked ${l.rel}`);
    }
  }
  try { fs.rmSync(path.join(wt, MANIFEST)); } catch (e) { /* none */ }
  return n;
}

/// Take every link out of `wt` (the junctions and symbolic links found by walking it without
/// following any, and the hard links the manifest lists); returns the number of links left (0).
export function unlinkAll(wt, log = () => {}) {
  const man = readManifest(wt);
  for (const l of man.links || []) {
    if (l.kind !== "file") continue;
    const p = path.join(wt, l.rel);
    if (fs.existsSync(p) && sameFile(p, l.from)) { fs.unlinkSync(p); log(`unlinked ${l.rel}`); }
  }
  for (const p of findLinks(wt)) { removeLink(p); log(`unlinked ${path.relative(wt, p)}`); }
  const left = findLinks(wt).length;
  if (!left) { try { fs.rmSync(path.join(wt, MANIFEST)); } catch (e) { /* none */ } }
  return left;
}

/// Delete a working copy folder: links first, checked to be gone, then the folder.
export function removeTree(wt, log = () => {}) {
  if (!fs.existsSync(wt)) return;
  const left = unlinkAll(wt, log);
  if (left) throw new Error(`${left} links are still in ${wt}: not deleting it`);
  fs.rmSync(wt, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}
