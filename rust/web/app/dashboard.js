// The panels' contents (the same views as the native `s3 live --http` page), drawn from the
// analyzer's state JSON. The same panels serve the normal page, the OBS stream stage and the stream
// layout editor; charts size themselves to their panel. Each panel is drawn by a module of its own
// (`dash_*.js`); this one draws the panels a page shows from a state, and hands on what the pages use.
// The live pages draw several times a second: what is written is written only when it changed
// (`dom.js`), so the browser lays out again only what moved.
import { t } from "./i18n.js";
import { $, esc, setHtml, setText, setHidden } from "./dom.js";
import { applyColors, measured, measure, onChartResize, resultWord, clockLength } from "./dash_base.js";
import { liveBattle, reviewBattle, battleOver } from "./dash_battle.js";
import { drawFlow } from "./dash_flow.js";
import { drawMap, mapNote, resetMap } from "./dash_map.js";
import { drawGear } from "./dash_gear.js";
import { drawPlayers } from "./dash_players.js";
import { drawDeaths, drawAdvice } from "./dash_deaths.js";
import { drawScore } from "./dash_score.js";
import { drawEvalMini, drawEvalPanel } from "./dash_eval.js";
import { drawSession } from "./dash_session.js";

// (the review page draws the same panels for a battle of a recording; test/tags.html uses esc)
export { esc };
export { setSeek, setUnitScale, setTextScale, applyColors, mmss, resultWord, clockLength, clockAt } from "./dash_base.js";
export { reviewBattle, battleOver } from "./dash_battle.js";
export { drawFlow } from "./dash_flow.js";
export { drawMap } from "./dash_map.js";
export { drawGear } from "./dash_gear.js";
export { drawPlayers } from "./dash_players.js";
export { causeCell, drawDeaths, adviceRow, drawAdvice } from "./dash_deaths.js";
export { drawEval, drawReview } from "./dash_eval.js";
export { drawSession } from "./dash_session.js";

let lastState = null, lastView = {};

// The panels the page shows now (`shown(id)`): a panel out of sight is not drawn (the live page
// shows none of them while a battle is on, the stream page those its layout has on). One that comes
// into sight is drawn with the next state, or at once by `rerender`.
const PANEL_IDS = ["score", "eval", "flow", "players", "deaths", "gear", "map", "advice", "session"];
let shown = () => true;
export function setShown(fn) { shown = fn || (() => true); }

/// The panels for the analysis' state `s`. `view.opened`: a finished battle's review data, shown in
/// place of the battle under way (the live page's list of battles); `view.canOpen`: the list's
/// battles are buttons that open one.
export function render(s, view = {}) {
  lastState = s;
  lastView = view;
  const on = shown;
  if (!PANEL_IDS.some(id => on(id))) return;
  // (the charts' boxes before anything is written)
  for (const [id, svg] of [["flow", $("flow")], ["eval", $("ev_curve")]]) if (svg && on(id)) measured.set(svg, measure(svg));
  try {
    draw(s, s.battle, on, view.opened || null, !!view.canOpen);
  } finally {
    measured.clear();
  }
}

function draw(s, b, on, review, canOpen) {
  applyColors(review ? review.team_colors : s.team_colors);
  const live = !review && on("flow") ? liveBattle(s) : null;
  if (on("score")) drawScore(s);
  const ev = review ? (review.eval_now ? { now: review.eval_now, curve: review.eval || [], swings: review.swings || [], done: true, result: review.view.result } : null) : s.eval;
  if (on("score")) drawEvalMini(ev);
  if (review) {
    const v = review.view;
    if (on("flow")) {
      setHtml($("flow_title"), `<span class="review">${esc(t("ui.flow.review"))} #${v.index} ${esc(v.rule_ja)} / ${esc(v.stage_ja)} ${esc(resultWord(v.result))}</span>`);
      setHidden($("back"), false);
      drawFlow(reviewBattle(review));
    }
    if (on("eval")) drawEvalPanel(ev, review.review, clockLength(v));
    if (on("map")) drawMap(review.stage_map, v.rule || "", review.own_spawn, review.deaths, review.kills, review.trail, null, review.has_positions, false);
    if (on("deaths")) {
      setText($("dtitle"), `(#${v.index})`);
      drawDeaths(review.deaths || [], review.death_summary, review.death_advice, review.gear);
    }
    if (on("gear")) drawGear(review.gear);
    if (on("players")) drawPlayers(review.players, { review: true });
    if (on("advice")) drawAdvice(review.advice, review.death_advice, true);
  } else {
    if (on("flow")) {
      setHtml($("flow_title"), esc(t("ui.flow.title")));
      setHidden($("back"), true);
      drawFlow(live);
    }
    // (the evaluation's battle: the one under way, or the session's battle it names)
    if (on("eval")) drawEvalPanel(ev, s.review, clockLength(!ev || ev.index == null || (b && b.index === ev.index) ? b : (s.history || []).find(h => h.index === ev.index) || b));
    if (on("map")) {
      const p = s.position ? { ...s.position, fresh: (s.t || 0) - s.position.t < 3 && s.alive } : null;
      drawMap(s.stage_map, b && b.rule ? b.rule : "", s.own_spawn, s.deaths || [], s.kills || [], s.trail || [], p, !!s.position_model, true, !!(b && !b.finalized));
      mapNote(s);
    }
    if (on("deaths")) {
      setText($("dtitle"), t("ui.deaths.this"));
      drawDeaths(s.deaths || [], s.death_summary, s.death_advice, s.gear);
    }
    if (on("gear")) drawGear(s.gear);
    if (on("players")) drawPlayers(s.players);
    // the battle's advice, once it is over (`battleOver`)
    if (on("advice")) drawAdvice(s.advice, s.death_advice, battleOver(s));
  }
  if (on("session")) drawSession(s, review ? review.view.index : null, false, canOpen);
}

/// Redraw with the last state (after the panels changed size).
export function rerender() { resetMap(); if (lastState) render(lastState, lastView); }
onChartResize(rerender);
