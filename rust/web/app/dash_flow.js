// The flow of a battle: the counts, the player advantage and every player's lane on one time axis.
import { t } from "./i18n.js";
import { $, esc, setHtml, setText, setAttr } from "./dom.js";
import { C, rgba, chartSize, clockAt } from "./dash_base.js";
import { aliveAt } from "./dash_battle.js";

// match flow: counts (top), player advantage (middle), one lane per player (bottom), shared time axis
// Where the two teams' counts go at the right end of the flow chart: by their value, the larger
// one above when they are close (ours above when they are equal), at least a digit apart, and both
// between the top and the bottom of the count area. Returns the labels with their baselines.
function countLabels(labels, y, top, bottom) {
  const GAP = 18, H = 10; // a 13 px digit: its line box is about 18 high, the digit 10 above its baseline
  const ls = labels.filter(Boolean).map((l) => ({ ...l, y: y(l.v) + 4 }));
  if (ls.length === 2) {
    const [hi, lo] = ls[1].v > ls[0].v ? [ls[1], ls[0]] : [ls[0], ls[1]];
    if (lo.y - hi.y < GAP) {
      const mid = (hi.y + lo.y) / 2;
      hi.y = mid - GAP / 2;
      lo.y = mid + GAP / 2;
    }
    const minY = top + H, maxY = bottom + 4;
    if (hi.y < minY) { lo.y += minY - hi.y; hi.y = minY; }
    if (lo.y > maxY) { hi.y -= lo.y - maxY; lo.y = maxY; }
  } else if (ls.length === 1) {
    ls[0].y = Math.min(bottom + 4, Math.max(top + H, ls[0].y));
  }
  return ls;
}

export function drawFlow(f) {
  const svg = $("flow");
  const [W, H] = chartSize(svg, 960, 300);
  setAttr(svg, "viewBox", `0 0 ${W.toFixed(1)} ${H.toFixed(1)}`);
  const t0 = f.t0 || 0;
  // (the axis is as long as the battle's clock, 5:00 or a Turf War's 3:00, and longer in overtime)
  const len = f.clock || 300;
  const span = Math.max(len, (f.tEnd || t0) - t0);
  const L = 58, R = W - 40;
  const x = t => L + Math.max(0, Math.min(1, (t - t0) / span)) * (R - L);
  // heights: one lane per player ~36 %, player advantage ~12 %, the counts the rest
  const axH = 14, gap = 4;
  const free = Math.max(80, H - (6 + 8 + 6 + gap + 4 + axH));
  const lH = Math.max(6, Math.min(16, free * 0.36 / 8));
  const aK = Math.max(2, Math.min(9, free * 0.12 / 8));
  const cT = 6, cB = cT + Math.max(30, free - 8 * lH - 8 * aK);
  const aM = cB + 8 + 4 * aK;
  const lT = aM + 4 * aK + 6;
  const laneY = i => lT + i * lH + (i >= 4 ? gap : 0);
  const axY = laneY(8) + 4;
  // thin lanes: one label per team (and a mark on the player's own lane)
  const perLane = lH >= 10;
  const lf = perLane ? Math.min(12, lH - 1) : 10;
  const y = v => cB - v / 100 * (cB - cT);
  let g = `<rect x="0" y="0" width="${W}" height="${H}" fill="#141a20" fill-opacity="0.85"/>`;
  for (const v of [100, 50, 0]) g += `<line x1="${L}" y1="${y(v)}" x2="${R}" y2="${y(v)}" stroke="#2a313a"/><text x="${L - 6}" y="${y(v) + 4}" fill="#8a94a0" font-size="10" text-anchor="end">${v}</text>`;
  g += `<text x="4" y="${cT + 6}" fill="#8a94a0" font-size="10">${esc(t("ui.flow.left"))}</text>`;
  for (let m = 0; m <= Math.floor(span / 60); m++) {
    const tx = x(t0 + m * 60);
    g += `<line x1="${tx}" y1="${cT}" x2="${tx}" y2="${axY}" stroke="#20262d"/><text x="${tx}" y="${axY + 12}" fill="#8a94a0" font-size="10" text-anchor="middle">${clockAt(m * 60, len)}</text>`;
  }
  g += `<text x="4" y="${aM + 4}" fill="#8a94a0" font-size="10">${esc(t("ui.flow.diff"))}</text><line x1="${L}" y1="${aM}" x2="${R}" y2="${aM}" stroke="#2a313a"/>`;
  let adv = 0, dis = 0, tot = 0;
  const tEnd = f.tEnd || t0;
  for (let t = t0; t < tEnd; t += 0.5) {
    let d = 0;
    for (let k = 0; k < 4; k++) d += (aliveAt(f, k, t) ? 1 : 0) - (aliveAt(f, 4 + k, t) ? 1 : 0);
    tot += 0.5; if (d > 0) adv += 0.5; else if (d < 0) dis += 0.5;
    if (!d) continue;
    const x1 = x(t), x2 = x(t + 0.5);
    g += `<rect x="${x1}" y="${d > 0 ? aM - d * aK : aM}" width="${Math.max(0.6, x2 - x1)}" height="${Math.abs(d) * aK}" fill="${d > 0 ? "#3a7d4c" : "#8a3a3a"}"/>`;
  }
  const me = f.mySlot;
  const bar = Math.max(2, lH - (perLane ? 3 : 1.5));
  g += `<defs><linearGradient id="spg" x1="0" x2="1" y1="0" y2="0"><stop offset="0" stop-color="#ffc2ea"/><stop offset="0.5" stop-color="#fff6b0"/><stop offset="1" stop-color="#ffffff"/></linearGradient></defs>`;
  for (let k = 0; k < 8; k++) {
    const ly = laneY(k), ours = k < 4;
    if (perLane) {
      const label = esc(t(ours ? (me === k ? "ui.flow.me" : "ui.flow.ally") : "ui.flow.enemy"));
      g += `<text x="4" y="${ly + lH - 2}" fill="${ours ? (me === k ? "#fff" : C.ours) : C.theirs}" font-size="${lf}" font-weight="${me === k ? 700 : 400}">${label}</text>`;
    } else if (me === k) {
      g += `<text x="${L - 4}" y="${ly + lH - 0.5}" fill="#fff" font-size="${Math.max(7, lH + 1)}" text-anchor="end" font-weight="700">${esc(t("ui.flow.me"))}</text>`;
    }
    g += `<rect x="${L}" y="${ly + 0.5}" width="${R - L}" height="${bar}" fill="${rgba(ours ? C.ours : C.theirs, 0.16)}"/>`;
    // the special ready (the icon glowed): a pastel band
    for (const [a, b] of ((f.ready || [])[k] || [])) g += `<rect x="${x(a)}" y="${ly + 0.5}" width="${Math.max(0.8, x(b) - x(a))}" height="${bar}" fill="url(#spg)" fill-opacity="0.85"/>`;
    for (const [a, b] of (f.dead[k] || [])) g += `<rect x="${x(a)}" y="${ly + 0.5}" width="${Math.max(0.8, x(b) - x(a))}" height="${bar}" fill="#555"/>`;
  }
  // the specials fired: a diamond on the player's lane
  for (const [t, k] of (f.uses || [])) {
    if (k == null || k > 7) continue;
    const cx = x(t), cy = laneY(k) + bar / 2 + 0.5, rr = Math.max(2.2, bar * 0.55);
    g += `<path d="M${cx} ${cy - rr} L${cx + rr} ${cy} L${cx} ${cy + rr} L${cx - rr} ${cy} Z" fill="#fff" stroke="${k < 4 ? C.ours : C.theirs}" stroke-width="1"/>`;
  }
  if (!perLane) {
    g += `<text x="4" y="${laneY(0) + 2 * lH + 4}" fill="${C.ours}" font-size="${lf}">${esc(t("ui.flow.ally"))}</text>`;
    g += `<text x="4" y="${laneY(4) + 2 * lH + 4}" fill="${C.theirs}" font-size="${lf}">${esc(t("ui.flow.enemy"))}</text>`;
  }
  const myY = me != null ? laneY(me) + lH / 2 + 3 : lT - 4;
  for (const k of f.kills) g += `<text x="${x(k[0])}" y="${myY}" fill="#fff" font-size="${lf}" text-anchor="middle">★</text>`;
  for (const t of f.specials) g += `<circle cx="${x(t)}" cy="${myY - 3}" r="3" fill="#f08020" stroke="#fff" stroke-width="0.8"/>`;
  for (const d of f.deaths) g += `<text x="${x(d.t)}" y="${cB - 2}" fill="#ff5c5c" font-size="12" text-anchor="middle" font-weight="700">✕</text>`;
  // the times nothing was read (the page was loaded again): a hatched band, and no line across it
  const gaps = f.gaps || [];
  if (gaps.length) {
    g += `<defs><pattern id="gaph" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="6" height="6" fill="#141a20"/><line x1="0" y1="0" x2="0" y2="6" stroke="#5a6470" stroke-width="2"/></pattern></defs>`;
    for (const [a, b] of gaps) {
      const gx = x(a), gw = Math.max(2, x(b) - x(a));
      g += `<rect class="gap" x="${gx.toFixed(1)}" y="${cT}" width="${gw.toFixed(1)}" height="${(axY - cT).toFixed(1)}" fill="url(#gaph)" fill-opacity="0.9"><title>${esc(t("ui.flow.gap"))}</title></rect>`;
      if (gw >= 46) g += `<text x="${(gx + gw / 2).toFixed(1)}" y="${cT + 12}" fill="#c3cad3" font-size="10" text-anchor="middle">${esc(t("ui.flow.gap_short"))}</text>`;
    }
  }
  const across = (from, to) => gaps.some(([a, b]) => from <= a + 0.01 && to >= b - 0.01);
  const path = (idx, color) => {
    let d = "", pen = false, lv = null, lt = null;
    for (const p of f.counts) {
      const v = p[idx]; if (v == null || isNaN(v)) { pen = false; continue; }
      if (pen && lt != null && across(lt, p[0])) pen = false;
      if (pen && lv != null) d += "L" + x(p[0]).toFixed(1) + " " + y(lv).toFixed(1) + " ";
      d += (pen ? "L" : "M") + x(p[0]).toFixed(1) + " " + y(v).toFixed(1) + " "; pen = true; lv = v; lt = p[0];
    }
    if (pen && lt != null && tEnd > lt) d += "L" + x(tEnd).toFixed(1) + " " + y(lv).toFixed(1) + " ";
    return { d: `<path d="${d}" fill="none" stroke="${color}" stroke-width="2.4"/>`, last: lv };
  };
  const a = path(1, C.ours), b = path(2, C.theirs);
  g += a.d + b.d;
  for (const l of countLabels([a.last != null ? { v: a.last, col: C.ours } : null, b.last != null ? { v: b.last, col: C.theirs } : null], y, cT, cB)) {
    g += `<text x="${R + 3}" y="${l.y.toFixed(1)}" fill="${l.col}" font-size="13" font-weight="700">${l.v}</text>`;
  }
  setHtml(svg, g);
  setAttr(svg, "data-axis", JSON.stringify({ t0, span, L, R, W, top: cT, bottom: axY }));
  let wipesFor = 0, wipesAg = 0, pO = 4, pT = 4;
  for (let t = t0; t < tEnd; t += 0.5) {
    let o = 0, th = 0;
    for (let k = 0; k < 4; k++) { o += aliveAt(f, k, t) ? 1 : 0; th += aliveAt(f, 4 + k, t) ? 1 : 0; }
    if (th === 0 && pT > 0) wipesFor++; if (o === 0 && pO > 0) wipesAg++; pO = o; pT = th;
  }
  const usesO = (f.uses || []).filter(u => u[1] < 4).length, usesT = (f.uses || []).filter(u => u[1] >= 4).length;
  setText($("flow_note"), tot > 20 ? t("ui.flow.note.adv", { adv: Math.round(adv / tot * 100), dis: Math.round(dis / tot * 100) }) +
    (wipesFor || wipesAg ? t("ui.flow.note.wipes", { won: wipesFor, lost: wipesAg }) : "") +
    (usesO || usesT ? t("ui.flow.note.sp", { o: usesO, t: usesT }) : "") : "");
}
