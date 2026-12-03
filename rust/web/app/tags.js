// Names in place of pictures. A site can be built without the game's weapon, sub, special and
// ability icons (`s3 site build --without icons`); its panels then show every one of them by name:
//   - a weapon by its whole name (nothing shorter tells 174 weapons apart);
//   - a sub or a special by its name, by a shorter one where room is tight (`tag.sub.<key>`,
//     `tag.special.<key>` in the catalogs);
//   - a player's abilities as their build: one short name per ability (`tag.ability.<key>`) with a
//     large dot for every main slot and a small dot for every sub slot it fills. The twelve slots
//     of the three gear pieces, counted per ability instead of spread over twelve places.
// The short names are the ones players write themselves; no two of a kind are alike in a language
// (`test/tags.mjs` checks every catalog).
// Whether a picture exists is read from the site's list of data files, so a picture that is not
// there is never asked for.
import { t } from "./i18n.js";
import { dataUrl } from "./env.js";
import { manifest } from "./data.js";
import { esc } from "./dom.js";

// undefined: not asked yet; null: the site has no list of its files; else the listed paths
let files;
let pictures = false;

/// Read which pictures the site has. Call once before the first drawing; resolves to whether the
/// gear views show pictures.
export async function loadIcons() {
  const m = await manifest();
  files = m ? new Set(Object.keys(m.files)) : null;
  const any = prefix => { for (const k of files) if (k.startsWith(prefix)) return true; return false; };
  // (a site without a list cannot tell: pictures are tried, and one that fails turns into its name)
  pictures = files === null || (any("assets/skill/") && any("assets/subspe/") && any("assets/weapon_flat/"));
  if (typeof document !== "undefined") document.documentElement.classList.toggle("no-icons", !pictures);
  return pictures;
}

/// Whether the site has the data file (a path under the data folder): true or false by its list of
/// files, null when it has no list (or the list has not been read yet) and cannot tell.
export const siteHas = rel => (files ? files.has(rel) : null);

/// Whether the gear views show pictures (false until `loadIcons` has answered).
export const iconsShown = () => pictures;

/// The address of a picture of the data folder, or null when the site does not have it.
export function iconUrl(rel) {
  if (!rel || !pictures) return null;
  return files == null || files.has(rel) ? dataUrl(rel) : null;
}

/// The short name of a sub, a special or an ability (`kind`), the item's own name without one.
export function shortName(kind, it) {
  if (!it) return "";
  const id = "tag." + kind + "." + it.key;
  const s = t(id);
  return s === id ? it.name || it.key : s;
}

// the abilities only a main slot can hold (one piece each): shown without dots
const MAIN_ONLY = new Set(["opening_gambit", "last_ditch_effort", "tenacity", "comeback", "ninja_squid", "haunt", "thermal_ink", "respawn_punisher", "ability_doubler", "stealth_jump", "object_shredder", "drop_roller"]);
// what an ability works on: the colour of its dots
const FAMILY = {
  ink_saver_main: "ink", ink_saver_sub: "ink", ink_recovery_up: "ink",
  run_speed_up: "move", swim_speed_up: "move", intensify_action: "move",
  special_charge_up: "spc", special_saver: "spc", special_power_up: "spc",
  quick_respawn: "back", quick_super_jump: "back",
  sub_power_up: "sub", ink_resistance_up: "res", sub_resistance_up: "res",
};

/// A build from its pieces (`[[main, sub, sub, sub] x 3]` of ability keys, null where unknown):
/// `[{key, mains, subs}]`, the main-only abilities first (headgear, clothing, shoes), then the
/// others by ability points (a main 10, a sub 3), slots not unlocked yet last.
export function build(pieces) {
  const m = new Map();
  (pieces || []).forEach((pc, i) => (pc || []).forEach((k, j) => {
    if (!k) return;
    let e = m.get(k);
    if (!e) { e = { key: k, mains: 0, subs: 0, at: i * 4 + j }; m.set(k, e); }
    if (j === 0) e.mains++; else e.subs++;
  }));
  const rank = e => (e.key === "unknown" ? 2 : MAIN_ONLY.has(e.key) ? 0 : 1);
  const pts = e => e.mains * 10 + e.subs * 3;
  return [...m.values()].sort((a, b) => rank(a) - rank(b) || (rank(a) === 1 ? pts(b) - pts(a) : 0) || a.at - b.at);
}

const dots = (mains, subs) => `<span class="dots">${"<i class=\"M\"></i>".repeat(mains)}${[...Array(subs)].map((_, k) => (k && k % 3 === 0 ? "<i class=\"g\"></i>" : "<i></i>")).join("")}</span>`;

/// The abilities of a build as names with dots. `item(key)` gives `{key, name}`.
export function abilityChips(pieces, item) {
  return build(pieces).map(e => {
    const it = item(e.key) || { key: e.key, name: e.key };
    const title = esc(t("ui.gear.slots", { name: it.name, m: e.mains, s: e.subs }));
    const name = esc(shortName("ability", it));
    // (`m0`: in no main slot — narrow panels show the main slots alone, as they do with icons)
    if (e.key === "unknown") return `<span class="abil unk m0" title="${title}">${name}${dots(e.mains, e.subs)}</span>`;
    if (MAIN_ONLY.has(e.key) && e.mains === 1 && !e.subs) return `<span class="abil only" title="${esc(it.name)}">${name}</span>`;
    return `<span class="abil f-${FAMILY[e.key] || "x"}${e.mains ? "" : " m0"}" title="${title}">${name}${dots(e.mains, e.subs)}</span>`;
  }).join("");
}

/// A sub (`kind` "sub") or a special by name: the whole name, and the short one for narrow panels.
export function kitName(kind, it) {
  if (!it) return "";
  const full = it.name || it.key, short = shortName(kind, it);
  const body = short && short !== full ? `<span class="f">${esc(full)}</span><span class="s">${esc(short)}</span>` : esc(full);
  return `<span class="kt ${kind === "sub" ? "sb" : "sp"}" title="${esc(t(`ui.gear.kit.${kind}`, { name: full }))}">${body}</span>`;
}

/// What the dots mean (shown with a build).
export const dotLegend = () => `<span class="lg"><span class="dots"><i class="M"></i></span>${esc(t("ui.gear.legend.main"))}</span><span class="lg sub"><span class="dots"><i></i></span>${esc(t("ui.gear.legend.sub"))}</span>`;
