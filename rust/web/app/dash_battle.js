// A battle in one shape for the views, live (the analysis' state) or finished (its review data).
import { clockLength } from "./dash_base.js";

// a battle in one shape for the views, live or finished:
// {t0, tEnd, clock, counts:[[t,l,r]], dead:[8 x [[s,e]]], ready:[8 x [[s,e]]], uses:[[t,slot]], mySlot,
//  deaths, kills:[[t,x,y]], specials:[t]}  (`clock`: the length of the battle's clock in seconds)
export function liveBattle(s) {
  const tl = s.timeline || [];
  const dead = [...Array(8)].map(() => []), ready = [...Array(8)].map(() => []);
  const since = Array(8).fill(null), rsince = Array(8).fill(null);
  for (const p of tl) {
    const bits = p[3] | 0;
    for (let k = 0; k < 8; k++) {
      const a = ((bits >> k) & 1) === 1;
      if (!a && since[k] == null) since[k] = p[0];
      if (a && since[k] != null) { dead[k].push([since[k], p[0]]); since[k] = null; }
      // bits 8-15: the special is ready (the icon glows)
      const r = ((bits >> (8 + k)) & 1) === 1;
      if (r && rsince[k] == null) rsince[k] = p[0];
      if (!r && rsince[k] != null) { ready[k].push([rsince[k], p[0]]); rsince[k] = null; }
    }
  }
  const tEnd = tl.length ? tl[tl.length - 1][0] : (s.t_start || 0);
  for (let k = 0; k < 8; k++) {
    if (since[k] != null) dead[k].push([since[k], tEnd]);
    if (rsince[k] != null) ready[k].push([rsince[k], tEnd]);
  }
  return {
    t0: s.t_start != null ? s.t_start : (tl.length ? tl[0][0] : 0), tEnd, clock: clockLength(s.battle),
    counts: tl.map(p => [p[0], p[1], p[2]]), dead, ready, uses: s.sp_uses || [], mySlot: s.my_slot,
    deaths: s.deaths || [], kills: s.kills || [],
    specials: (s.events || []).filter(e => e.kind === "special_used" && (s.t_start == null || e.t >= s.t_start - 1)).map(e => e.t),
    // (times nothing was read: the page was loaded again during the battle)
    gaps: (s.events || []).filter(e => e.kind === "gap").map(e => [parseFloat(e.detail), e.t]).filter(g => isFinite(g[0]) && g[1] > g[0]),
  };
}
export function reviewBattle(d) {
  return { t0: d.t_start, tEnd: d.t_end, clock: clockLength(d.view), counts: d.counts || [], dead: d.dead || [], ready: d.sp_ready || [], uses: d.sp_uses || [],
           mySlot: d.my_slot, deaths: d.deaths || [], kills: d.kills || [], specials: d.specials || [], gaps: d.gaps || [] };
}
export function aliveAt(f, k, t) { return !(f.dead[k] || []).some(([a, b]) => t >= a && t < b); }

/// Whether the battle on show is over (its result read, or closed) or there is none: the live
/// page shows the analysis and the advice then only.
export function battleOver(s) {
  const b = s && s.battle;
  return !b || !!b.finalized || !!b.result;
}
