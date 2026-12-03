// Every player of the battle: one table per team, during the battle and with the result screen.
import { t } from "./i18n.js";
import { iconsShown, iconUrl } from "./tags.js";
import { $, esc, setHtml, setText, setClass } from "./dom.js";

// ------------------------------------------------------------------ players
// Everyone of the battle by their icon at the top, left to right, one table per team. During the
// battle: the splats and the specials their icon showed (the player's own: the splat label and the
// gauge), the player's kills (the kill feed), each team's kills (the other team's splats) and, per
// opponent, how often the player splatted them and they the player (the kill feed, the death
// screens). After it: their row of the result screen.
const NA = `<td class="na">–</td>`;
const kills = (k, a) => k == null ? "–" : a ? `${k}<span class="sub">(${a})</span>` : String(k);
// The columns, the same in both teams' tables and in the order of the game's result screen: kills,
// deaths, specials. Once the result is in, each has the number counted during the battle and the
// result screen's side by side (while the battle is on, the counted ones only). `vs`: how often the
// player splatted each opponent and they the player (the game's own words 「たおした」「やられた」),
// at the end of the opponents' table; the player's own table keeps those two places empty, so the
// two tables' columns line up when one stands under the other.
const PL_W = { who: 9, now: 4, res: 3.8, vs: 4.6 };
function plTeam(pv, team, board, result, vs) {
  const ps = pv.players.filter(p => p.team === team);
  const T = id => esc(t(id));
  const theirs = team === 1;
  const res = (v) => `<td class="r${v == null || v === "–" ? " na" : ""}">${v == null ? "–" : v}</td>`;
  const empty = `<td class="v e" aria-hidden="true"></td><td class="v e" aria-hidden="true"></td>`;
  const rows = ps.map(p => {
    const r = board ? p.result : null;
    // (the icon now, while the battle is on: alive, its special ready, splatted)
    const cls = (team ? "t" : "") + (p.state === "splatted" ? " dead" : p.state === "ready" ? " sp" : "") + (p.me ? " me" : "");
    const st = p.state ? ` role="img" aria-label="${esc(t(`ui.players.state.${p.state}`))}" title="${esc(t(`ui.players.state.${p.state}`))}"` : ` aria-hidden="true"`;
    const url = p.weapon && iconsShown() ? iconUrl(p.weapon.icon) : null;
    const name = p.weapon ? `${url ? `<img class="w" src="${url}" alt="">` : ""}<span class="wn">${esc(p.weapon.name)}</span>` : `<span class="wn unk">${esc(t("ui.gear.no_weapon"))}</span>`;
    const me = p.me ? `<span class="tag">${esc(t("ui.flow.me"))}</span>` : "";
    // (during the battle the kills are known for the player only)
    const k = !theirs && p.kills != null ? `<td>${p.kills}</td>` : NA;
    const cells = result
      ? k + res(r && r.kill_or_assist != null ? kills(r.kill_or_assist, r.assist) : null) + `<td>${p.deaths}</td>` + res(r ? r.death : null) + `<td>${p.specials}</td>` + res(r ? r.special : null)
      : k + `<td>${p.deaths}</td><td>${p.specials}</td>`;
    const v = !vs ? "" : theirs ? `<td class="v">${p.splatted_by_me || 0}</td><td class="v">${p.splatted_me || 0}</td>` : empty;
    return `<tr${p.me ? ` class="me"` : ""}><th scope="row" class="l who"><span class="nm"><span class="squids"><i class="${cls}"${st}></i></span>${name}${me}</span></th>${cells}${v}</tr>`;
  });
  // the team's numbers: during the battle its kills are the other team's splats
  const sum = (f) => ps.reduce((n, p) => n + (f(p) || 0), 0);
  const all = board && ps.every(p => p.result && p.result.kill_or_assist != null);
  const tk = `<td>${pv.kills[team]}</td>`;
  const totals = result
    ? tk + res(all ? kills(sum(p => p.result.kill_or_assist), sum(p => p.result.assist)) : null) + `<td>${sum(p => p.deaths)}</td>` + res(all ? sum(p => p.result.death) : null) + `<td>${sum(p => p.specials)}</td>` + res(all ? sum(p => p.result.special) : null)
    : tk + `<td>${sum(p => p.deaths)}</td><td>${sum(p => p.specials)}</td>`;
  const tv = !vs ? "" : theirs ? `<td class="v">${sum(p => p.splatted_by_me)}</td><td class="v">${sum(p => p.splatted_me)}</td>` : empty;
  const total = `<tr><th scope="row" class="l">${T("ui.players.total")}</th>${totals}${tv}</tr>`;
  // the column names: by number (kills, deaths, specials) with 試合中 / 結果 under each once the
  // result is in; 試合中 over all three while the battle is on
  const NUMS = [["ui.session.col.kills", "ui.players.col.kills.hint"], ["ui.session.col.deaths", null], ["ui.session.col.sp", null]];
  const vsHead = !vs ? ["", ""] : theirs
    ? [`<th scope="colgroup" colspan="2" class="v" title="${T("ui.players.vs.hint")}">${T("ui.players.vs")}</th>`,
       `<th scope="col" class="v w" title="${T("ui.players.col.splatted.hint")}">${T("ui.players.col.splatted")}</th><th scope="col" class="v w" title="${T("ui.players.col.by.hint")}">${T("ui.players.col.by")}</th>`]
    : [`<td class="v e" colspan="2" aria-hidden="true"></td>`, `<td class="v e" aria-hidden="true"></td><td class="v e" aria-hidden="true"></td>`];
  const grp = result
    ? NUMS.map(([id, hint]) => `<th scope="colgroup" colspan="2" class="pair"${hint ? ` title="${T(hint)}"` : ""}>${T(id)}</th>`).join("")
    : `<th scope="colgroup" colspan="3" title="${T("ui.players.during.hint")}">${T("ui.players.during")}</th>`;
  const sub = result
    ? NUMS.map(() => `<th scope="col" class="w" title="${T("ui.players.during.hint")}">${T("ui.players.col.now")}</th><th scope="col" class="r w" title="${T("ui.players.result.hint")}">${T("ui.players.col.res")}</th>`).join("")
    : NUMS.map(([id, hint]) => `<th scope="col"${hint ? ` title="${T(hint)}"` : ""}>${T(id)}</th>`).join("");
  // (fixed column widths in the text's own size: the two tables line up, whatever the names)
  const cols = `<col class="c-who">` + (result ? `<col class="c-now"><col class="c-res">`.repeat(3) : `<col class="c-now">`.repeat(3)) + (vs ? `<col class="c-vs"><col class="c-vs">` : "");
  const minW = PL_W.who + (result ? 3 * (PL_W.now + PL_W.res) : 3 * PL_W.now) + (vs ? 2 * PL_W.vs : 0);
  // (in a scroll box of its own: a window too narrow for the table scrolls it, not the page)
  return `<div class="pl-wrap"><table class="pl-team ${team ? "theirs" : "ours"}${result ? " res" : ""}" style="min-width:${minW.toFixed(1)}em"><colgroup>${cols}</colgroup><thead>` +
    `<tr class="grp"><th scope="col" class="l team">${T(team ? "ui.theirs" : "ui.ours")}</th>${grp}${vsHead[0]}</tr>` +
    `<tr><th scope="col" class="l w">${T("ui.players.col.player")}</th>${sub}${vsHead[1]}</tr>` +
    `</thead><tbody>${rows.join("")}</tbody><tfoot>${total}</tfoot></table></div>`;
}
export function drawPlayers(pv, opts = {}) {
  const body = $("pl_body"), note = $("pl_note");
  if (!body) return;
  let cls = "pl-body", html, msg = "";
  if (!pv || !(pv.players || []).length) {
    html = `<div class="meta">${esc(t(opts.review ? "ui.players.none" : "ui.players.waiting"))}</div>`;
  } else {
    const board = pv.finished && pv.scoreboard;
    // (while the battle is on there is no result yet: its columns wait)
    if (!pv.finished) cls += " live";
    msg = !pv.finished ? t("ui.players.live") : board ? "" : t("ui.players.no_result");
    // (the stream layout can leave out the result's columns and the opponents' たおした / やられた)
    const panel = body.closest(".panel");
    const vs = !(panel && panel.classList.contains("no-vs"));
    const result = pv.finished && !(panel && panel.classList.contains("no-result"));
    html = plTeam(pv, 0, board, result, vs) + plTeam(pv, 1, board, result, vs);
  }
  setClass(body, cls);
  setText(note, msg);
  setHtml(body, html);
}
