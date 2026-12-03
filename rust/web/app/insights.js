// The win/loss analysis page. The player chooses their own stat.ink export; it is read in this
// browser (`insights_worker.js`, the analysis core in WebAssembly) and explained against what the
// site ships of everyone's battles (models and averages per band of X power: no single battle).
// Nothing is uploaded; the analysis is kept in the browser's storage for the next visit. Served
// by the local `s3 app`, the page can also show the analysis that `s3 stats insights` made.
// Impacts in the data are on the log-odds of the player's team winning; the page shows them as
// how far they would move an even battle (50 % -> 50 + x %).
import { t, currentLang } from "./i18n.js";
import { startPage, dateOnly } from "./shell.js";
import { $, esc } from "./dom.js";
import { appUrl, dataUrl, host } from "./env.js";
import { iconUrl } from "./tags.js";
import * as store from "./store.js";

const sig = x => 1 / (1 + Math.exp(-x));
/** win-chance change of an even battle, in points ("+12%") */
const pts = x => {
  const v = (sig(x) - 0.5) * 100;
  const r = Math.round(v);
  return r === 0 ? "±0%" : (r > 0 ? "+" : "−") + Math.abs(r) + "%";
};
const cls = x => ((sig(x) - 0.5) * 100 >= 0.5 ? "up" : (sig(x) - 0.5) * 100 <= -0.5 ? "down" : "dim");
const pct = (x, d = 1) => (x * 100).toFixed(d) + "%";
const num = (x, d = 2) => (x == null || Number.isNaN(x) ? "-" : Number(x).toFixed(d));
const STATS = ["kill", "death", "special", "inked", "assist"];

let D = null;
const nm = (kind, key) => {
  const n = D?.names?.[kind]?.[key];
  return n ? (currentLang() === "ja" ? n.ja : n.en) : key;
};
// an ability's icon before its name, on a site that has the icons (the name alone tells it on one
// that does not: the site's list of files says which, so no missing picture is asked for)
const abIcon = key => {
  const url = iconUrl(D?.names?.ability?.[key]?.icon);
  return url ? `<img class="ab" src="${esc(url)}" alt="">` : "";
};

/** a bar from -range..+range centred at 0 */
function bar(x, range) {
  const v = Math.max(-1, Math.min(1, x / range));
  const left = v < 0 ? 50 + v * 50 : 50, width = Math.abs(v) * 50;
  const col = v >= 0 ? "var(--ok)" : "var(--bad)";
  return `<div class="bar"><i style="left:${left}%;width:${width}%;background:${col}"></i><span class="mid"></span></div>`;
}

function rateCell(r) {
  return `${pct(r.rate)} <span class="typ">±${(r.ci95 * 100).toFixed(1)}</span>`;
}

// ---------------------------------------------------------------------------- summary
function summary() {
  const P = D.population, M = D.mine;
  $("src").textContent = t("ins.source", {
    mine: M.decided, rate: pct(M.result.rate), pop: P.battles.toLocaleString(),
    lo: Math.round(P.band[0]), hi: Math.round(P.band[1]), since: (P.since || "").slice(0, 10),
  });
  const modes = Object.values(P.modes);
  const wsum = modes.reduce((s, m) => s + m.battles, 0) || 1;
  const acc = modes.reduce((s, m) => s + m.team.accuracy * m.battles, 0) / wsum;
  const pre = modes.reduce((s, m) => s + m.prebattle.accuracy * m.battles, 0) / wsum;
  const lines = [];
  lines.push(t("ins.sum.decided", { acc: pct(acc, 0) }));
  lines.push(t("ins.sum.prebattle", { acc: pct(pre, 0) }));
  const you = Object.values(M.impact_parts).reduce((a, b) => a + b, 0);
  lines.push(t("ins.sum.you", { pt: pts(you) }));
  for (const w of M.weapons.slice(0, 3)) {
    const pm = w.per_min, tp = w.typical_per_min;
    lines.push(t("ins.sum.weapon", {
      weapon: nm("weapon", w.weapon), n: w.result.n, rate: pct(w.result.rate, 0),
      k: num(pm.kill), kt: num(tp.kill), d: num(pm.death), dt: num(tp.death), sp: num(pm.special), spt: num(tp.special), pt: pts(w.impact),
    }));
  }
  const odd = trendDifferences();
  lines.push(odd.length ? t("ins.sum.trends_some", { list: odd.join(t("ui.list.sep")) }) : t("ins.sum.trends_none"));
  $("points").innerHTML = lines.map(l => `<li>${esc(l)}</li>`).join("");
}

/** tendency groups whose win rate differs from the overall one by more than its uncertainty */
function trendDifferences() {
  const all = D.mine.result.rate, out = [];
  for (const g of ["in_session", "losses_before", "hour"]) {
    for (const row of D.mine.tendencies[g] || []) {
      const r = row.result;
      if (r.n >= 40 && Math.abs(r.rate - all) > r.ci95) out.push(`${groupLabel(g, row.key)} ${pct(r.rate, 0)}`);
    }
  }
  return out;
}

function groupLabel(g, key) {
  switch (g) {
    // buckets "01", "02-03", ..., "26+"
    case "in_session": return t("ins.t.nth", { n: key.replace(/(^|-)0+(\d)/g, "$1$2").replace("-", currentLang() === "ja" ? "〜" : "–") });
    case "losses_before": return t("ins.t.after_losses", { n: key === "4" ? "4+" : key });
    case "hour": return t("ins.t.hours", { h: key, h2: String(Number(key) + 2).padStart(2, "0") });
    case "by_rule": return nm("rule", key);
    case "by_stage": return nm("stage", key);
    case "by_lobby": return nm("lobby", key);
    case "gear_mains": return key.split("/").map(a => nm("ability", a)).join(" / ");
    default: return key;
  }
}

// ---------------------------------------------------------------------------- battles
let shown = 0;
const fmtTime = s => {
  const d = new Date(s * 1000);
  return d.toLocaleString(currentLang() === "ja" ? "ja-JP" : "en-GB", { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" });
};
const who = p => (p.me ? t("ins.b.you") : p.team === "ours" ? t("ins.b.mate") : t("ins.b.foe"));
const mainPart = p => {
  const [k, v] = Object.entries(p.parts).sort((a, b) => Math.abs(b[1]) - Math.abs(a[1]))[0];
  return t("ins.b.part." + k);
};

function battleCard(b) {
  const me = b.players.find(p => p.me);
  const s = me.stats;
  const top = b.players.map((p, i) => ({ p, i })).sort((a, c) => Math.abs(c.p.impact) - Math.abs(a.p.impact)).slice(0, 3);
  const chips = top.map(({ p }) => `<span class="chip${p.me ? " me" : ""}">${esc(who(p))} ${esc(nm("weapon", p.weapon))} <span>${esc(mainPart(p))}</span> <b class="${cls(p.impact)}">${pts(p.impact)}</b></span>`).join("");
  const mine = top.some(x => x.p.me) ? "" : `<span class="chip me">${esc(t("ins.b.you"))} <span>${esc(mainPart(me))}</span> <b class="${cls(me.impact)}">${pts(me.impact)}</b></span>`;
  const rows = b.players.map(p => `<tr class="${p.team}"><td>${esc(who(p))}</td><td>${esc(nm("weapon", p.weapon))}</td>` +
    STATS.map(k => `<td class="num">${p.stats[k] ?? "-"}<span class="typ">${num(p.typical[k], k === "inked" ? 0 : 1)}</span></td>`).join("") +
    `<td class="num ${cls(p.impact)}">${pts(p.impact)}</td><td>${bar(p.impact, 2)}</td></tr>`).join("");
  return `<div class="battle ${b.result === "win" ? "win" : "lose"}">
    <div class="head"><span>${esc(fmtTime(b.start))}</span><span>${esc(nm("lobby", b.lobby))}</span><span>${esc(nm("rule", b.rule))}</span><span>${esc(nm("stage", b.stage))}</span>
      <span class="res ${b.result === "win" ? "up" : "down"}">${esc(t(b.result === "win" ? "ins.b.win" : "ins.b.lose"))}</span>
      <span>${esc(nm("weapon", me.weapon))} ${esc(t("ins.b.kds", { k: s.kill ?? "-", d: s.death ?? "-", sp: s.special ?? "-" }))}</span>${b.x_power ? `<span class="dim">${esc(t("ins.b.xp", { x: b.x_power.toFixed(1) }))}</span>` : ""}</div>
    <div class="line"><span class="dim">${esc(t("ins.b.decided"))}</span>${chips}${mine}</div>
    <details><summary>${esc(t("ins.b.all"))}</summary><div class="scroll"><table>
      <tr><th></th><th>${esc(t("ins.col.weapon"))}</th>${STATS.map(k => `<th class="num">${esc(t("ins.col." + k))}</th>`).join("")}<th class="num">${esc(t("ins.col.impact"))}</th><th></th></tr>${rows}
    </table><p class="note">${esc(t("ins.b.typical_note"))}</p></div></details>
  </div>`;
}

function moreBattles() {
  const next = D.battles.slice(shown, shown + 30);
  $("blist").insertAdjacentHTML("beforeend", next.map(battleCard).join(""));
  shown += next.length;
  $("bmore").hidden = shown >= D.battles.length;
}

// ---------------------------------------------------------------------------- weapons
function weapons() {
  const head = `<tr><th>${esc(t("ins.col.weapon"))}</th><th class="num">${esc(t("ins.col.n"))}</th><th class="num">${esc(t("ins.col.rate"))}</th>` +
    STATS.map(k => `<th class="num">${esc(t("ins.col." + k))}</th>`).join("") + `<th class="num">${esc(t("ins.col.impact"))}</th><th></th></tr>`;
  const better = (k, mine, typ) => {
    if (Math.abs(mine - typ) < 0.03 * Math.max(1, typ)) return "dim";
    const good = k === "death" ? mine < typ : mine > typ;
    return good ? "up" : "down";
  };
  const rows = D.mine.weapons.map(w => `<tr><td>${esc(nm("weapon", w.weapon))}</td><td class="num">${w.result.n}</td><td class="num">${rateCell(w.result)}</td>` +
    STATS.map(k => `<td class="num"><span class="${better(k, w.per_min[k], w.typical_per_min[k])}">${num(w.per_min[k], k === "inked" ? 0 : 2)}</span><span class="typ">${num(w.typical_per_min[k], k === "inked" ? 0 : 2)}</span></td>`).join("") +
    `<td class="num ${cls(w.impact)}">${pts(w.impact)}</td><td>${bar(w.impact, 1)}</td></tr>`).join("");
  $("wtable").innerHTML = `<table>${head}${rows}</table>`;
}

// ---------------------------------------------------------------------------- gear
function gear() {
  const parts = [];
  for (const g of D.gear) {
    const rows = [...g.abilities].sort((a, b) => (b.impact_with - b.impact_without) - (a.impact_with - a.impact_without));
    const body = rows.map(r => {
      const d = r.impact_with - r.impact_without;
      const significant = Math.abs(d) > r.impact_with_ci95 + r.impact_without_ci95;
      return `<tr><td>${abIcon(r.ability)}${esc(nm("ability", r.ability))}</td><td class="num">${pct(r.share, 0)}</td>` +
        `<td class="num">${pct(r.with.rate, 1)} <span class="typ">${pct(r.without.rate, 1)}</span></td>` +
        `<td class="num ${significant ? "sig " + cls(d) : "dim"}">${pts(r.impact_with)} <span class="typ">${pts(r.impact_without)}</span></td></tr>`;
    }).join("");
    parts.push(`<h3 class="subh">${esc(nm("weapon", g.weapon))} <span class="dim">${esc(t("ins.g.players", { n: g.players.toLocaleString() }))}</span></h3>
      <div class="scroll"><table><tr><th>${esc(t("ins.g.col.ability"))}</th><th class="num">${esc(t("ins.g.col.share"))}</th><th class="num">${esc(t("ins.g.col.win"))}</th><th class="num">${esc(t("ins.g.col.impact"))}</th></tr>${body}</table></div>`);
  }
  const mine = (D.mine.tendencies.gear_mains || []).filter(r => r.result.n >= 10).sort((a, b) => b.result.n - a.result.n);
  parts.push(`<h3 class="subh">${esc(t("ins.g.yours"))}</h3><div class="scroll"><table><tr><th>${esc(t("ins.g.col.mains"))}</th><th class="num">${esc(t("ins.col.n"))}</th><th class="num">${esc(t("ins.col.rate"))}</th></tr>` +
    mine.map(r => `<tr><td>${r.key.split("/").map(a => abIcon(a)).join("")}${esc(groupLabel("gear_mains", r.key))}</td><td class="num">${r.result.n}</td><td class="num">${rateCell(r.result)}</td></tr>`).join("") + "</table></div>");
  $("gearbox").innerHTML = parts.join("");
}

// ---------------------------------------------------------------------------- tendencies
function trends() {
  const all = D.mine.result.rate;
  $("tnote").textContent = t("ins.t.note", { rate: pct(all) });
  const groups = ["in_session", "losses_before", "hour", "by_rule", "by_lobby", "by_stage"];
  $("tbox").innerHTML = groups.map(g => {
    // (private battles are not matches)
    let rows = (D.mine.tendencies[g] || []).filter(r => !(g === "by_lobby" && r.key === "private"));
    if (g === "by_stage" || g === "by_lobby") rows.sort((a, b) => b.result.n - a.result.n);
    const body = rows.filter(r => r.result.n >= 5).map(r => {
      const d = r.result.rate - all, off = r.result.n >= 40 && Math.abs(d) > r.result.ci95;
      return `<tr><td>${esc(groupLabel(g, r.key))}</td><td class="num">${r.result.n}</td><td class="num ${off ? (d > 0 ? "up sig" : "down sig") : ""}">${rateCell(r.result)}</td><td>${bar(d, 0.15)}</td></tr>`;
    }).join("");
    // (nothing to list: an analysis kept from before the group existed, or too few battles)
    if (!body) return "";
    return `<div><h3 class="subh">${esc(t("ins.t." + g))}</h3><div class="scroll"><table><tr><th></th><th class="num">${esc(t("ins.col.n"))}</th><th class="num">${esc(t("ins.col.rate"))}</th><th></th></tr>${body}</table></div></div>`;
  }).join("");
}

// ---------------------------------------------------------------------------- the model
function model() {
  const out = [];
  for (const [mode, m] of Object.entries(D.population.modes)) {
    const dPt = pts(-m.team.coef.death), iPt = pts(100 * m.team.coef.inked);
    out.push(`<h3 class="subh">${esc(nm("rule", mode))} <span class="dim">${esc(t("ins.m.battles", { n: m.battles.toLocaleString() }))}</span></h3>
      <ul class="points">
        <li>${esc(t("ins.m.after", { acc: pct(m.team.accuracy, 0), d: dPt, i: iPt }))}</li>
        <li>${esc(t("ins.m.before", { acc: pct(m.prebattle.accuracy, 0) }))}</li>
      </ul>`);
  }
  $("mbox").innerHTML = out.join("");
}

// ---------------------------------------------------------------------------- the analysis
const KEY = "insights";

// The links to the analysis' parts stay in sight under the top bar (in a window wide enough): a
// part jumped to comes to rest below both (`--below-bar`: these links' height, ui.css).
function belowBar() {
  const nav = $("inav");
  const stuck = !nav.hidden && getComputedStyle(nav).position === "sticky";
  document.documentElement.style.setProperty("--below-bar", (stuck ? Math.ceil(nav.getBoundingClientRect().height) : 0) + "px");
}

function show(doc) {
  D = doc;
  for (const s of document.querySelectorAll("section.result")) s.hidden = !doc;
  $("src").hidden = !doc;
  $("credit").hidden = !doc;
  $("inav").hidden = !doc;
  $("own_how").hidden = !!doc;
  belowBar();
  if (!doc) return;
  shown = 0;
  $("blist").innerHTML = "";
  summary();
  moreBattles();
  weapons();
  gear();
  trends();
  model();
}

function setupMsg(text, bad) {
  const el = $("own_msg");
  el.textContent = text || "";
  el.classList.toggle("bad", !!bad);
}
// how far the analysis is (null: not running)
function progress(part) {
  const el = $("own_prog");
  el.hidden = part == null;
  if (part == null) return;
  el.setAttribute("aria-valuenow", Math.round(part * 100));
  el.firstElementChild.style.setProperty("--part", part.toFixed(2));
}
const STEP = { read: 0.15, model: 0.5, explain: 0.8 };

// what is on show: { name, made, battles } of the stored analysis, "host" for the local s3 app's
function setupState(cur) {
  $("own_now").textContent = cur === "host" ? t("ins.setup.from_host") : cur ? t("ins.setup.current", { name: cur.name, n: cur.battles, date: dateOnly(cur.made) }) : "";
  $("pick").textContent = t(cur && cur !== "host" ? "ins.setup.again" : "ins.setup.pick");
  $("clear").hidden = !cur || cur === "host";
}

let worker = null;
function analyse(file) {
  if (worker) worker.terminate();
  worker = new Worker(appUrl("insights_worker.js"), { type: "module" });
  $("pick").disabled = true;
  setupMsg(t("ins.run.read"));
  progress(0.05);
  const done = () => { worker.terminate(); worker = null; $("pick").disabled = false; progress(null); };
  worker.onerror = () => { done(); setupMsg(t("ins.err.failed", { err: "worker" }), true); };
  worker.onmessage = async (e) => {
    const m = e.data;
    if (m.type === "progress") {
      setupMsg(t("ins.run." + m.step));
      progress(STEP[m.step] || 0.5);
    } else if (m.type === "failed") {
      done();
      setupMsg(["not_export", "no_model", "no_ranked"].includes(m.code) ? t("ins.err." + m.code) : t("ins.err.failed", { err: m.detail }), true);
    } else if (m.type === "done") {
      done();
      const cur = { name: file.name, made: Date.now(), battles: m.summary.battles };
      try {
        await store.put("kv", { ...cur, file: await store.gzip(m.json) }, KEY);
        store.persist();
        setupMsg("");
      } catch (err) {
        // shown all the same; it is gone when the page is closed
        setupMsg(t("ins.err.not_kept"), true);
      }
      setupState(cur);
      show(JSON.parse(m.json));
      $("summary").scrollIntoView({ block: "start" });
    }
  };
  worker.postMessage({ type: "run", file });
}

async function main() {
  await startPage({ title: "ins.title", onTextSize: belowBar });
  window.addEventListener("resize", belowBar);
  // an icon that does not load: the name alone
  document.addEventListener("error", ev => { if (ev.target instanceof HTMLImageElement && ev.target.classList.contains("ab")) ev.target.remove(); }, true);
  $("bmore").addEventListener("click", moreBattles);
  $("pick").addEventListener("click", () => $("file").click());
  $("file").addEventListener("change", () => {
    const f = $("file").files[0];
    $("file").value = "";
    if (f) analyse(f);
  });
  $("clear").addEventListener("click", async () => {
    if (!confirm(t("ins.setup.clear_confirm"))) return;
    try { await store.del("kv", KEY); } catch (e) { /* nothing was kept */ }
    setupState(null);
    setupMsg("");
    show(null);
  });
  show(null);
  setupState(null);
  // the analysis kept from the last visit
  try {
    const kept = await store.get("kv", KEY);
    if (kept && kept.file) {
      setupState(kept);
      show(JSON.parse(new TextDecoder().decode(await store.gunzip(kept.file))));
      return;
    }
  } catch (e) { /* no storage here (a private window): the analysis is made again each visit */ }
  // the local s3 app's own analysis (`s3 stats insights`), when it serves the site
  const h = await host();
  if (h && h.insights) {
    try {
      const r = await fetch(dataUrl("statink/insights.json"), { cache: "no-cache" });
      if (r.ok) {
        setupState("host");
        show(await r.json());
      }
    } catch (e) { /* none made yet */ }
  }
}
main();
