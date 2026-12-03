// What tools/qc.mjs does with an accuracy measurement besides running it: the measurement must
// not have fewer right readings than the one before it.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

/// The counts of right readings of an accuracy measurement (the totals of tools/accuracy.py
/// --json, both readers): { "<reader> <field>": count }.
export function rightCounts(dir) {
  const out = {};
  for (const reader of ["browser", "native"]) {
    let t;
    try { t = JSON.parse(fs.readFileSync(path.join(dir, `accuracy_${reader}.json`), "utf8")).total; } catch (e) { continue; }
    out[`${reader} matched battles`] = t.matched;
    for (const [k, v] of Object.entries(t.fields || {})) {
      if (k === "lamp") {
        for (const [g, whats] of Object.entries(v)) for (const [w, f] of Object.entries(whats)) out[`${reader} icons ${g} ${w} (exact)`] = f[1];
      } else if (k === "players_vs_result") {
        for (const [g, x] of Object.entries(v)) { out[`${reader} in-battle = result ${g} deaths`] = x[2]; out[`${reader} in-battle = result ${g} specials`] = x[3]; }
      } else out[`${reader} ${k}`] = v[0];
    }
  }
  return out;
}

/// The fields whose count of right readings is lower in the measurement in `nowDir` than in the
/// one in `baseDir`: [{ what, from, to }] (a field only one of them has is not compared).
export function accuracyFalls(nowDir, baseDir) {
  const now = rightCounts(nowDir), before = rightCounts(baseDir);
  return Object.keys(now).filter((k) => k in before && now[k] < before[k]).map((k) => ({ what: k, from: before[k], to: now[k] }));
}

/// The measurement to compare a new one of commit `sha` with: of the commits checked before (the
/// index of data/qc, last checked first) that have the numbers, the first that is an ancestor of
/// `sha`; when none is, the one checked last. { short, ancestor, dir } or null.
export function accuracyBase(main, sha, short) {
  let rows = [];
  try { rows = JSON.parse(fs.readFileSync(path.join(main, "data", "qc", "index.json"), "utf8")); } catch (e) { /* no check yet */ }
  const dirOf = (s) => path.join(main, "data", "qc", s, "accuracy");
  const have = rows.map((r) => r.short).filter((s) => s !== short && ["browser", "native"].some((r) => fs.existsSync(path.join(dirOf(s), `accuracy_${r}.json`))));
  const ancestor = have.find((s) => spawnSync("git", ["-C", main, "merge-base", "--is-ancestor", s, sha]).status === 0);
  const pick = ancestor || have[0];
  return pick ? { short: pick, ancestor: !!ancestor, dir: dirOf(pick) } : null;
}
