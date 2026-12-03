// The session: its battles in a table.
import { t } from "./i18n.js";
import { $, esc, setHtml, setText } from "./dom.js";
import { resultWord } from "./dash_base.js";
import { myNumbers, xp, xpCell, challengeText } from "./dash_score.js";

// the win chance's range in a battle; a win from 25 % or lower is a comeback, a loss from 75 % or
// higher a lead lost
function winRange(v) {
  const r = v.win_range;
  if (!r) return "";
  const lo = Math.round(r[0]), hi = Math.round(r[1]);
  const tag = v.result === "win" && lo <= 25 ? `<span class="evtag up">${esc(t("ui.session.comeback"))}</span>` : v.result === "lose" && hi >= 75 ? `<span class="evtag down">${esc(t("ui.session.thrown"))}</span>` : "";
  return `${lo}–${hi}%${tag}`;
}

// (the live pages list the latest battle first; the review page in the order they were played;
// `selected`: the battle on show from the list; `canOpen`: its battles are buttons, as they are on
// the review page and on the live page, where a battle's review can be had)
export function drawSession(s, selected, inOrder, canOpen = inOrder) {
  const hist = s.history || [];
  const w = hist.filter(v => v.result === "win").length, l = hist.filter(v => v.result === "lose").length;
  const xs = hist.map(xp).filter(v => v != null);
  let rec = hist.length ? t("ui.record", { w, l }) : "";
  if (xs.length) {
    const first = hist.find(v => v.x_power_before != null);
    const from = first ? first.x_power_before : xs[0], to = xs[xs.length - 1], d = to - from;
    rec += "  " + t("ui.session.xp", { x: to.toFixed(1) }) + (Math.abs(d) >= 0.05 ? ` (${d >= 0 ? "+" : ""}${d.toFixed(1)})` : "");
  }
  setText($("srec"), rec);
  const html = (inOrder ? hist : hist.slice().reverse()).map(v => {
    const cnt = v.turf_percent ? esc(t("ui.session.turf", { o: v.turf_percent[0].toFixed(1), t: v.turf_percent[1].toFixed(1) })) : v.knockout ? esc(t("ui.session.ko")) : (v.count_ours != null && v.count_theirs != null ? `${100 - v.count_ours}-${100 - v.count_theirs}` : "");
    const n = myNumbers(v);
    const k = n.a ? `${n.k}<span class="sub">(${n.a})</span>` : n.k;
    const sel = selected != null && selected === v.index;
    return `<tr data-i="${v.index}" class="${sel ? "sel" : ""}"><td>${canOpen ? `<button type="button" class="rowbtn" data-i="${v.index}" aria-label="${esc(t("ui.session.open", { n: v.index }))}"${sel ? ` aria-current="true"` : ""}>${v.index}</button>` : v.index}</td><td class="l">${esc(v.rule_ja)} / ${esc(v.stage_ja)}</td><td class="${v.result || ""}">${esc(resultWord(v.result)) || "?"}</td><td class="c-cnt">${cnt}</td><td>${k}</td><td>${n.d}</td><td>${n.sp}</td><td class="c-ink">${n.inked != null ? esc(t("ui.session.inked", { n: n.inked })) : ""}</td><td class="c-spt">${v.sp_used_ours || v.sp_used_theirs ? `${v.sp_used_ours}-${v.sp_used_theirs}` : ""}</td><td class="c-xp">${xpCell(v)}</td><td class="c-ch">${esc(challengeText(v, true))}</td><td class="l c-aw">${esc((v.awards || []).join(t("ui.session.aw_sep")))}</td><td class="l c-wpn">${esc(v.me && v.me.weapon_ja || "")}</td><td class="l c-cause">${esc(v.top_cause || "")}</td><td class="c-ev">${winRange(v)}</td></tr>`;
  }).join("") || `<tr><td colspan="15" class="l meta">${esc(t("ui.session.none"))}</td></tr>`;
  // (a row's button that has the keyboard focus keeps it: the list is written when it changed)
  setHtml($("history"), html);
}
