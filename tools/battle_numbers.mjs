// The test battle read by the browser build, and its numbers against the ones kept in
// tools/battle_numbers.json: a reader that starts to read the battle differently is seen in about
// a minute, on every check, without the accuracy measurement over three whole recordings (which
// takes 50 minutes and is run only when asked for).
//
//   node tools/battle_numbers.mjs [--root DIR] [--out DIR] [--clip FILE] [--expected FILE] [--write]
//
// The battle is read as the review page reads a recording: the wasm core in Node, the HUD ten
// times a second (rust/web/app/test/analyze.mjs --jobs 1; it uses the wasm in rust/web/app/pkg, so
// build that first). Compared, battle by battle: the rule, the stage, the result, the knockout,
// the last counts on the HUD, the counts of the judge screen, and the player's kills, deaths and
// specials counted during the battle.
//
// --root      the project folder whose reader is tried (default: the one this script is in)
// --out       where the reading (analysis.json) goes (default: rust/target/battle_numbers of --root)
// --clip      the recording (default: rust/web/app/test/clips/battle.mp4 of --root)
// --expected  the numbers to compare with (default: tools/battle_numbers.json of --root, else the
//             one beside this script)
// --write     write the numbers read into --expected instead of comparing (after a change that is
//             meant to change them: look at the difference it prints first)
// Exits 0 when the numbers are the same, 1 when they differ, 2 when the battle could not be read.
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const USAGE = "usage: node tools/battle_numbers.mjs [--root DIR] [--out DIR] [--clip FILE] [--expected FILE] [--write]";
const VALUED = ["--root", "--out", "--clip", "--expected"];
const args = process.argv.slice(2);
const vals = {};
let write = false;
for (let i = 0; i < args.length; i++) {
  if (args[i] === "--write") write = true;
  else if (VALUED.includes(args[i]) && i + 1 < args.length) vals[args[i]] = args[++i];
  else { console.error(`${VALUED.includes(args[i]) ? `${args[i]} needs a value` : `unknown option ${args[i]}`}\n${USAGE}`); process.exit(2); }
}
const root = path.resolve(vals["--root"] || path.resolve(here, ".."));
const out = path.resolve(vals["--out"] || path.join(root, "rust", "target", "battle_numbers"));
const clip = path.resolve(vals["--clip"] || path.join(root, "rust/web/app/test/clips/battle.mp4"));
const own = path.join(root, "tools", "battle_numbers.json");
const expected = path.resolve(vals["--expected"] || (fs.existsSync(own) || write ? own : path.join(here, "battle_numbers.json")));

/// What is compared of a battle (the analysis file's own names).
const FIELDS = ["rule", "stage", "result", "knockout", "our_count", "their_count", "judge_our", "judge_their", "my_kills", "my_deaths", "specials_used"];

for (const [what, file] of [["recording", clip], ["wasm (build it: node tools/build_wasm.mjs)", path.join(root, "rust/web/app/pkg/s3_web_bg.wasm")]]) {
  if (!fs.existsSync(file)) { console.error(`no ${what}: ${file}`); process.exit(2); }
}
fs.mkdirSync(out, { recursive: true });
const file = path.join(out, "analysis.json");
fs.rmSync(file, { force: true });
const r = spawnSync(process.execPath, [path.join(root, "rust/web/app/test/analyze.mjs"), clip, "--out", file, "--jobs", "1"], { cwd: root, stdio: ["ignore", "inherit", "inherit"] });
if (r.status !== 0 || !fs.existsSync(file)) { console.error(`the battle could not be read (analyze.mjs exit ${r.status})`); process.exit(2); }
const read = JSON.parse(fs.readFileSync(file, "utf8")).battles.map((b) => Object.fromEntries(FIELDS.map((k) => [k, b[k] === undefined ? null : b[k]])));
const show = (b) => FIELDS.map((k) => `${k} ${JSON.stringify(b[k])}`).join(", ");

let want = null;
try { want = JSON.parse(fs.readFileSync(expected, "utf8")).battles; } catch (e) { /* none yet */ }
const diffs = [];
if (want) {
  if (want.length !== read.length) diffs.push(`${read.length} battle(s) read, ${want.length} expected`);
  for (let i = 0; i < Math.min(want.length, read.length); i++) {
    for (const k of FIELDS) if (JSON.stringify(want[i][k]) !== JSON.stringify(read[i][k])) diffs.push(`battle ${i + 1} ${k}: ${JSON.stringify(read[i][k])} read, ${JSON.stringify(want[i][k])} expected`);
  }
}
for (const [i, b] of read.entries()) console.log(`battle ${i + 1}: ${show(b)}`);
if (write) {
  for (const d of diffs) console.log(`  changed: ${d}`);
  const doc = { clip: path.relative(root, clip).replace(/\\/g, "/"), read: "rust/web/app/test/analyze.mjs --jobs 1 (the wasm core in Node, the HUD ten times a second)", battles: read };
  fs.writeFileSync(expected, JSON.stringify(doc, null, 1) + "\n");
  console.log(`written: ${expected}`);
  process.exit(0);
}
if (!want) { console.error(`no numbers to compare with: ${expected} (--write makes it)`); process.exit(2); }
if (diffs.length) {
  console.error(`the test battle's numbers differ from ${expected}:`);
  for (const d of diffs) console.error(`  ${d}`);
  process.exit(1);
}
console.log(`the same numbers as ${path.relative(root, expected).replace(/\\/g, "/")}`);
