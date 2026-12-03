// The battle on show in the panels, and the playhead on the charts: the evaluation and the map
// at the moment the playhead is at.
import { drawFlow, drawEval, drawReview, drawMap, drawGear, drawPlayers, drawAdvice, reviewBattle, resultWord, clockLength } from "./dashboard.js";
import { t } from "./i18n.js";
import { $, setAttr, setText } from "./dom.js";
import { S } from "./review_state.js";
import { drawLives } from "./review_lives.js";
import { drawDeathSummary } from "./dash_deaths.js";
import { head, seek_ } from "./review_player.js";
import { startOf, endOf } from "./review_open.js";
import { hms } from "./review_library.js";

const axes = {};
let momentKey = null;

export function drawBattle() {
  const d = S.cur, v = d.view;
  $("flow_title").textContent = `#${v.index} ${v.rule_ja} / ${v.stage_ja} ${resultWord(v.result)}`;
  drawFlow(reviewBattle(d));
  addHead("flow");
  drawLives(d);
  drawPosition(true);
  // (the summary of this battle's own deaths; its advice is in the advice panel)
  drawDeathSummary(d.death_summary, null);
  drawAdvice(d.advice, d.death_advice, true);
  drawGear(d.gear);
  drawPlayers(d.players, { review: true });
  drawMoment(true);
}

// the evaluation at the moment the playhead is at (one a second, as the curve)
function momentAt(time) {
  const d = S.cur, ms = d.moments || [];
  if (!ms.length) return null;
  if (d.t_end != null && time > d.t_end + 1) return { i: "end", m: d.eval_now || ms[ms.length - 1], done: true };
  const e = time - d.t_start;
  let lo = 0, hi = ms.length - 1;
  if (e <= ms[0].state.elapsed) return { i: 0, m: ms[0], done: false };
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (ms[mid].state.elapsed <= e) lo = mid; else hi = mid - 1;
  }
  return { i: lo, m: ms[lo], done: false };
}

export function drawMoment(force) {
  const d = S.cur;
  if (!d) return;
  const at = momentAt(head.time());
  // no evaluation (an older reading): the note and the scoreboard review only
  $("p_eval").classList.toggle("rv-noeval", !at);
  if (!at) {
    if (force) {
      drawEval(null, null, clockLength(d.view));
      $("ev_note").textContent = t(S.rec.has_eval ? "rv.eval.none" : "rv.eval.old");
      drawReview(d.review);
    }
    return;
  }
  if (!force && at.i === momentKey) return;
  momentKey = at.i;
  drawEval({ now: at.m, curve: d.eval || [], swings: d.swings || [], done: at.done, result: d.view.result, t0: d.t_start, all: true }, d.review, clockLength(d.view));
  addHead("ev_curve");
  updateHeads();
}

// where the player was at the moment the playhead is at (the map's marker; a fix up to 3 s old)
let posKey = null;
function posAt(time) {
  const tr = (S.cur && S.cur.track) || [];
  if (!tr.length || time < tr[0][0]) return null;
  let lo = 0, hi = tr.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (tr[mid][0] <= time) lo = mid; else hi = mid - 1;
  }
  const p = tr[lo];
  return time - p[0] <= 3 ? { i: lo, x: p[1], y: p[2], heading: p[3], fresh: true } : null;
}
export function drawPosition(force) {
  const d = S.cur;
  if (!d) return;
  const p = posAt(head.time());
  const key = p ? p.i : null;
  if (!force && key === posKey) return;
  posKey = key;
  drawMap(d.stage_map, d.view.rule || "", d.own_spawn, d.deaths, d.kills, d.trail, p, d.has_positions, false);
}

// ------------------------------------------------------------------ the playhead on the charts
// (a chart that was not drawn again still has its line)
function addHead(id) {
  const svg = $(id);
  if (!svg || !svg.dataset.axis) return;
  axes[id] = JSON.parse(svg.dataset.axis);
  let l = svg.querySelector(".rv-playhead");
  if (!l) {
    l = document.createElementNS("http://www.w3.org/2000/svg", "line");
    l.setAttribute("class", "rv-playhead");
    l.id = id + "_head";
    svg.appendChild(l);
  }
  setAttr(l, "y1", String(axes[id].top));
  setAttr(l, "y2", String(axes[id].bottom));
  updateHeads();
}

// chart time of a moment: the flow chart runs on video seconds, the curve on seconds since GO
const chartTime = (id, time) => (id === "ev_curve" ? time - S.cur.t_start : time);

// (the playhead and the scene's controls are drawn every frame while it plays: only what changed
// is written, `dom.js`)
export function updateHeads() {
  if (!S.cur) return;
  const time = head.time();
  for (const id of ["flow", "ev_curve"]) {
    const l = $(id + "_head"), ax = axes[id];
    if (!l || !ax) continue;
    const f = (chartTime(id, time) - ax.t0) / ax.span;
    const show = f >= 0 && f <= 1;
    if (l.style.display !== (show ? "" : "none")) l.style.display = show ? "" : "none";
    if (!show) continue;
    const x = (ax.L + f * (ax.R - ax.L)).toFixed(1);
    setAttr(l, "x1", x);
    setAttr(l, "x2", x);
  }
}

export function chartClicks(id) {
  $(id).addEventListener("click", ev => {
    const ax = axes[id];
    if (!ax || !S.cur) return;
    const r = $(id).getBoundingClientRect();
    const x = (ev.clientX - r.left) / r.width * ax.W;
    const f = (x - ax.L) / (ax.R - ax.L);
    if (f < -0.03 || f > 1.03) return;
    const tt = ax.t0 + Math.max(0, Math.min(1, f)) * ax.span;
    seek_(id === "ev_curve" ? S.cur.t_start + tt : tt, false);
  });
}

// the controls of the page's own clock (a review without a video)
export function drawTransport() {
  if (head.video || $("novideo").hidden || !S.cur) return;
  const b = $("vp_play");
  const playing = head.playing;
  const label = t(playing ? "rv.vp.pause" : "rv.vp.play");
  setText(b, playing ? "⏸" : "▶");
  setAttr(b, "aria-label", label);
  setAttr(b, "title", label);
  const lo = Math.max(0, startOf(S.cur)), hi = endOf(S.cur);
  const pos = $("vp_pos");
  setAttr(pos, "min", lo.toFixed(1));
  setAttr(pos, "max", hi.toFixed(1));
  if (document.activeElement !== pos || playing) pos.value = Math.max(lo, Math.min(hi, head.t)).toFixed(1);
  const total = (S.cur.t_end != null ? S.cur.t_end : hi) - S.cur.t_start;
  const e = head.t - S.cur.t_start;
  setText($("vp_time"), `${e < 0 ? "-" : ""}${hms(Math.abs(e))} / ${hms(total)}`);
}

/// The evaluation is drawn again with the next moment (another battle is on show).
export function resetMoment() { momentKey = null; }
