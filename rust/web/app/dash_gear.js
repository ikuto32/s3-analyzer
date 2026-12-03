// Every player's gear, by icon or by name, and the splatter's gear in the splat log.
import { t } from "./i18n.js";
import { iconsShown, iconUrl, shortName, abilityChips, kitName, dotLegend } from "./tags.js";
import { $, esc, setHtml, setText } from "./dom.js";

// ------------------------------------------------------------------ gear
// A weapon, sub, special or ability (`kind`) of the views that show pictures: its icon of the
// data folder's assets, or, when the site lacks that one, its short name (a weapon has none: its
// row shows the whole name). Sites without the icons draw the gear by name (`gearRow`, `tags.js`).
const icon = (it, cls, kind) => {
  if (!it) return `<span class="${cls} none"></span>`;
  const url = iconUrl(it.icon), tag = kind === "weapon" ? "" : shortName(kind, it);
  if (url) return `<img class="${cls}" src="${url}" alt="${esc(it.name)}" title="${esc(it.name)}" data-tag="${esc(tag)}">`;
  return tag ? `<span class="${cls} txt" title="${esc(it.name)}">${esc(tag)}</span>` : `<span class="${cls} none" title="${esc(it.name)}"></span>`;
};
// the abilities to know about in a fight (those only a main slot can have), counted per team
const NOTABLE = ["ninja_squid", "respawn_punisher", "haunt", "thermal_ink", "comeback", "last_ditch_effort", "opening_gambit", "tenacity", "drop_roller", "object_shredder", "stealth_jump", "ability_doubler"];
// the d-pad direction of each ally's tag on the map (where a super jump goes)
const DPAD = ["↑", "←", "→"];
function pieces(gear, byKey) {
  return (gear || []).map(pc => `<span class="pc">${icon(byKey(pc[0]), "m", "ability")}${pc.slice(1).map(a => a ? icon(byKey(a), "a", "ability") : "").join("")}</span>`).join("");
}
function gearRow(p, label, cls, g) {
  const known = p && (p.seen || p.weapon || (p.gear || []).some(pc => pc && pc.some(Boolean)));
  if (!known) return `<div class="gp ${cls} unseen"><span class="who">${esc(label)}</span><span class="meta">${esc(t("ui.gear.unseen"))}</span></div>`;
  const keys = (p.gear || []).map(pc => pc.map(a => a && a.key));
  if (!iconsShown()) {
    // by name: the weapon with its sub and its special, then the build (beside them when it fits
    // on the line, under them when not)
    const weapon = p.weapon ? `<b class="wn">${esc(p.weapon.name)}</b>` : `<span class="wn unk">${esc(t("ui.gear.no_weapon"))}</span>`;
    return `<div class="gp tx ${cls}"><span class="who">${esc(label)}</span><span class="gx"><span class="gk">${weapon}${kitName("sub", p.sub)}${kitName("special", p.special)}</span>` +
      `<span class="gb">${abilityChips(keys, k => abItem(g, k))}</span></span></div>`;
  }
  const kit = `<span class="kit">${icon(p.weapon, "w", "weapon")}${icon(p.sub, "s", "sub")}${icon(p.special, "s", "special")}</span>`;
  const name = p.weapon ? `<span class="wn">${esc(p.weapon.name)}</span>` : "";
  // with the sub abilities known (a death screen, the panel after the battle): the ability points
  const ap = p.full && (p.ap || []).length ? `<span class="ap">${p.ap.slice(0, 3).map(([k, n]) => `${esc(abName(g, k))} <b>${n}</b>`).join(" ")}</span>` : "";
  // (a weapon without a picture is told by its name, whatever the panel's width)
  return `<div class="gp ${cls}${p.weapon && !iconUrl(p.weapon.icon) ? " now" : ""}"><span class="who">${esc(label)}</span>${kit}<span class="pcs">${pieces(keys, k => abItem(g, k))}</span>${name}${ap}</div>`;
}
const abItem = (g, k) => k ? (g.abilities || []).find(a => a.key === k) || { key: k, name: k } : null;
const abName = (g, k) => (abItem(g, k) || { name: k }).name;
function notable(g, players) {
  const n = {};
  for (const p of players) for (const pc of (p && p.gear) || []) if (pc[0] && NOTABLE.includes(pc[0].key)) n[pc[0].key] = (n[pc[0].key] || 0) + 1;
  if (!iconsShown()) return NOTABLE.filter(k => n[k]).map(k => `<span class="nt">${esc(abName(g, k))} <b>${n[k]}</b></span>`).join("");
  return NOTABLE.filter(k => n[k]).map(k => `${icon(abItem(g, k), "a", "ability")}${esc(abName(g, k))} <b>${n[k]}</b>`).join(" ");
}
export function drawGear(g) {
  const body = $("gear_body");
  if (!g || !(g.players || []).length) {
    setHtml(body, `<div class="meta">${esc(t("ui.gear.hint"))}</div>`);
    setText($("gear_note"), "");
    return;
  }
  const ps = g.players;
  const ours = ps.slice(0, 4), theirs = ps.slice(4, 8);
  const rows = [gearRow(ours[0], t("ui.flow.me"), "ours me", g)].concat(ours.slice(1).map((p, i) => gearRow(p, `${DPAD[i]} ${t("ui.flow.ally")}`, "ours", g)));
  const enemy = theirs.map((p, i) => gearRow(p, `${t("ui.flow.enemy")} ${i + 1}`, "theirs", g));
  const nO = notable(g, ours), nT = notable(g, theirs);
  // (by name: what the dots of a build stand for)
  const legend = iconsShown() ? "" : `<div class="glegend">${dotLegend()}</div>`;
  setHtml(body, `<div class="gteam">${rows.join("")}${nO ? `<div class="gnote ours">${nO}</div>` : ""}</div>` +
    `<div class="gteam">${enemy.join("")}${nT ? `<div class="gnote theirs">${nT}</div>` : ""}</div>${legend}`);
  const seen = ps.filter(p => p.seen).length;
  setText($("gear_note"), seen < ps.length ? t("ui.gear.partial", { n: seen, of: ps.length }) : "");
}
// the splatter's gear of a death (its death screen): per piece the main and the sub abilities,
// after the weapon that splatted the player; by name it is the build, on a line of its own under
// the death
export function killerGear(d, g) {
  if (!d.killer_gear || !g || !iconsShown()) return "";
  return `<span class="kg">${pieces(d.killer_gear, k => abItem(g, k))}</span>`;
}
export function killerBuild(d, g, cols = 8) {
  if (!d.killer_gear || !g || iconsShown()) return "";
  const chips = abilityChips(d.killer_gear, k => abItem(g, k));
  return chips ? `<tr class="kgr"><td></td><td class="l" colspan="${cols - 1}"><div class="kgb"><span class="kgl">${esc(t("ui.deaths.gear"))}</span><span class="gb">${chips}</span></div></td></tr>` : "";
}
