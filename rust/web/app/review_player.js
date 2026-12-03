// The review page's playhead: the recording's video, or a clock of its own when there is none,
// and the page following it.
import { t } from "./i18n.js";
import { nameTab } from "./shell.js";
import { $ } from "./dom.js";
import * as store from "./store.js";
import { S } from "./review_state.js";
import { sessionEnd, startOf, sessionNote, battleAt, selectBattle } from "./review_open.js";
import { drawTransport, updateHeads, drawMoment, drawPosition } from "./review_charts.js";
import { fileFor, VIDEO_TYPES, files } from "./review_reading.js";
import { markLife } from "./review_lives.js";

// ------------------------------------------------------------------ a review
// what is on show: { kind: "rec" | "session" | "host", id, name, record }, its review data, the battle
export const video = $("video");
// The playhead: the video's when the review has one, a clock of its own when it has none (a live
// session, an analysis file, a recording whose file is somewhere else).
// (`offset`: the playhead's time when the video is at 0: a live battle's recording starts at its
// intro, the analysis' times are the session's)
export const head = {
  video: false, t: 0, offset: 0, playing: false, rate: 1, stamp: 0,
  time() { return this.video ? (video.currentTime || 0) + this.offset : this.t; },
  paused() { return this.video ? video.paused : !this.playing; },
  play() {
    if (this.video) { video.play().catch(() => {}); return; }
    if (this.playing) return;
    if (this.t >= sessionEnd() - 0.05 && S.cur) this.t = Math.max(0, startOf(S.cur) + 3);
    this.playing = true;
    this.stamp = performance.now();
    requestAnimationFrame(tick);
    drawTransport();
  },
  pause() {
    if (this.video) { video.pause(); return; }
    this.playing = false;
    drawTransport();
  },
};
function tick(now) {
  if (!head.playing || head.video) return;
  head.t += Math.min(1, (now - head.stamp) / 1000) * head.rate;
  head.stamp = now;
  const end = sessionEnd();
  if (head.t >= end) { head.t = end; head.playing = false; }
  onTime();
  if (head.playing) requestAnimationFrame(tick);
}

export function setTitle(text) {
  $("rec_title").textContent = text;
  nameTab(text);
}

let videoUrl = null;
export function detachVideo() {
  video.pause();
  head.playing = false;
  head.offset = 0;
  delete video.dataset.offset;
  if (pendingSeek) { video.removeEventListener("loadedmetadata", pendingSeek); pendingSeek = null; }
  if (video.getAttribute("src")) { video.removeAttribute("src"); video.load(); }
  if (videoUrl) { URL.revokeObjectURL(videoUrl); videoUrl = null; }
  head.video = false;
}
export function showVideo(on) {
  $("videobox").hidden = !on;
  $("novideo").hidden = on;
}
export function attachUrl(url) {
  detachVideo();
  video.src = url;
  head.video = true;
  showVideo(true);
}
export function attachFile(file) {
  detachVideo();
  videoUrl = URL.createObjectURL(file);
  video.src = videoUrl;
  head.video = true;
  showVideo(true);
}
// no video: why, and whether the player can bring one
export function noVideo(why) {
  const at = head.time();
  detachVideo();
  head.t = at;
  showVideo(false);
  const r = S.src && S.src.record;
  $("novideo_note").textContent = t("rv.video." + why);
  const b = $("relink");
  b.hidden = !(why === "pick" || why === "none_import");
  b.textContent = t(r && r.handle && why === "pick" ? "rv.video.reopen" : "rv.video.choose");
  drawTransport();
}

export async function relink() {
  const r = S.src && S.src.record;
  if (!r) return;
  if (r.handle) {
    const f = await fileFor(r, true);
    if (f) { useVideo(f, null); return; }
  }
  if (!window.showOpenFilePicker) { $("relink_input").click(); return; }
  try {
    const [h] = await window.showOpenFilePicker({ id: "s3-recordings", startIn: "videos", types: [{ description: t("rv.pick.videos"), accept: VIDEO_TYPES }] });
    useVideo(await h.getFile(), h);
  } catch (e) {
    if (e && e.name !== "AbortError") $("relink_input").click();
  }
}
export async function useVideo(file, handle) {
  if (!S.src || S.src.kind !== "rec") return;
  files.set(S.src.id, file);
  if (handle) {
    try { S.src.record = await store.updateRecording(S.src.id, { handle }); } catch (e) { /* kept for this visit only */ }
  }
  const at = head.time();
  attachFile(file);
  seek_(at, false);
  sessionNote();
}

// ------------------------------------------------------------------ seeking and following
// (a large recording keeps its index at the end: a seek before it has loaded waits for it)
let pendingSeek = null;
export function seek_(time, play) {
  if (!isFinite(time)) return;
  // (a seek out of the life being played ends its stop at the death)
  if (S.lifePlay && (time < S.lifePlay.from - 1 || time > S.lifePlay.stop)) S.lifePlay = null;
  if (!head.video) {
    head.t = Math.max(0, Math.min(sessionEnd(), time));
    if (play) head.play();
    onTime();
    return;
  }
  const go = () => {
    pendingSeek = null;
    video.currentTime = Math.max(0, time - head.offset);
    if (play) video.play().catch(() => {});
  };
  if (video.readyState >= 1) { go(); return; }
  if (pendingSeek) video.removeEventListener("loadedmetadata", pendingSeek);
  pendingSeek = go;
  video.addEventListener("loadedmetadata", go, { once: true });
}

let raf = null;
export function onTime() {
  if (!S.rec || !S.cur) return;
  const time = head.time();
  // playing on into the next battle: show that one
  const b = battleAt(time);
  if (b && b !== S.cur) { selectBattle(b, false); return; }
  // a life played to its death stops there
  if (S.lifePlay && time >= S.lifePlay.stop) { S.lifePlay = null; head.pause(); }
  markLife();
  updateHeads();
  drawMoment(false);
  drawPosition(false);
  drawTransport();
}
function loop() {
  onTime();
  raf = video.paused ? null : requestAnimationFrame(loop);
}
/// The video plays: the page follows it frame by frame.
export function follow() { if (!raf) raf = requestAnimationFrame(loop); }

export function step(sign, big) {
  seek_(head.time() + sign * (big ? 5 : 1), false);
}
export function nextBattle(dir) {
  if (!S.rec || !S.cur) return;
  const bs = S.rec.battles, i = bs.indexOf(S.cur) + dir;
  if (i >= 0 && i < bs.length) selectBattle(bs[i], true);
}
