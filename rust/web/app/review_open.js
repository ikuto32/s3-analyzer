// A review opened: loaded (a battle read when it is shown), its battles, the battle on show, a
// live session's battle with the live page's recording.
import { canSend } from "./review_statink.js";
import { liveRecording } from "./recorder.js";
import { drawSession, applyColors, clockLength } from "./dashboard.js";
import { t, currentLang } from "./i18n.js";
import { query as q, dateTime as dateTimeOf } from "./shell.js";
import { $ } from "./dom.js";
import * as store from "./store.js";
import { S } from "./review_state.js";
import { running, ask, fileFor, coreVersion } from "./review_reading.js";
import { hostApi, stopHost, hostRead } from "./review_host.js";
import { detachVideo, showVideo, setTitle, attachUrl, noVideo, attachFile, seek_, head, video } from "./review_player.js";
import { stem, showLibrary, recAction } from "./review_library.js";
import { drawBattle, resetMoment, drawTransport } from "./review_charts.js";

export function sessionNote() {
  if (!S.src) return;
  const parts = [];
  if (S.src.kind === "rec") {
    const r = S.src.record || {};
    if (r.analysed) parts.push(t("rv.note.new", { at: dateTimeOf(r.analysed) }));
    const j = running.get(S.src.id);
    if (j && j.phase === "positions") parts.push(j.waiting ? t("rv.state.positions_wait") : t("rv.note.positions", { done: j.done || 0, of: j.of || "?" }));
    else if (r.positions && r.positions.state === "no_gpu") parts.push(t("rv.state.no_gpu"));
  } else if (S.src.kind === "host") {
    parts.push(S.rec.analysis === "old" ? t("rv.note.old") : S.rec.meta && S.rec.meta.analysed ? t("rv.note.new", { at: S.rec.meta.analysed }) : "");
  }
  if (S.src.kind === "session" && S.liveRec && S.cur && S.liveRec.meta.index === S.cur.view.index) parts.push(t("rv.note.live_rec"));
  if (S.rec && !(S.rec.battles || []).length) parts.push(t("rv.no_battles"));
  $("rec_note").textContent = parts.filter(Boolean).join(" ・ ");
}

// The review of `s`: `{ review, token }`, the review being `{ battles, history, has_eval, ... }`. A
// recording's or a live session's battles come from the job worker as text, each read when it is
// shown (`full`); `old`: the review on show, asked for again: its battles that did not change stay
// as they are (`token`: what the worker sent last, `reviewToken`).
let reviewToken = null;
async function loadReview(s, old) {
  if (s.kind === "rec" || s.kind === "session") {
    const since = old ? reviewToken : null;
    const a = await ask(s.kind === "rec" ? { type: "review", id: s.id, lang: currentLang(), parts: true, since } : { type: "session", key: s.id, lang: currentLang(), parts: true, since });
    if (a.error) throw new Error(a.error === "none" ? t("rv.gone") : a.error === "worker" ? t("rv.worker_failed") : a.error);
    if (s.kind === "session") s.started = a.started;
    return { review: reviewOf(a, old), token: a.token };
  }
  const r = await fetch(hostApi(`recordings/${s.id}/review?lang=${currentLang()}`), { cache: "no-store" });
  if (!r.ok) throw new Error(await r.text());
  const review = await r.json();
  review.raw = (review.battles || []).map(() => null);
  return { review, token: null };
}
// the review from the worker's parts: `raw[i]` is battle i's text until it is read (null after)
function reviewOf(a, old) {
  const r = JSON.parse(a.head);
  r.raw = [];
  r.battles = (r.battles || []).map((stub, i) => {
    const text = a.battles ? a.battles[i] : a.changed[i];
    if (text == null && old) {
      r.raw[i] = old.raw[i];
      return old.raw[i] == null ? old.battles[i] : stub;
    }
    r.raw[i] = text;
    return stub;
  });
  return r;
}
/// A battle of the review on show, read in full (the first time it is shown).
function full(b) {
  const i = S.rec && b ? S.rec.battles.indexOf(b) : -1;
  if (i < 0 || S.rec.raw[i] == null) return b;
  const f = JSON.parse(S.rec.raw[i]);
  S.rec.battles[i] = f;
  S.rec.raw[i] = null;
  return f;
}

export async function openReview(s, battleIndex, at) {
  stopHost();
  S.liveRec = null;
  $("save_live").hidden = true;
  $("library").hidden = true;
  $("session").hidden = false;
  detachVideo();
  showVideo(s.kind !== "session");
  S.src = s;
  S.rec = null;
  S.cur = null;
  setTitle("…");
  $("rec_note").textContent = "";
  $("reanalyse").hidden = true;
  $("export").hidden = true;
  $("st_open").hidden = true;
  let got = null, err = "", file = null;
  try {
    if (s.kind === "rec") {
      s.record = await store.recording(s.id);
      if (!s.record) throw new Error(t("rv.gone"));
      // (first, while the click that opened it still counts: the browser may ask to read the file)
      file = await fileFor(s.record, true);
    }
    got = await loadReview(s, null);
  } catch (e) { err = e.message || String(e); }
  if (S.src !== s) return;
  if (!got) {
    setTitle(t("rv.open_failed"));
    $("rec_note").textContent = err;
    showVideo(false);
    $("novideo").hidden = true;
    return;
  }
  const data = got.review;
  S.rec = data;
  reviewToken = got.token;
  s.name = s.kind === "rec" ? s.record.name : s.kind === "session" ? t("rv.sess.name", { at: dateTimeOf(s.started) }) : data.name;
  setTitle(stem(s.name));
  if (s.kind === "host") attachUrl(hostApi(`recordings/${s.id}/video`));
  // (a live session: a battle recorded on the live page plays its recording, see selectBattle)
  else if (s.kind === "session") noVideo("none_session");
  else if (file) attachFile(file);
  else noVideo(s.record.imported ? "none_import" : "pick");
  sessionNote();
  $("export").hidden = s.kind === "host";
  $("st_open").hidden = !canSend(s);
  if (s.kind === "host") {
    $("reanalyse").hidden = data.analysis !== "old";
  } else if (s.kind === "rec" && !s.record.imported) {
    // read with an older version of the readers: offered again
    const now = await coreVersion();
    const was = (s.record.settings && s.record.settings.core) || "";
    $("reanalyse").hidden = !(now && was && now !== was) && !!data.has_eval;
  }
  const bs = data.battles || [];
  if (!bs.length) { updateUrl(); return; }
  const b = bs.find(x => x.view.index === battleIndex) || (at != null ? battleAt(at) : null) || bs[0];
  selectBattle(b, at == null);
  if (at != null) seek_(at, false);
}

// the review built again (a battle got its positions, the reading ended): the battle on show and
// the playhead stay where they are; only the battles that changed are read again, and the battle on
// show is drawn again when it is one of them. (One at a time: asked again meanwhile, once more after.)
let reloading = null, reloadAgain = false;
export function reloadReview() {
  if (reloading) { reloadAgain = true; return reloading; }
  reloading = (async () => {
    do { reloadAgain = false; await reloadOnce(); } while (reloadAgain);
  })().finally(() => { reloading = null; });
  return reloading;
}
async function reloadOnce() {
  const s = S.src;
  if (!s) return;
  let got = null;
  try {
    if (s.kind === "rec") s.record = (await store.recording(s.id)) || s.record;
    got = await loadReview(s, S.rec);
  } catch (e) { return; }
  if (S.src !== s || !got) return;
  const index = S.cur ? S.cur.view.index : null;
  S.rec = got.review;
  reviewToken = got.token;
  sessionNote();
  const bs = S.rec.battles || [];
  const b = bs.find(x => x.view.index === index) || bs[0];
  if (!b) return;
  if (!S.cur) { selectBattle(b, true); return; }
  const was = S.cur;
  S.cur = full(b);
  applyColors(S.cur.team_colors);
  drawSession({ history: S.rec.history }, S.cur.view.index, true);
  if (S.cur !== was) drawBattle();
}

export const startOf = b => (b.t_intro != null ? b.t_intro : b.t_start) - 5;
// (a battle whose end was not read is taken to end when its clock runs out: 5:00, a Turf War's 3:00)
export const endOf = b => (b.t_scoreboard != null ? b.t_scoreboard : b.t_result != null ? b.t_result : b.t_end != null ? b.t_end : b.t_start + clockLength(b.view)) + 5;
export function sessionEnd() {
  const bs = S.rec ? S.rec.battles || [] : [];
  return bs.length ? endOf(bs[bs.length - 1]) : 0;
}
// the battle a moment belongs to: from its intro to the next one's
export function battleAt(time) {
  const bs = S.rec ? S.rec.battles : [];
  let best = null;
  for (const b of bs) if (startOf(b) <= time) best = b;
  return best || bs[0] || null;
}

function updateUrl() {
  if (!S.src) return;
  const p = new URLSearchParams();
  p.set(S.src.kind === "rec" ? "rec" : S.src.kind, S.src.id);
  if (S.cur) p.set("b", S.cur.view.index);
  if (q.get("lang")) p.set("lang", q.get("lang"));
  history.replaceState(null, "", `${location.pathname}?${p}`);
}

// A live session's battle with its recording (the live page's, kept in this browser): played beside
// the analysis; another battle of the session has none.
async function liveVideo(b, seek) {
  const s = S.src;
  const r = s && s.kind === "session" ? await liveRecording(s.id, b.view.index) : null;
  if (S.src !== s || S.cur !== b) return;
  $("save_live").hidden = !r;
  if (!r) {
    if (S.liveRec) { S.liveRec = null; noVideo("none_session"); if (seek) seek_(Math.max(0, startOf(b) + 3), false); }
    return;
  }
  if (S.liveRec && S.liveRec.meta.name === r.meta.name) return;
  S.liveRec = r;
  attachFile(r.file);
  head.offset = r.meta.t0;
  // (for the checks: the playhead's time is the video's plus this)
  video.dataset.offset = String(r.meta.t0);
  // (from the battle's intro, where the recording starts)
  seek_(Math.max(r.meta.t0, seek ? startOf(b) + 3 : head.t || r.meta.t0), false);
  sessionNote();
}

export function selectBattle(b, seek) {
  b = full(b);
  S.cur = b;
  if (S.src && S.src.kind === "session") liveVideo(b, seek);
  resetMoment();
  applyColors(b.team_colors);
  drawSession({ history: S.rec.history }, b.view.index, true);
  drawBattle();
  if (seek) seek_(Math.max(0, startOf(b) + 3), false);
  drawTransport();
  updateUrl();
}

export async function readAgain() {
  const s = S.src;
  if (!s) return;
  if (s.kind === "host") { showLibrary(); hostRead(s.id); return; }
  if (s.kind !== "rec") return;
  showLibrary();
  recAction(s.id, "reread");
}
