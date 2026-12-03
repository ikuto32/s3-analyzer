// What the capturing page shares with the app's other pages: its live dashboard state, a small
// snapshot of the game now and then, and finished battles' review data on request. The layout
// editor and a dashboard on a second screen show them.
//
// Two ways, used together:
//   - a BroadcastChannel between the pages of one browser (needs no server: this is all there is
//     on a plain web host). A page in another browser, such as OBS's browser source, is not
//     reached this way: browsers do not share anything with each other.
//   - the relay of a local `s3 app` when the pages are served by one (`env.js` `host`): pages in
//     different browsers on this PC then see each other too.
import { host, appUrl } from "./env.js";

const CHANNEL = "s3-live";
const chan = () => ("BroadcastChannel" in self ? new BroadcastChannel(CHANNEL) : null);
// held (shared) by every page of this browser that captures, from the moment it starts sending
// until it is closed: a page that opens can tell at once that nobody captures
const CAPTURING = "s3.capturing";

/// Whether a page of this browser captures: true or false, null where the browser does not tell.
export async function capturingHere() {
  if (typeof navigator === "undefined" || !navigator.locks || !navigator.locks.query) return null;
  try {
    return ((await navigator.locks.query()).held || []).some((l) => l.name === CAPTURING);
  } catch (e) {
    return null;
  }
}
const now = () => Date.now();
const id = () => Math.random().toString(36).slice(2, 10);
// the subscribers of this page: a channel's messages reach the page's other channel objects too, and
// the page's own looking is not another page looking (the live page has both sides)
const ownSubs = new Set();

/// The capturing page's side.
export class Publisher {
  /// `opts.page()`: facts about this page added to every state (`page` in the state JSON);
  /// `opts.detail(index)`: a finished battle's review data; `opts.battles()`: the session's
  /// analysis file as JSON text; `opts.snapshot()`: a JPEG Blob of the game, or null.
  constructor(opts) {
    this.opts = opts;
    this.id = id();
    this.ch = chan();
    this.on = false;
    this.json = null;      // latest state
    this.sent = null;      // what was last sent
    this.sentAt = 0;
    this.busy = false;
    this.watchedUntil = 0; // another page is looking (through the channel)
    this.hostWatched = false;
    this.host = null;
    this.frameAt = 0;
    this.frameBusy = false;
    this.shared = new Set(); // battle indices whose review data the host has
    if (this.ch) this.ch.onmessage = (e) => this.onMessage(e.data);
  }

  watched() { return this.hostWatched || now() < this.watchedUntil; }

  async onMessage(m) {
    if (!m || !this.on) return;
    if (m.t === "watch") {
      if (ownSubs.has(m.sub)) return;
      this.watchedUntil = now() + 10000;
      // a page that just started looking gets the state at once (not after the 0.3 s that keep the
      // states apart: the live page decides within a moment whether another page is capturing)
      if (m.fresh) { this.sent = null; this.sentAt = 0; this.tick(true); }
    } else if (m.t === "ask") {
      let value = null;
      try {
        if (m.what === "detail") value = await this.opts.detail(m.index);
        else if (m.what === "battles") value = await this.opts.battles();
        else if (m.what === "end_battle" && this.opts.endBattle) value = { ended: await this.opts.endBattle() };
      } catch (e) { /* nothing to give */ }
      this.ch.postMessage({ t: "answer", rid: m.rid, value });
    }
  }

  /// This page captures from now on: the other pages read its data.
  async start() {
    if (this.on) return;
    this.on = true;
    if (navigator.locks) navigator.locks.request(CAPTURING, { mode: "shared" }, () => new Promise(() => {})).catch(() => {});
    this.host = await host();
    if (this.host && this.host.relay) {
      try { await fetch(appUrl("api/reset"), { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" }); } catch (e) { this.host = null; }
    }
    if (this.ch) this.ch.postMessage({ t: "hello", id: this.id });
    this.timer = setInterval(() => { this.tick(true); this.frame(); }, 500);
    this.shareAll();
  }

  /// The battles the session already has (taken up again after the page was loaded again) to the
  /// local host, so that a page in another browser can open them. Asked when this page starts
  /// sending and when its analyzer is ready (whichever comes second has them).
  async shareAll() {
    if (!this.on || !this.host || !this.host.relay) return;
    let json = null;
    try { json = await this.opts.battles(); } catch (e) { return; }
    if (!json) return;
    let idx = [];
    try { idx = JSON.parse(json).battles.map((b) => b.index); } catch (e) { return; }
    const session = this.opts.page().session;
    if (idx.length && session) await this.battles(json, session, idx);
  }

  // the state with this page's own facts in it (which page sends, how its position worker is doing)
  withPage(json) {
    const info = JSON.stringify(this.opts.page());
    const s = json.trimEnd();
    if (!s.endsWith("}")) return json;
    return s.length <= 2 ? `{"page":${info}}` : `${s.slice(0, -1)},"page":${info}}`;
  }

  /// The latest dashboard state (JSON text).
  state(json) {
    this.json = json;
    this.tick(false);
  }

  /// What the input is doing, before the analyzer has a state of its own.
  note(msg, ok) {
    if (!this.on || this.json) return;
    this.push(JSON.stringify({ input: msg, input_ok: ok }));
  }

  // a changed state at most every 0.3 s while another page looks (3 s otherwise); the same state
  // again every 2 s, so the other pages know this one is still running between battles
  async tick(beat) {
    if (!this.on || !this.json || this.busy) return;
    const t = performance.now();
    const changed = this.json !== this.sent;
    if (changed ? t - this.sentAt < (this.watched() ? 300 : 3000) : !beat || t - this.sentAt < 2000) return;
    this.busy = true;
    this.sentAt = t;
    const src = this.json;
    try {
      await this.push(this.withPage(src));
      this.sent = src;
    } finally {
      this.busy = false;
    }
  }

  async push(body) {
    if (this.ch) this.ch.postMessage({ t: "state", id: this.id, at: now(), json: body });
    if (this.host && this.host.relay) {
      try {
        const r = await fetch(appUrl("api/live"), { method: "POST", headers: { "Content-Type": "application/json" }, body });
        if (r.ok) this.hostWatched = !!(await r.json()).watched;
      } catch (e) { /* the host has gone */ }
    }
  }

  // a snapshot every second while watched (every ten otherwise, for a page that starts looking)
  async frame() {
    if (!this.on || this.frameBusy) return;
    const t = performance.now();
    if (t - this.frameAt < (this.watched() ? 1000 : 10000)) return;
    this.frameBusy = true;
    this.frameAt = t;
    try {
      const blob = await this.opts.snapshot();
      if (blob) {
        if (this.ch) this.ch.postMessage({ t: "frame", id: this.id, at: now(), blob });
        if (this.host && this.host.relay) {
          const r = await fetch(appUrl("api/frame"), { method: "POST", headers: { "Content-Type": "image/jpeg" }, body: blob });
          if (r.ok) this.hostWatched = !!(await r.json()).watched;
        }
      }
    } catch (e) { /* no picture yet */ } finally {
      this.frameBusy = false;
    }
  }

  /// A battle finished (`json`: the session's analysis file without readings, `indices`: its
  /// battles): with a local host, the file is written there (`data/battles/browser_<session>.json`)
  /// and the battles' review data handed over for pages in other browsers. Resolves to an error
  /// text when the host could not write the file.
  async battles(json, session, indices) {
    if (!this.on || !this.host || !this.host.relay) return null;
    let err = null;
    try {
      const r = await fetch(appUrl(`api/battles?session=${encodeURIComponent(session)}`), { method: "POST", headers: { "Content-Type": "application/json" }, body: json });
      if (!r.ok) err = await r.text();
    } catch (e) { return null; }
    for (const i of indices) {
      if (this.shared.has(i)) continue;
      const d = await this.opts.detail(i);
      if (!d) continue;
      try {
        const r = await fetch(appUrl(`api/detail/${i}`), { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(d) });
        if (r.ok) this.shared.add(i);
      } catch (e) { /* the host has gone */ }
    }
    return err;
  }
}

/// A page that shows what the capturing page analyses.
export class Subscriber {
  constructor() {
    this.id = id();
    ownSubs.add(this.id);
    this.ch = chan();
    this.state = null;   // { at, s, from } through the channel (`from`: the sending page's id)
    this.unread = null;  // { at, json, from }: the last message, read when it is asked for
    this.onState = null; // told when a state comes (`heard`)
    this.hostText = null; // the local host's last state, as text and as read
    this.hostState = null;
    this.frameBlob = null;
    this.frameAt = 0;
    this.pending = new Map();
    this.host = null;
    this.hostReady = host().then((h) => { this.host = h && h.relay ? h : null; });
    if (this.ch) {
      this.ch.onmessage = (e) => {
        const m = e.data;
        if (!m) return;
        if (m.t === "state") {
          // (read when the page asks for it: a page that looks now and then reads one in many)
          this.unread = { at: m.at, json: m.json, from: m.id };
          if (this.onState) this.onState();
        } else if (m.t === "frame") {
          this.frameBlob = m.blob;
          this.frameAt = m.at;
        } else if (m.t === "answer" && this.pending.has(m.rid)) {
          this.pending.get(m.rid)(m.value);
          this.pending.delete(m.rid);
        } else if (m.t === "hello") {
          this.watch(true);
        }
      };
      this.watch(true);
      this.timer = setInterval(() => this.watch(false), 3000);
    }
  }

  watch(fresh) {
    if (this.ch) this.ch.postMessage({ t: "watch", sub: this.id, fresh });
  }

  /// Resolves as soon as a capturing page's state has come through the channel (true), or after
  /// `ms` without one (false).
  heard(ms) {
    if (this.unread || this.state) return Promise.resolve(true);
    return new Promise((resolve) => {
      const done = (got) => { clearTimeout(timer); this.onState = null; resolve(got); };
      const timer = setTimeout(() => done(false), ms);
      this.onState = () => done(true);
    });
  }

  /// The capturing page's state and how old it is: `{ age, s, from }` (`age` in ms; both null when
  /// no page is sending; `from`: the sending page's id, null when it came through the local host).
  /// The same state is the same object until a new one comes.
  async latest() {
    const u = this.unread;
    if (u) {
      this.unread = null;
      try { this.state = { at: u.at, s: JSON.parse(u.json), from: u.from }; } catch (err) { /* not a state */ }
    }
    const viaChannel = this.state ? { age: now() - this.state.at, s: this.state.s, from: this.state.from } : null;
    if (viaChannel && viaChannel.age < 4000) return viaChannel;
    await this.hostReady;
    if (this.host) {
      try {
        const r = await fetch(appUrl("api/live"), { cache: "no-store" });
        if (r.status === 200) {
          const age = parseFloat(r.headers.get("X-Age-Ms") || "0");
          const text = await r.text();
          if (text !== this.hostText) { this.hostState = JSON.parse(text); this.hostText = text; }
          if (!viaChannel || age < viaChannel.age) return { age, s: this.hostState, from: null };
        }
      } catch (e) { /* the host has gone */ }
    }
    return viaChannel || { age: null, s: null, from: null };
  }

  /// The latest snapshot of the game (a Blob), or null when there is none from the last seconds.
  async frame() {
    if (this.frameBlob && now() - this.frameAt < 8000) return this.frameBlob;
    await this.hostReady;
    if (this.host) {
      try {
        const r = await fetch(appUrl("api/frame"), { cache: "no-store" });
        if (r.status === 200 && parseFloat(r.headers.get("X-Age-Ms") || "0") < 8000) return await r.blob();
      } catch (e) { /* the host has gone */ }
    }
    return null;
  }

  ask(what, index) {
    if (!this.ch) return Promise.resolve(null);
    return new Promise((resolve) => {
      const rid = id();
      this.pending.set(rid, resolve);
      this.ch.postMessage({ t: "ask", rid, what, index });
      setTimeout(() => { if (this.pending.has(rid)) { this.pending.delete(rid); resolve(null); } }, 3000);
    });
  }

  /// A finished battle's review data from the capturing page.
  async detail(index) {
    await this.hostReady;
    // (`s3 live` analyses by itself: there is no page to ask)
    const d = this.host && this.host.native ? null : await this.ask("detail", index);
    if (d) return d;
    if (this.host) {
      try { const r = await fetch(appUrl(`api/detail/${index}`), { cache: "no-store" }); if (r.ok) return await r.json(); } catch (e) { /* gone */ }
    }
    return null;
  }

  /// The capturing page's session as an analysis file (JSON text), or null.
  async battles() {
    const j = await this.ask("battles");
    if (j) return j;
    await this.hostReady;
    if (this.host) {
      try { const r = await fetch(appUrl("api/battles"), { cache: "no-store" }); if (r.status === 200) return await r.text(); } catch (e) { /* gone */ }
    }
    return null;
  }

  /// The player's 「試合終了」 for the analysis on show: `s3 live`'s (through its host) or the
  /// capturing page's (through the channel). True: a battle was ended; false: none was open;
  /// null: nobody answered (the analysis is in another browser, or has gone).
  async endBattle() {
    await this.hostReady;
    if (this.host && this.host.native) {
      try {
        const r = await fetch(appUrl("api/end_battle"), { method: "POST", headers: { "Content-Type": "application/json" }, body: "{}" });
        if (r.ok) return !!(await r.json()).ended;
      } catch (e) { /* the program has gone */ }
      return null;
    }
    const a = await this.ask("end_battle");
    return a ? !!a.ended : null;
  }

  close() {
    clearInterval(this.timer);
    ownSubs.delete(this.id);
    if (this.ch) this.ch.close();
  }
}
