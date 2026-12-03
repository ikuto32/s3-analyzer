// The battle life by life: each played from its start to its death, the life the playhead is in.
// Each life's row carries the splat that ended it (the splatter, the players alive, the count, the
// special gauge) and one list of what the review says about both: the review's splat log.
import { adviceRow, clockAt, clockLength, causeCell } from "./dashboard.js";
import { deathCells } from "./dash_deaths.js";
import { killerGear, killerBuild } from "./dash_gear.js";
import { t } from "./i18n.js";
import { $, esc } from "./dom.js";
import { S } from "./review_state.js";
import { head, seek_ } from "./review_player.js";

const COLS = 10;

// ------------------------------------------------------------------ life by life
// One life (the battle's start or a respawn to a death or the end) played from its start (a moment
// before) and stopped a moment after its death; the life the playhead is in is marked.
// (`lifePlay`: the life being played to its death, { from, stop } in the playhead's seconds)
let lifeShown = -1;
export function drawLives(d) {
  const lives = d.lives || [];
  const deaths = d.deaths || [];
  const t0 = d.t_start || 0, len = clockLength(d.view);
  const pct = (x) => Math.round((x || 0) * 100);
  const splat = (death) => {
    const { al, cnt, sp } = deathCells(death);
    return `<td class="l">${causeCell(death)}${killerGear(death, d.gear)}</td><td class="c-alive">${al}</td><td class="c-count">${cnt}</td><td>${sp}</td>`;
  };
  const rows = lives.map((l, k) => {
    const death = l.death != null ? deaths[l.death] : null;
    const end = death ? splat(death) : `<td class="l"><span class="meta">${esc(t("ui.lives.to_end"))}</span></td><td class="c-alive">-</td><td class="c-count">-</td><td>-</td>`;
    // (the life's start and end in the playhead's seconds, for the checks)
    const html = `<tr data-life="${k}" data-from="${l.start}" data-to="${l.end}"${l.death != null ? ` data-death="${l.death}"` : ""}><td><button type="button" class="seek" data-life="${k}" title="${esc(t("ui.lives.play", { n: k + 1 }))}" aria-label="${esc(t("ui.lives.play", { n: k + 1 }))}">▶</button>${k + 1}</td>` +
      `<td>${clockAt(l.start - t0, len)}→${clockAt(l.end - t0, len)}</td><td>${esc(t("ui.secs", { n: Math.round(l.end - l.start) }))}</td><td>${l.kills}</td><td>${l.specials}</td>` +
      `<td class="c-lnum">${esc(t("ui.lives.numbers", { a: pct(l.ahead), b: pct(l.behind) }))}</td>${end}</tr>` +
      (death ? killerBuild(death, d.gear, COLS) : "") + adviceRow(l.advice, COLS);
    return { t: l.start, html };
  });
  // (a splat no life ends: read before the respawn of the one before it; still listed, at its time)
  const ended = new Set(lives.map((l) => l.death).filter((i) => i != null));
  deaths.forEach((death, i) => {
    if (ended.has(i)) return;
    const html = `<tr data-death="${i}"><td></td><td>${clockAt(death.t - t0, len)}</td><td>-</td><td>-</td><td>-</td><td class="c-lnum">-</td>${splat(death)}</tr>` +
      killerBuild(death, d.gear, COLS) + adviceRow(death.advice, COLS);
    rows.push({ t: death.t, html });
  });
  rows.sort((a, b) => a.t - b.t);
  $("lives").innerHTML = rows.map((r) => r.html).join("") || `<tr><td colspan="${COLS}" class="l meta">${esc(t(deaths.length ? "ui.lives.none" : "ui.deaths.none"))}</td></tr>`;
  lifeShown = -1;
  markLife();
}
// the life the playhead is in (the last one started before it)
function lifeAt(time) {
  const lives = (S.cur && S.cur.lives) || [];
  let k = -1;
  for (let i = 0; i < lives.length; i++) if (lives[i].start - 0.6 <= time) k = i;
  return k;
}
export function markLife() {
  const lives = (S.cur && S.cur.lives) || [];
  const k = lifeAt(head.time());
  if (k === lifeShown) return;
  lifeShown = k;
  for (const tr of $("lives").querySelectorAll("tr[data-life]")) tr.classList.toggle("sel", +tr.dataset.life === k);
  $("lives_now").textContent = k >= 0 ? t("ui.lives.now", { n: k + 1, of: lives.length }) : "";
  $("life_prev").disabled = k <= 0;
  $("life_next").disabled = k >= lives.length - 1;
}
export function playLife(k) {
  const lives = (S.cur && S.cur.lives) || [];
  const l = lives[k];
  if (!l) return;
  const from = Math.max(0, l.start - 0.5);
  seek_(from, true);
  // (stopped a moment after the death: its banner names the splatter; before the next life starts,
  // when a respawn came that soon)
  const next = lives[k + 1];
  const stop = next ? Math.max(l.end, Math.min(l.end + 1.5, next.start - 0.7)) : l.end + 1.5;
  S.lifePlay = l.death != null ? { from, stop } : null;
  lifeShown = -1;
  markLife();
}
export function stepLife(dir) {
  const lives = (S.cur && S.cur.lives) || [];
  if (!lives.length) return;
  const k = lifeAt(head.time());
  playLife(Math.max(0, Math.min(lives.length - 1, (k < 0 ? 0 : k + dir))));
}
