// The win/loss analysis as the page's worker makes it, in Node: a stat.ink export explained
// against the band of the site's data nearest to the player's own range.
//
//   node rust/web/app/test/insights.mjs <statink export .json.gz> [--out FILE]
//
// Prints what was read and a few numbers of the analysis (to compare with `s3 stats insights`).
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { initSync, MyExport } from "../pkg/s3_web.js";

const here = path.dirname(fileURLToPath(import.meta.url));
const data = path.resolve(here, "../../../../data");
const args = process.argv.slice(2);
const file = args[0];
if (!file) { console.error("usage: node insights.mjs <statink export .json.gz> [--out FILE]"); process.exit(2); }
const out = args.includes("--out") ? args[args.indexOf("--out") + 1] : null;

initSync({ module: fs.readFileSync(path.join(here, "../pkg/s3_web_bg.wasm")) });
let t0 = performance.now();
const ex = new MyExport(fs.readFileSync(file));
const sum = JSON.parse(ex.summary_json());
console.log(`read in ${((performance.now() - t0) / 1000).toFixed(1)} s: ${sum.battles} battles, ${sum.ranked} ranked, own range ${sum.band[0].toFixed(0)}-${sum.band[1].toFixed(0)}`);
const band = ex.pick_band(fs.readFileSync(path.join(data, "models/statink/global.json"), "utf8"));
if (!band) { console.error("no band in data/models/statink (run `s3 stats global`)"); process.exit(1); }
t0 = performance.now();
const json = ex.explain(fs.readFileSync(path.join(data, "models/statink", band)), -new Date().getTimezoneOffset());
const d = JSON.parse(json);
console.log(`explained in ${((performance.now() - t0) / 1000).toFixed(1)} s against ${band}: ${d.population.battles} battles at X power ${d.population.band.join("-")}; ${(json.length / 1e6).toFixed(1)} MB`);
console.log(`mine: ${d.mine.decided} decided, ${d.mine.explained} explained, win rate ${(d.mine.result.rate * 100).toFixed(1)} %, impact parts ${JSON.stringify(d.mine.impact_parts)}`);
for (const [m, v] of Object.entries(d.population.modes)) console.log(`  ${m}: ${v.battles} battles, deaths ${v.team.coef.death.toFixed(4)}, inked ${v.team.coef.inked.toFixed(5)}, accuracy ${(v.team.accuracy * 100).toFixed(1)} %`);
console.log(`weapons ${d.mine.weapons.length}, gear tables ${d.gear.length} (${d.gear.map(g => g.weapon + ":" + g.abilities.length).join(", ")})`);
if (out) fs.writeFileSync(out, json);
