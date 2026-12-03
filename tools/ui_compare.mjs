// Two reports of tools/ui_check.mjs compared: the same findings, and for every state the same
// controls with the same outcome (answered, silent, disabled, ...), the same Tab walk and the same
// measurements. Addresses differ only in their port (each run serves the site on a free one).
//
//   node tools/ui_compare.mjs A/report.json B/report.json
//
// Exits 1 when the findings differ, 0 otherwise (differences in the per-state counts are listed
// all the same).
import fs from "node:fs";

const [a, b] = process.argv.slice(2).map((f) => JSON.parse(fs.readFileSync(f, "utf8")));
if (!a || !b) { console.error("usage: node tools/ui_compare.mjs A/report.json B/report.json"); process.exit(2); }
const norm = (s) => String(s ?? "").replace(/127\.0\.0\.1:\d+/g, "127.0.0.1:*");
const fkey = (p) => `[${p.scenario}] ${p.kind}: ${norm(p.text)}`;

const fa = new Set(a.problems.map(fkey)), fb = new Set(b.problems.map(fkey));
const onlyA = [...fa].filter((k) => !fb.has(k)), onlyB = [...fb].filter((k) => !fa.has(k));
console.log(`findings: ${a.problems.length} and ${b.problems.length}; only in A ${onlyA.length}, only in B ${onlyB.length}`);
for (const k of onlyA) console.log(`  only A: ${k}`);
for (const k of onlyB) console.log(`  only B: ${k}`);

// the order of the findings and of the states in the report
const order = (r) => r.problems.map(fkey).join("\n");
if (!onlyA.length && !onlyB.length) console.log(`order of the findings: ${order(a) === order(b) ? "the same" : "different"}`);

const tally = (s) => {
  const n = {};
  for (const p of s.presses || []) n[p.state] = (n[p.state] || 0) + 1;
  const m = s.measure || {};
  return {
    controls: (s.presses || []).length,
    outcome: Object.keys(n).sort().map((k) => `${k} ${n[k]}`).join(", "),
    pressed: (s.presses || []).map((p) => `${p.key} ${p.state}`).join("\n"),
    tab: s.tab ? `${s.tab.reached}/${s.tab.controls}, focus shown ${s.tab.focusShown}` : "-",
    measure: m.wide ? `wide ${m.wide.length}, contrast ${m.contrast.length}, h1 ${m.h1}, lang ${m.lang}, page ${m.pageWidth}/${m.windowWidth}` : "-",
  };
};
const sa = new Map(a.scenarios.map((s) => [s.name, s])), sb = new Map(b.scenarios.map((s) => [s.name, s]));
const names = [...new Set([...sa.keys(), ...sb.keys()])];
let same = 0;
const diffs = [];
for (const n of names) {
  if (!sa.has(n) || !sb.has(n)) { diffs.push(`${n}: only in ${sa.has(n) ? "A" : "B"}`); continue; }
  const x = tally(sa.get(n)), y = tally(sb.get(n));
  const d = [];
  if (x.controls !== y.controls) d.push(`controls ${x.controls} / ${y.controls}`);
  if (x.outcome !== y.outcome) d.push(`outcomes ${x.outcome || "-"} / ${y.outcome || "-"}`);
  else if (x.pressed !== y.pressed) d.push("same outcomes, other controls");
  if (x.tab !== y.tab) d.push(`Tab ${x.tab} / ${y.tab}`);
  if (x.measure !== y.measure) d.push(`measured ${x.measure} / ${y.measure}`);
  if (norm(sa.get(n).url) !== norm(sb.get(n).url)) d.push(`address ${norm(sa.get(n).url)} / ${norm(sb.get(n).url)}`);
  if (d.length) diffs.push(`${n}: ${d.join("; ")}`); else same++;
}
console.log(`states: ${names.length}; the same in ${same}${diffs.length ? `, different in ${diffs.length}:` : ""}`);
for (const d of diffs) console.log(`  ${d}`);
const listOrder = (r) => r.scenarios.map((s) => s.name).join("\n");
console.log(`order of the states: ${listOrder(a) === listOrder(b) ? "the same" : "different"}`);
process.exit(onlyA.length || onlyB.length ? 1 : 0);
