// The evaluation (評価値): the win chance now, its factors, its curve, the big swings and the
// scoreboard's review of every player.
import { t } from "./i18n.js";
import { $, esc, setHtml, setText, setStyle, setAttr } from "./dom.js";
import { mmss, seekBtn, C, rgba, boxOf, chartSize, resultWord, clockAt } from "./dash_base.js";

// ------------------------------------------------------------------ the evaluation (評価値)
// points like a shogi engine's evaluation (+600 = 73 %), the sum of the factors below
const FACTOR_IDS = ["count", "alive", "kd", "special"];
const signed = v => (v > 0.5 ? "+" : v < -0.5 ? "−" : "±") + Math.abs(Math.round(v));

function factorDetail(id, st) {
  if (!st) return "";
  if (id === "count") {
    if (!st.count) return "";
    const pen = st.penalty && (st.penalty[0] || st.penalty[1]) ? " " + t("ui.eval.d.penalty", { o: st.penalty[0], t: st.penalty[1] }) : "";
    return t("ui.eval.d.count", { o: st.count[0], t: st.count[1] }) + pen;
  }
  if (id === "alive") return t("ui.vs", { o: st.alive[0], t: st.alive[1] });
  if (id === "kd") return t("ui.eval.d.kd", { o: st.deaths[0], t: st.deaths[1] });
  return t("ui.eval.d.sp", { o: st.sp_ready[0], t: st.sp_ready[1] });
}
// a bar from the middle: our colour to the right, theirs to the left (soft scale: 800 points = half way)
function midBar(p, cls) {
  const f = Math.abs(p) / (Math.abs(p) + 800) * 50;
  const left = p >= 0 ? 50 : 50 - f;
  return `<span class="${cls}"><i style="left:${left}%;width:${f}%;background:${p >= 0 ? C.ours : C.theirs}"></i><span class="mid"></span></span>`;
}

// (`len`: the length of the battle's clock in seconds: the axis is that long, and longer in overtime)
function drawEvalCurve(curve, swings, done, len) {
  const svg = $("ev_curve");
  const { r, k } = boxOf(svg);
  if (!r.height) return;
  const [W, H] = chartSize(svg, 480, 110);
  setAttr(svg, "viewBox", `0 0 ${W.toFixed(1)} ${H.toFixed(1)}`);
  // this chart is short, so chartSize draws it in a taller box; its text and margins grow by as
  // much, so the labels keep the size the player chose
  const f = Math.max(1, H / (r.height / k));
  const fs = 10 * f;
  const L = 32 * f, R = W - 8, T = 6, B = H - 16 * f;
  const last = curve.length ? curve[curve.length - 1][0] : 0;
  const span = Math.max(len, last);
  const x = e => L + Math.max(0, Math.min(1, e / span)) * (R - L);
  const y = w => B - w / 100 * (B - T);
  let g = `<rect x="0" y="0" width="${W}" height="${H}" fill="#141a20" fill-opacity="0.85"/>`;
  for (const v of [100, 50, 0]) g += `<line x1="${L}" y1="${y(v)}" x2="${R}" y2="${y(v)}" stroke="${v === 50 ? "#4a5562" : "#2a313a"}"/><text x="${L - 4 * f}" y="${y(v) + 3.5 * f}" fill="#8a94a0" font-size="${fs}" text-anchor="end">${v}</text>`;
  for (let m = 0; m <= Math.floor(span / 60); m++) {
    const tx = x(m * 60);
    // (the first and last labels stay inside the chart)
    const anchor = m === 0 ? "start" : m === Math.floor(span / 60) && tx > R - 2 * fs ? "end" : "middle";
    g += `<line x1="${tx}" y1="${T}" x2="${tx}" y2="${B}" stroke="#20262d"/><text x="${tx}" y="${H - 4 * f}" fill="#8a94a0" font-size="${fs}" text-anchor="${anchor}">${clockAt(m * 60, len)}</text>`;
  }
  if (curve.length > 1) {
    // the area between the curve and 50 %: our colour above, theirs below
    const pts = curve.map(([e, w]) => [x(e), y(w)]);
    const line = pts.map((p, i) => (i ? "L" : "M") + p[0].toFixed(1) + " " + p[1].toFixed(1)).join("");
    const area = line + `L${pts[pts.length - 1][0].toFixed(1)} ${y(50)}L${pts[0][0].toFixed(1)} ${y(50)}Z`;
    g += `<clipPath id="evAbove"><rect x="0" y="0" width="${W}" height="${y(50)}"/></clipPath><clipPath id="evBelow"><rect x="0" y="${y(50)}" width="${W}" height="${H}"/></clipPath>`;
    g += `<path d="${area}" fill="${rgba(C.ours, 0.35)}" clip-path="url(#evAbove)"/><path d="${area}" fill="${rgba(C.theirs, 0.35)}" clip-path="url(#evBelow)"/>`;
    g += `<path d="${line}" fill="none" stroke="#e8ecf1" stroke-width="1.4"/>`;
    const lp = pts[pts.length - 1];
    if (!done) g += `<circle cx="${lp[0]}" cy="${lp[1]}" r="${3 * f}" fill="#fff"/>`;
  }
  for (const sw of swings || []) {
    const sx = x(sw.at), up = sw.delta > 0, a = 4 * f, h = 7 * f;
    g += `<path d="M${sx - a} ${up ? T + h : B - h} L${sx + a} ${up ? T + h : B - h} L${sx} ${up ? T : B}Z" fill="${up ? C.ours : C.theirs}"/>`;
  }
  setHtml(svg, g);
  setAttr(svg, "data-axis", JSON.stringify({ t0: 0, span, L, R, W, top: T, bottom: B }));
}

// what changed in a big swing, in game terms ("4対4→4対1")
function swingText(sw) {
  const f = FACTOR_IDS[sw.factor] || "count";
  const a = factorDetail(f, sw.from), b = factorDetail(f, sw.to);
  return t("ui.eval.f." + f) + (a && b && a !== b ? " " + a + " → " + b : b ? " " + b : "");
}

export function drawReview(rv) {
  const el = $("ev_review");
  if (!rv) { setHtml(el, ""); return; }
  const rows = rv.players.map(p => {
    const who = p.me ? t("ui.eval.r.me") : t(p.team ? "ui.eval.r.enemy" : "ui.eval.r.ally", { n: p.rank });
    const name = p.weapon_name ? (p.me ? `${who} · ${p.weapon_name}` : p.weapon_name) : who;
    const cell = (v, typ, digits) => v == null ? "-" : `${v}<span class="typ">${typ.toFixed(digits)}</span>`;
    const pts = (p.kd || 0) + (p.ink || 0);
    return `<tr class="${p.team ? "t" : "o"}${p.me ? " me" : ""}"><td class="l" title="${esc(name)}">${esc(name)}</td>` +
      `<td>${cell(p.kill_or_assist, p.typical[0], 1)}</td><td>${cell(p.death, p.typical[1], 1)}</td><td class="c-sp">${cell(p.special, p.typical[2], 1)}</td><td>${cell(p.inked, p.typical[3], 0)}</td>` +
      `<td class="pt" style="color:${pts > 0.5 ? C.ours : pts < -0.5 ? C.theirs : "inherit"}">${signed(pts)}</td><td class="c-bar">${midBar(pts, "bar")}</td></tr>`;
  }).join("");
  const nw = rv.numbers_win != null ? `<span>${esc(t("ui.eval.r.numbers", { p: Math.round(rv.numbers_win * 100) }))}</span>` : "";
  setHtml(el, `<div class="head"><b>${esc(t("ui.eval.r.title"))}</b><span>${esc(t("ui.eval.r.note", { lo: Math.round(rv.band[0]), hi: Math.round(rv.band[1]) }))}</span>${nw}</div>` +
    `<table><thead><tr><th class="l"></th><th>${esc(t("ui.eval.r.ka"))}</th><th>${esc(t("ui.eval.r.d"))}</th><th class="c-sp">${esc(t("ui.eval.r.sp"))}</th><th>${esc(t("ui.eval.r.ink"))}</th><th>${esc(t("ui.eval.r.pts"))}</th><th class="c-bar"></th></tr></thead><tbody>${rows}</tbody></table>`);
}

// ev: {now, curve, swings, done, result}; rv: the scoreboard review (or null); len: the length of
// the battle's clock in seconds (`clockLength` of the battle): the evaluation's panel, and its line
// in the match situation's panel
export function drawEval(ev, rv, len = 300) {
  drawEvalPanel(ev, rv, len);
  drawEvalMini(ev);
}
// the evaluation in a line of the match situation's panel (the stream page's)
export function drawEvalMini(ev) {
  const el = $("sc_ev");
  if (!el) return;
  if (!ev || !ev.now) { setHtml(el, ""); return; }
  const n = ev.now, win = Math.round(n.win * 100);
  const col = n.value > 0.5 ? C.ours : n.value < -0.5 ? C.theirs : "";
  setHtml(el, `<span class="meta">${esc(t("ui.eval.title"))}</span><b style="color:${col || "inherit"}">${signed(n.value)}</b><span class="evmini"><i style="width:${(n.win * 100).toFixed(1)}%"></i></span><b>${esc(t("ui.eval.win", { p: win }))}</b>`);
}
export function drawEvalPanel(ev, rv, len = 300) {
  if (!ev || !ev.now) {
    // (no battle yet: no number, not an even one)
    setText($("ev_value"), "--"); setStyle($("ev_value"), "color", "");
    setText($("ev_win_o"), "--"); setText($("ev_win_t"), "--"); setStyle($("ev_bar"), "transform", "scaleX(0.5)");
    setHtml($("ev_factors"), ""); setHtml($("ev_swings"), ""); setHtml($("ev_review"), "");
    $("p_eval").querySelector(".ev").classList.remove("final");
    setText($("ev_note"), t("ui.eval.waiting"));
    drawEvalCurve([], [], true, len);
    return;
  }
  const n = ev.now, st = n.state || {};
  const win = Math.round(n.win * 100);
  const col = v => v > 0.5 ? C.ours : v < -0.5 ? C.theirs : "";
  setText($("ev_value"), signed(n.value));
  setStyle($("ev_value"), "color", col(n.value));
  setText($("ev_win_o"), win + "%"); setText($("ev_win_t"), (100 - win) + "%");
  setStyle($("ev_bar"), "transform", `scaleX(${n.win.toFixed(3)})`);
  setText($("ev_note"), ev.done
    ? [resultWord(ev.result), t("ui.eval.final")].filter(Boolean).join(" ")
    : st.overtime ? t("ui.eval.ot") : t("ui.eval.left", { t: mmss(st.left) }));
  setHtml($("ev_factors"), FACTOR_IDS.map((id, i) => {
    const p = n.factors[i] || 0;
    if (id === "count" && !st.count) return "";
    return `<span class="lab">${esc(t("ui.eval.f." + id))}<span class="d">${esc(factorDetail(id, st))}</span></span>${midBar(p, "fb")}<span class="pt" style="color:${col(p) || "var(--dim)"}">${signed(p)}</span>`;
  }).join(""));
  // (the review page: the whole curve is known, no "now" dot at its end)
  drawEvalCurve(ev.curve || [], ev.swings || [], ev.done || ev.all, len);
  // the live pages show the latest four; the review page every one, in order, with the moment to see
  const sw = ev.all ? (ev.swings || []) : (ev.swings || []).slice(-4).reverse();
  setHtml($("ev_swings"), sw.map(x => `<li>${ev.t0 != null ? seekBtn(ev.t0 + x.at - 4, t("rv.seek.swing")) : ""}<span class="t">${clockAt(x.at, len)}</span><span class="v" style="color:${col(x.delta)}">${signed(x.delta)}</span><span class="w">${Math.round(x.win_from)}→${Math.round(x.win_to)}%</span><span>${esc(swingText(x))}</span></li>`).join(""));
  drawReview(ev.done || ev.all ? rv : null);
  $("p_eval").querySelector(".ev").classList.toggle("final", !!(ev.done && rv));
}
