// A made-up stat.ink export for trying the win/loss analysis page without anyone's real battles:
// the same shape as `statink-<name>.json.gz` (one battle's JSON per line, many gzip members one
// after another), with battles drawn from a fixed pseudo-random sequence.
//
//   node rust/web/app/test/make_export.mjs [OUT.json.gz] [--battles 400]
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const out = args.find(a => !a.startsWith("--")) || path.join(here, "clips", "sample_export.json.gz");
const count = args.includes("--battles") ? +args[args.indexOf("--battles") + 1] : 400;

let seed = 20261113;
const rnd = () => { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; return seed / 4294967296; };
const pick = a => a[Math.floor(rnd() * a.length)];
const int = (lo, hi) => lo + Math.floor(rnd() * (hi - lo + 1));

const WEAPONS = ["sshooter", "wakaba", "nzap85", "dualsweeper", "furo", "prime", "dynamo", "momiji", "liter4k", "barrelspinner", "hotblaster", "splatroller"];
const MINE = ["sshooter", "sshooter", "sshooter", "nzap85", "prime"];
const STAGES = ["yunohana", "masaba", "gonzui", "kinmedai", "mategai", "namero", "mahimahi", "zatou"];
const RULES = ["area", "yagura", "hoko", "asari"];
const ABILITIES = ["swim_speed_up", "ink_saver_main", "ink_saver_sub", "ink_recovery_up", "run_speed_up", "special_charge_up", "special_saver", "special_power_up", "quick_respawn", "quick_super_jump", "sub_power_up", "ink_resistance_up", "sub_resistance_up", "intensify_action"];
const MAINS = { headgear: ["comeback", "last_ditch_effort", "opening_gambit", "tenacity"], clothing: ["ninja_squid", "haunt", "thermal_ink", "respawn_punisher"], shoes: ["stealth_jump", "object_shredder", "drop_roller"] };

function gears() {
  const g = {};
  for (const part of ["headgear", "clothing", "shoes"]) {
    g[part] = { primary_ability: { key: rnd() < 0.35 ? pick(MAINS[part]) : pick(ABILITIES) }, secondary_abilities: [0, 1, 2].map(() => ({ key: pick(ABILITIES) })) };
  }
  return g;
}

function player(me, strong) {
  const kill = int(2, 12) + (strong ? 2 : 0), death = Math.max(0, int(2, 11) - (strong ? 2 : 0));
  return { me, weapon: { key: me ? pick(MINE) : pick(WEAPONS) }, kill, assist: int(0, 5), death, special: int(1, 5), inked: int(600, 1600), gears: gears() };
}

const lines = [];
let t = 1767225600; // 2026-01-01 00:00 UTC
let power = 2150;
for (let i = 0; i < count; i++) {
  // sessions of a few battles in the evening
  t += rnd() < 0.2 ? int(3 * 3600, 30 * 3600) : int(360, 480);
  const win = rnd() < 0.52;
  const length = int(180, 300);
  const lobby = rnd() < 0.85 ? "xmatch" : "bankara_open";
  lines.push(JSON.stringify({
    uuid: `00000000-0000-4000-8000-${String(i).padStart(12, "0")}`,
    start_at: { time: t }, end_at: { time: t + length }, period: { time: Math.floor(t / 7200) * 7200 },
    lobby: { key: lobby }, rule: { key: pick(RULES) }, stage: { key: pick(STAGES) },
    result: win ? "win" : "lose", knockout: rnd() < 0.2,
    x_power_before: lobby === "xmatch" ? +power.toFixed(1) : null, x_power_after: lobby === "xmatch" ? +(power + (win ? 12 : -12)).toFixed(1) : null,
    our_team_count: win ? 100 : int(5, 95), their_team_count: win ? int(5, 95) : 100, rank_in_team: int(1, 4), medals: [],
    our_team_members: [player(true, win), player(false, win), player(false, win), player(false, win)],
    their_team_members: [0, 1, 2, 3].map(() => player(false, !win)),
  }));
  if (lobby === "xmatch") power = Math.max(1900, Math.min(2500, power + (win ? 12 : -12)));
}
// stat.ink writes its export as gzip members one after another
const half = Math.ceil(lines.length / 2);
const parts = [lines.slice(0, half), lines.slice(half)].map(p => zlib.gzipSync(p.join("\n") + "\n"));
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, Buffer.concat(parts));
console.log(`${out}: ${lines.length} made-up battles, ${(fs.statSync(out).size / 1e3).toFixed(0)} KB`);
