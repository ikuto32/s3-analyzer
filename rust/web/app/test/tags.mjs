// The names shown in place of icons (a site built without the icons, `tags.js`): every weapon, sub,
// special and ability must be told from every other by what the page shows, in every catalog.
//
//   node rust/web/app/test/tags.mjs [--fixture FILE]
//
// Checks, per language of rust/web/app/locales:
//   - every ability, sub and special has a short name (`tag.<kind>.<key>`), none empty, no two alike;
//   - no two weapons, subs or specials share a full name (the game's names, from stat.ink's lists);
//   - the short names of the abilities are short (they share a line twelve slots wide).
// --fixture writes the names as JSON for the test page (test/tags.html).
// Exits 1 when a check fails.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../../../..");
const read = (rel) => fs.readFileSync(path.join(root, rel), "utf8");

const weapons = JSON.parse(read("rust/refdata/weapon.json"));
// a table as the core has it: what follows `pub const NAME` in a source file, up to its closing
// `];` (a table that has moved to another file is said so, not met as a TypeError)
const tableOf = (rel, name) => {
  const part = read(rel).split(`pub const ${name}`)[1];
  if (part === undefined) {
    console.error(`${rel} has no \`pub const ${name}\` (has the table moved?)`);
    process.exit(1);
  }
  return part.split("];")[0];
};
const REFDATA = "rust/src/gamedata/refdata.rs", GEAR = "rust/src/readers/gear.rs";
// the abilities' keys and names (`ABILITIES`, `ABILITY_NAMES`)
const keys = [...tableOf(REFDATA, "ABILITIES").matchAll(/"([a-z_]+)"/g)].map((m) => m[1]);
const names = [...tableOf(REFDATA, "ABILITY_NAMES").matchAll(/\("([^"]+)",\s*"([^"]+)",\s*"[^"]+"\)/g)].map((m) => ({ ja: m[1], en: m[2] }));
if (keys.length !== 26 || names.length !== keys.length) {
  console.error(`could not read the abilities from ${REFDATA} (${keys.length} keys, ${names.length} names)`);
  process.exit(1);
}
const abilities = keys.map((key, i) => ({ key, ...names[i] }));
const nm = (n) => ({ ja: n.name.ja_JP || n.name.en_US || n.key, en: n.name.en_US || n.key });
const subs = new Map(), specials = new Map();
for (const w of weapons) {
  if (w.sub) subs.set(w.sub.key, { key: w.sub.key, ...nm(w.sub) });
  if (w.special) specials.set(w.special.key, { key: w.special.key, ...nm(w.special) });
}
const kinds = { ability: abilities, sub: [...subs.values()], special: [...specials.values()] };
const weaponList = weapons.map((w) => ({ key: w.key, ...nm(w), sub: w.sub && w.sub.key, special: w.special && w.special.key, type: w.type && w.type.key }));

// width of a text in the panels' type, in half-width letters (a full-width letter counts two)
const width = (s) => [...s].reduce((a, c) => a + (/[ᄀ-ᅟ⺀-꓏가-힣豈-﫿︰-﹏＀-｠￠-￦]/.test(c) ? 2 : 1), 0);

let bad = 0;
const fail = (msg) => { bad++; console.error("  NG  " + msg); };
const langs = fs.readdirSync(path.join(here, "../locales")).filter((f) => f.endsWith(".json") && f !== "index.json").map((f) => f.slice(0, -5));
const cats = Object.fromEntries(langs.map((l) => [l, JSON.parse(read(`rust/web/app/locales/${l}.json`))]));
for (const lang of langs) {
  const c = cats[lang];
  const full = lang === "ja" ? "ja" : "en";
  let n = 0, widest = ["", 0];
  for (const [kind, items] of Object.entries(kinds)) {
    const seen = new Map();
    for (const it of kind === "ability" ? [...items, { key: "unknown" }] : items) {
      const id = `tag.${kind}.${it.key}`;
      const s = c[id];
      if (typeof s !== "string" || !s.trim()) { fail(`${lang}: ${id} is missing`); continue; }
      n++;
      if (seen.has(s)) fail(`${lang}: ${id} and tag.${kind}.${seen.get(s)} are both "${s}"`);
      seen.set(s, it.key);
      if (kind === "ability" && width(s) > widest[1]) widest = [s, width(s)];
      // a short name is never longer than the name it stands for
      if (it[full] && width(s) > width(it[full])) fail(`${lang}: ${id} "${s}" is longer than "${it[full]}"`);
    }
    // ids of the catalog that name nothing
    for (const id of Object.keys(c)) {
      if (id.startsWith(`tag.${kind}.`) && !(kind === "ability" && id.endsWith(".unknown")) && !items.some((it) => id === `tag.${kind}.${it.key}`)) fail(`${lang}: ${id} names no ${kind}`);
    }
  }
  if (widest[1] > 13) fail(`${lang}: the ability name "${widest[0]}" is ${widest[1]} letters wide (13 at most)`);
  for (const [kind, items] of [["weapon", weaponList], ["sub", kinds.sub], ["special", kinds.special], ["ability", abilities]]) {
    const seen = new Map();
    for (const it of items) {
      if (seen.has(it[full])) fail(`${lang}: the ${kind}s ${it.key} and ${seen.get(it[full])} are both "${it[full]}"`);
      seen.set(it[full], it.key);
    }
  }
  console.log(`${lang}: ${n} short names (26 abilities and the locked slot, ${kinds.sub.length} subs, ${kinds.special.length} specials), ${weaponList.length} weapons by their whole names; widest ability name "${widest[0]}"`);
}

const fx = process.argv.indexOf("--fixture");
if (fx >= 0) {
  // with the icons' paths under the data folder, as the core names them (a site with the icons)
  const files = [...tableOf(REFDATA, "ABILITY_NAMES").matchAll(/"([A-Za-z_]+\.png)"/g)].map((m) => m[1]);
  abilities.forEach((a, i) => { a.icon = `assets/skill/${files[i]}`; });
  for (const [list, icons, prefix] of [[kinds.sub, "SUB_ICONS", "Wsb_"], [kinds.special, "SPECIAL_ICONS", "Wsp_"]]) {
    const names = new Map([...tableOf(GEAR, icons).matchAll(/\("([a-z0-9_]+)",\s*"([A-Za-z_]+)"\)/g)].map((m) => [m[1], m[2]]));
    for (const it of list) if (names.has(it.key)) it.icon = `assets/subspe/${prefix}${names.get(it.key)}00.png`;
  }
  const table = path.join(root, "data/assets/WeaponInfoMain.json");
  if (fs.existsSync(table)) {
    const rows = new Map(JSON.parse(fs.readFileSync(table, "utf8")).filter((w) => w.Type === "Versus" && w.__RowId).map((w) => [String(w.Id), w.__RowId]));
    weapons.forEach((w, i) => {
      const id = (w.aliases || []).find((a) => rows.has(a));
      if (id) weaponList[i].icon = `assets/weapon_flat/Path_Wst_${rows.get(id)}.png`;
    });
  }
  fs.writeFileSync(process.argv[fx + 1], JSON.stringify({ weapons: weaponList, subs: kinds.sub, specials: kinds.special, abilities }));
  console.log(`fixture: ${process.argv[fx + 1]}`);
}
console.log(bad ? `${bad} problem(s)` : "every weapon, sub, special and ability has a name of its own");
process.exit(bad ? 1 : 0);
