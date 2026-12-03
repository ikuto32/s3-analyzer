// The match situation: time, counts, the players alive, the special, the player's numbers.
import { t } from "./i18n.js";
import { $, esc, setHtml, setText, setStyle, setClass } from "./dom.js";
import { mmss, C, resultWord } from "./dash_base.js";

// the player's numbers of a battle: the result scoreboard's when it was read, else the live counts
export function myNumbers(v) {
  const me = v.me || {};
  const fromBoard = me.kill_or_assist != null && me.death != null;
  return {
    k: fromBoard ? me.kill_or_assist : v.kills,
    a: fromBoard ? me.assist : null,
    d: fromBoard ? me.death : v.deaths,
    sp: fromBoard && me.special != null ? me.special : v.specials,
    inked: me.inked,
    board: fromBoard,
  };
}
export const xp = v => v.x_power_after != null ? v.x_power_after : v.x_power_before;
export function xpCell(v) {
  if (v.x_power_after != null && v.x_power_before != null) {
    const d = v.x_power_after - v.x_power_before;
    return `${v.x_power_after.toFixed(1)} <span class="${d >= 0 ? "up" : "down"}">${d >= 0 ? "+" : ""}${d.toFixed(1)}</span>`;
  }
  return xp(v) != null ? xp(v).toFixed(1) : "";
}

// the challenge after a battle (X Match, Anarchy Series), as the lobby's panel showed it; `short`:
// the session table's cell
export function challengeText(v, short = false) {
  const c = v.challenge;
  if (!c) return "";
  const key = short ? (c.done ? "ui.session.ch_done" : "ui.session.ch") : (c.done ? "ui.post.challenge_done" : "ui.post.challenge");
  return t(key, { w: c.wins, l: c.losses });
}

// what the lobby showed after the battle: the challenge and the awards
function postLine(b) {
  if (!b) return "";
  const parts = [];
  const ch = challengeText(b);
  if (ch) parts.push(`<span class="pill">${esc(ch)}</span>`);
  if (b.turf_percent) parts.push(`<span class="pill">${esc(t("ui.post.turf", { o: b.turf_percent[0].toFixed(1), t: b.turf_percent[1].toFixed(1) }))}</span>`);
  if (b.cash) {
    const d = b.cash[1] - b.cash[0];
    parts.push(`<span class="meta">${esc(t("ui.post.cash"))}</span><b>${b.cash[1].toLocaleString()}</b>${d ? `<span class="up">+${d.toLocaleString()}</span>` : ""}`);
  }
  if (b.level) parts.push(`<span class="meta">${esc(t("ui.post.level"))}</span><b>${b.level[1]}</b>${b.level[1] > b.level[0] ? `<span class="up">${esc(t("ui.post.level_up"))}</span>` : ""}`);
  if (b.awards && b.awards.length) parts.push(`<span class="meta">${esc(t("ui.post.awards"))}</span>${b.awards.map(a => `<span class="award">${esc(a)}</span>`).join("")}`);
  return parts.join(" ");
}

export function drawScore(s) {
  const h = s.hud;
  const b = s.battle;
  setText($("timer"), h ? (h.overtime ? t("ui.score.ot") : mmss(h.timer)) : "-:--");
  // overtime: the gauge in the 延長中! box (the trailing team's colour; it drains while that team lacks
  // the objective)
  if (h && h.overtime) {
    const fill = h.ot_fill != null ? h.ot_fill : null;
    const col = h.ot_side === "Our" ? C.ours : h.ot_side === "Their" ? C.theirs : "#888";
    const secs = fill != null && s.ot_grace ? t("ui.score.ot.left", { n: Math.max(0, Math.round(fill * s.ot_grace)) }) : "";
    const who = t(h.ot_side === "Our" ? "ui.score.ot.ours" : h.ot_side === "Their" ? "ui.score.ot.theirs" : "ui.score.ot.any");
    setHtml($("ot"), `${esc(who)}<span class="otbar"><i style="height:${fill != null ? Math.round(fill * 100) : 100}%;background:${col}"></i></span>${esc(secs)}`);
  } else {
    setHtml($("ot"), "");
  }
  const cl = h && h.count_l != null ? h.count_l : null, cr = h && h.count_r != null ? h.count_r : null;
  setText($("count_l"), cl != null ? cl : "--");
  setText($("count_r"), cr != null ? cr : "--");
  setHtml($("pen"), h && (h.penalty_l || h.penalty_r) ? `${esc(t("ui.score.penalty"))} <b class="ours">+${h.penalty_l || 0}</b> <b class="theirs">+${h.penalty_r || 0}</b>` : "");
  const ld = $("lead");
  if (cl != null && cr != null && (cl < 100 || cr < 100)) { const d = cr - cl; setText(ld, d > 0 ? t("ui.score.ahead", { n: d }) : d < 0 ? t("ui.score.behind", { n: -d }) : t("ui.score.tied")); setStyle(ld, "color", d > 0 ? "var(--ok)" : d < 0 ? "var(--bad)" : "var(--dim)"); }
  else setText(ld, "");
  if (h) {
    const o = h.alive_l.filter(x => x).length, th = h.alive_r.filter(x => x).length;
    setText($("alive"), t("ui.vs", { o, t: th })); setClass($("alive"), "pill" + (o > th ? " adv" : o < th ? " dis" : ""));
    // a glowing icon: the special is ready; a crossed one: splatted
    const sp = s.sp_ready || [];
    const sq = (team, i, alive) => {
      const k = team ? 4 + i : i;
      return `<i class="${team ? "t" : ""}${alive ? "" : " dead"}${alive && sp[k] ? " sp" : ""}${!team && s.my_slot === i ? " me" : ""}"></i>`;
    };
    setHtml($("squids"), h.alive_l.map((a, i) => sq(0, i, a)).join("") + `<i class="gap"></i>` + h.alive_r.map((a, i) => sq(1, i, a)).join(""));
    const nsp = (from, alive) => [0, 1, 2, 3].filter(i => alive[i] && sp[from + i]).length;
    const so = nsp(0, h.alive_l), st = nsp(4, h.alive_r);
    setHtml($("spteam"), sp.length ? `<span class="meta">${esc(t("ui.score.ready"))}</span> <b style="color:${C.ours}">${esc(t("ui.score.ready_ours", { n: so }))}</b> <b style="color:${C.theirs}">${esc(t("ui.score.ready_theirs", { n: st }))}</b>` : "");
  } else {
    setText($("alive"), "--"); setClass($("alive"), "pill");
    setHtml($("squids"), "");
    setHtml($("spteam"), "");
  }
  const pct = h && h.special_pct != null ? h.special_pct : null, ready = h && h.special_ready;
  setText($("sp"), !h ? "--" : !s.alive && b && !b.finalized ? t("ui.score.splatted") : pct == null ? "--" : ready ? t("ui.score.sp_ready") : pct + "%");
  setClass($("sp"), "pill" + (ready && s.alive ? " ready" : ""));
  setClass($("spbar"), "spbar" + (ready ? " ready" : "")); setStyle($("spbar").firstElementChild, "width", (pct || 0) + "%");
  setText($("battle"), b ? [b.lobby_ja, `${b.rule_ja} / ${b.stage_ja}`, resultWord(b.result)].filter(Boolean).join("  ") : t("ui.waiting"));
  const hist = s.history || [];
  const w = hist.filter(v => v.result === "win").length, l = hist.filter(v => v.result === "lose").length;
  let kd = "";
  if (b) {
    const n = myNumbers(b);
    kd = `<b>${n.k}</b><span class="k">${esc(n.a ? t("ui.score.kills_assists", { n: n.a }) : t("ui.score.kills"))}</span><b>${n.d}</b><span class="k">${esc(t("ui.score.deaths"))}</span><b>${n.sp}</b><span class="k">${esc(t("ui.score.specials"))}</span>`;
  }
  if (hist.length) kd += `<span class="meta">${esc(t("ui.record", { w, l }))}</span>`;
  setHtml($("kdline"), kd);
  setHtml($("postline"), postLine(b));
}
