// The data panels' markup: the same panels stand on the live page, on the stream stage (OBS), in
// the layout editor and (some of them) on the review page. dashboard.js draws into them.
import { SITE } from "./features.js";
import { t } from "./i18n.js";
import { esc } from "./dom.js";

const T = (id) => esc(t(id));
const head = (id, title, note) => `<h2 id="h_${id}"><span${title.id ? ` id="${title.id}"` : ""}>${T(title.text)}</span>${note ? ` ${note}` : ""}</h2>`;
const deathsTable = () => `<div class="tablewrap" id="dwrap"><table><thead><tr><th scope="col">#</th><th scope="col">${T("ui.deaths.col.time")}</th><th scope="col" class="l">${T("ui.deaths.col.by")}</th><th scope="col" class="l c-zone">${T("ui.deaths.col.where")}</th><th scope="col" class="c-alive">${T("ui.deaths.col.players")}</th><th scope="col" class="c-count">${T("ui.deaths.col.count")}</th><th scope="col">${T("ui.deaths.col.sp")}</th><th scope="col" class="c-life">${T("ui.deaths.col.alive")}</th></tr></thead><tbody id="dtable"></tbody></table></div>`;
const sessionTable = (cls) => `<div class="tablewrap${cls ? " " + cls : ""}"><table><thead><tr><th scope="col">#</th><th scope="col" class="l">${T("ui.session.col.rule")}</th><th scope="col">${T("ui.session.col.result")}</th><th scope="col" class="c-cnt">${T("ui.session.col.count")}</th><th scope="col">${T("ui.session.col.kills")}</th><th scope="col">${T("ui.session.col.deaths")}</th><th scope="col">${T("ui.session.col.sp")}</th><th scope="col" class="c-ink">${T("ui.session.col.inked")}</th><th scope="col" class="c-spt">${T("ui.session.col.sp_teams")}</th><th scope="col" class="c-xp">${T("ui.session.col.xp")}</th><th scope="col" class="c-ch">${T("ui.session.col.challenge")}</th><th scope="col" class="l c-aw">${T("ui.post.awards")}</th><th scope="col" class="l c-wpn">${T("ui.session.col.weapon")}</th><th scope="col" class="l c-cause">${T("ui.session.col.cause")}</th><th scope="col" class="c-ev">${T("ui.session.col.eval")}</th></tr></thead><tbody id="history"></tbody></table></div>`;
const legend = () => `<div class="legend">
  <span><i style="background:var(--ours)"></i>${T("ui.legend.count_ours")}</span><span><i style="background:var(--theirs)"></i>${T("ui.legend.count_theirs")}</span>
  <span><i style="background:#3a7d4c"></i>${T("ui.legend.adv")}</span><span><i style="background:#8a3a3a"></i>${T("ui.legend.disadv")}</span>
  <span><i style="background:#555"></i>${T("ui.legend.splatted")}</span><span><i class="spsw"></i>${T("ui.legend.sp_ready")}</span><span>${T("ui.legend.sp_used")}</span><span>${T("ui.legend.my_kill")}</span><span>${T("ui.legend.my_special")}</span><span class="mydeath">${T("ui.legend.my_death")}</span>
</div>`;

// (`review`: the review page's variants: the chart takes clicks, every swing is listed)
const PANELS = {
  game: () => `<video id="video" playsinline muted aria-label="${T("ed.panel.game")}"></video><img id="snap" alt="${T("ed.panel.game")}"><div id="gamemsg" role="status"></div>`,
  score: () => `<h2 class="vh" id="h_score">${T("ed.panel.score")}</h2><div class="sc-grid">
    <div class="sc-head"><span id="battle">${T("ui.waiting")}</span><span id="ot"></span><span id="pen"></span></div>
    <div class="sc-main">
      <div class="timer" id="timer">-:--</div>
      <div class="score"><span class="lab">${T("ui.ours")}</span><span class="n ours" id="count_l">--</span><span class="meta">-</span><span class="n theirs" id="count_r">--</span><span class="lab">${T("ui.theirs")}</span></div>
      <div class="lead" id="lead"></div>
    </div>
    <div class="sc-row sc-alive"><span class="meta">${T("ui.players")}</span><span class="pill" id="alive">--</span><span class="squids" id="squids"></span></div>
    <div class="sc-row sc-sp"><span class="meta">${T("ui.special")}</span><span class="pill" id="sp">--</span><span class="spbar" id="spbar"><div style="width:0%"></div></span><span id="spteam"></span></div>
    <div class="sc-row sc-kd" id="kdline"></div>
    <div class="sc-row sc-post" id="postline"></div>
    <div class="sc-row sc-ev" id="sc_ev"></div>
  </div>`,
  eval: (o) => `${head("eval", { text: "ui.eval.title" }, `<span class="note" id="ev_note"></span>`)}
    <div class="ev-top">
      <div class="ev-num" id="ev_value">--</div>
      <div class="ev-win"><b class="ours" id="ev_win_o">--</b><span class="ev-bar"><i id="ev_bar" style="transform:scaleX(0.5)"></i></span><b class="theirs" id="ev_win_t">--</b></div>
    </div>
    <div class="ev-factors" id="ev_factors"></div>
    ${o.review ? `<div class="rv-chart"><svg id="ev_curve" viewBox="0 0 480 110" role="img" aria-label="${T("ui.eval.title")}"></svg></div><h3 class="rv-sub">${T("rv.swings")}</h3>` : `<svg id="ev_curve" viewBox="0 0 480 110" role="img" aria-label="${T("ui.eval.title")}"></svg>`}
    <ul class="ev-swings" id="ev_swings"></ul>
    <div class="ev-review" id="ev_review"></div>`,
  flow: (o) => `${head("flow", { text: "ui.flow.title", id: "flow_title" }, `<span class="note" id="flow_note"></span>${o.review ? "" : ` <button id="back" class="small" type="button" hidden>${T("ui.flow.back")}</button>`}`)}
    ${o.review ? `<div class="rv-chart"><svg id="flow" viewBox="0 0 960 300" role="img" aria-label="${T("ui.flow.title")}"></svg></div>` : `<svg id="flow" viewBox="0 0 960 300" role="img" aria-label="${T("ui.flow.title")}"></svg>`}
    ${legend()}`,
  deaths: (o) => `${head("deaths", { text: "ui.deaths.title" }, `<span class="note" id="dtitle">${o.review ? "" : T("ui.deaths.this")}</span>`)}
    ${deathsTable()}
    <div class="sum" id="dsum"></div>
    <ul id="dadvice"></ul>`,
  gear: (o) => `${head("gear", { text: "ui.gear.title" }, `<span class="note" id="gear_note"></span>`)}
    <div class="gear-body" id="gear_body">${o.review ? "" : `<div class="meta">${T("ui.gear.hint")}</div>`}</div>`,
  players: (o) => `${head("players", { text: "ui.players.title" }, `<span class="note" id="pl_note"></span>`)}
    <div class="pl-body" id="pl_body"><div class="meta">${T(o.review ? "ui.players.none" : "ui.players.waiting")}</div></div>
    <p class="pl-foot">${T("ui.players.foot")}</p>`,
  map: (o) => `${head("map", { text: "ui.map.title" }, `<span class="note legend-note">${T("ui.map.legend")}</span>`)}
    <div id="map"><div class="nomap">${T(o.review ? "ui.map.unknown" : "ui.waiting")}</div></div>${o.review ? "" : `<p class="mapnote" id="map_note" role="status" hidden></p>`}`,
  // the battle's advice and knowledge, after the battle
  advice: () => `${head("advice", { text: "ui.advice.title" })}<ul id="advice_list" class="adv-items"></ul>`,
  // (the review page: the battle life by life, each played from its start and stopped at its death,
  // with the splat that ended it and the advice for both: the review's splat log)
  lives: () => `${head("lives", { text: "ui.lives.title" }, `<span class="note" id="lives_now"></span>`)}
    <div class="lives-bar"><button type="button" class="small" id="life_prev">${T("ui.lives.prev")}</button><button type="button" class="small" id="life_next">${T("ui.lives.next")}</button><span class="meta">${T("ui.lives.keys")}</span></div>
    <div class="tablewrap"><table class="lives"><thead><tr><th scope="col">#</th><th scope="col">${T("ui.lives.col.when")}</th><th scope="col">${T("ui.lives.col.alive")}</th><th scope="col">${T("ui.lives.col.kills")}</th><th scope="col">${T("ui.lives.col.sp")}</th><th scope="col" class="c-lnum">${T("ui.lives.col.players")}</th><th scope="col" class="l">${T("ui.lives.col.end")}</th><th scope="col" class="c-alive">${T("ui.deaths.col.players")}</th><th scope="col" class="c-count">${T("ui.deaths.col.count")}</th><th scope="col">${T("ui.deaths.col.sp")}</th></tr></thead><tbody id="lives"></tbody></table></div>
    <div class="sum" id="dsum"></div>`,
  session: (o) => `${head("session", { text: o.review ? "rv.battles" : "ui.session.title" }, `<span class="note" id="srec"></span>`)}
    ${sessionTable(o.review ? "rv-battles" : "")}`,
};
const CLASS = { game: "wide", score: "wide", flow: "wide", session: "wide" };
const INNER = { score: "inner sc", eval: "inner ev", gear: "inner gear", players: "inner pl" };

/// One panel as a section (`opts.review`: the review page's variant).
function panelHtml(id, opts = {}) {
  const wide = !opts.review && CLASS[id] ? " " + CLASS[id] : "";
  return `<section class="panel${wide}" data-panel="${id}" id="p_${id}" aria-labelledby="h_${id}"><div class="${INNER[id] || "inner"}">${PANELS[id](opts)}</div></section>`;
}

/// Put the panels into `stage` in this order (the game panel's heading is its picture's name).
export function mountPanels(stage, ids, opts = {}) {
  // (a site without the stage drawings has no map panel at all)
  ids = ids.filter((id) => id !== "map" || SITE.map);
  stage.innerHTML = ids.map((id) => panelHtml(id, opts)).join("");
  const game = stage.querySelector("#p_game");
  if (game) { game.removeAttribute("aria-labelledby"); game.setAttribute("aria-label", t("ed.panel.game")); }
}

/// The panels of the live page and of the stream stage, as they follow each other.
export const ALL = ["score", "game", "eval", "flow", "players", "deaths", "gear", "map", "advice", "session"];
