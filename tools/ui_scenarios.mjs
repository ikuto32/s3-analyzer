// The states of the browser app that `tools/ui_check.mjs` walks through: every page as a player
// meets it — opened for the first time with nothing kept, while something is being read, after
// it, when it failed; in Japanese and English; in a narrow and a wide window; at the size of an
// OBS browser source; with a local `s3 app` behind the pages (`--host`).
//
// A scenario:
//   name      "<page>.<state>.<language>.<size>"
//   url       the page (relative to the site, or to the host for `needsHost`)
//   width, height, lang
//   inject    a script run in the page before its own (a capture card that is not there, ...)
//   fresh     false: keeps what the earlier scenarios left in the browser (a recording read, a
//             live session); otherwise the site's storage is emptied first
//   ready     an expression that is true once the page is there
//   setup(page, ctx)   bring the page into the state (called again whenever a press left it)
//   expect    { "what a player must see": "expression true in the page" }
//   after(page, ctx, check)   steps whose result is checked: check("what", true | false)
//   restore(page, control)    undo what pressing `control` opened
//   skip(control)             controls not to press in this state
//   press, tab                false: only look (no pressing / no Tab walk)
//   noHeading, wideOk         the stream page has no heading in sight / is as wide as its stage
//   needsHost, needsLive      only with `--host` (a local `s3 app`) / `--live` (a running `s3 live --http`)
//   full      needs the stage drawings and the position estimation: run only on a site that has
//             them (`ctx.has`; while they are switched off, `position::ENABLED`, no site has them).
//             Other states check what is of them only where the site has them (`ctx.has.map`,
//             `ctx.has.positions`)
//   block     addresses kept from the page and its workers (a connection that dropped)
import fs from "node:fs";
import path from "node:path";

const SIZES = { desk: [1280, 800], narrow: [390, 844], small: [320, 640], wide: [1920, 1080], obs: [1920, 1080], obs720: [1280, 720], obs4k: [3840, 2160] };
const dims = (size) => ({ width: SIZES[size][0], height: SIZES[size][1] });
const js = (x) => JSON.stringify(x);

// ------------------------------------------------------------------ what stands in for a capture card
// The page is given a recording as if it were a capture card: the browser's list of devices and
// its camera are replaced, the page's own code runs as it is. The recording comes as a file
// (`__uicFile`, tools/ui_check.mjs), not from an address: a capture card is no request, and the
// pages' policy lets none through to another address.
//   clip     the recording, by its name in the test recordings' folder (`vcam`: the still picture
//            of a virtual camera, likewise)
//   named    the browser tells the devices' names at once (the camera was allowed before)
//   devices  false: no camera at all
//   fail     { when: "always" | "open", name }: asking for the camera fails (always), or opening
//            the chosen device does (open), with this error
//   rate     the recording's speed (a whole battle in under a minute at 8)
//   resume   a page loaded again finds the recording where it would be now (a real card goes on)
const capture = ({ clip, named = false, devices = true, fail = null, rate = 1, loop = true, vcam = false, resume = false }) => `(() => {
  const md = navigator.mediaDevices;
  if (!md) return;
  let named = ${named};
  const list = () => (${devices} ? [
    ...(${!!vcam} ? [{ deviceId: named ? "s3-test-vcam" : "", groupId: "obs", kind: "videoinput", label: named ? "OBS Virtual Camera" : "" }] : []),
    { deviceId: named ? "s3-test-video" : "", groupId: "s3", kind: "videoinput", label: named ? "Test Capture (0000:0000)" : "" },
    { deviceId: named ? "s3-test-audio" : "", groupId: "s3", kind: "audioinput", label: named ? "Test Sound" : "" },
  ] : []);
  md.enumerateDevices = async () => list().map((d) => ({ ...d, toJSON() { return d; } }));
  md.getUserMedia = async (c) => {
    const fail = ${js(fail)};
    const chosen = !!(c && c.video && c.video.deviceId);
    if (fail && (fail.when === "always" || (fail.when === "open" && chosen))) throw new DOMException("the check says no", fail.name);
    if (!${devices}) throw new DOMException("no device", "NotFoundError");
    named = true;
    // the virtual camera of a program that is not sending: one still picture (a still video, played
    // like the test recording: a canvas' own stream behaves unlike a camera's)
    const want = c && c.video && c.video.deviceId && (c.video.deviceId.exact || c.video.deviceId);
    const still = want === "s3-test-vcam";
    const v = document.createElement("video");
    v.muted = true; v.playsInline = true; v.loop = still || ${loop};
    v.src = URL.createObjectURL(await window.__uicFile(still ? ${js(vcam || "")} : ${js(clip)}));
    await new Promise((res, rej) => { v.onloadeddata = res; v.onerror = () => rej(new DOMException("the test recording did not load", "NotReadableError")); });
    v.playbackRate = ${rate};
    // (resume: a page loaded again finds the card where the game is now: the recording goes on
    // from the time since the capture first started, as a real card's picture would)
    if (${resume} && !still) {
      const k = "s3test.capStart";
      let s0 = +localStorage.getItem(k);
      if (!s0) { s0 = Date.now(); localStorage.setItem(k, String(s0)); }
      const at = ((Date.now() - s0) / 1000) * ${rate};
      if (at > 0.5) { v.currentTime = Math.min(at, Math.max(0, v.duration - 1)); await new Promise((res) => { v.onseeked = res; setTimeout(res, 3000); }); }
    }
    await v.play();
    (window.__captures = window.__captures || []).push(v);
    return v.captureStream();
  };
})();`;
// the capturing page's state as the other pages receive it (a page gets its own channel's messages
// on its other channel objects): window.__st. The channel looks on as another page would (it says
// so every 3 s, and when a page starts sending): the page's own looking does not count since
// link.js tells it apart, and a page nobody looks at sends a changed state every 3 s only.
const WATCH_STATE = `(() => { const ch = new BroadcastChannel("s3-live"); const me = "uic-" + Math.random().toString(36).slice(2, 10); const watch = (fresh) => ch.postMessage({ t: "watch", sub: me, fresh }); ch.onmessage = (e) => { if (e.data && e.data.t === "hello") watch(true); if (e.data && e.data.t === "state") { try { const s = JSON.parse(e.data.json); window.__st = s; if (!window.__firstFix && s.position && s.t_start != null) window.__firstFix = { after: s.position.t - s.t_start }; } catch (x) { /* half a state */ } } }; watch(true); setInterval(() => watch(false), 3000); })();`;
// a text size chosen before the page loads (the top bar's 文字の大きさ)
const TEXT_SIZE = (v) => `try { localStorage.setItem("s3.textsize", "${v}"); } catch (e) { /* none */ }`;
const NO_CAMERA_API = `Object.defineProperty(Navigator.prototype, "mediaDevices", { get() { return undefined; }, configurable: true });`;

const shown = (sel) => `(() => { const e = document.querySelector(${js(sel)}); if (!e) return false; for (let x = e; x && x.nodeType === 1; x = x.parentElement) { if (getComputedStyle(x).display === "none") return false; } return e.getBoundingClientRect().width > 0; })()`;
const textOf = (sel) => `((document.querySelector(${js(sel)}) || {}).textContent || "")`;
// how many open battles the browser keeps for a page loaded again (the store's "live" records)
const OPEN_KEPT = `(await new Promise((ok) => { const q = indexedDB.open("s3_analyzer"); q.onerror = () => ok(-1); q.onsuccess = () => { const db = q.result; try { const r = db.transaction("live").objectStore("live").count(); r.onsuccess = () => { db.close(); ok(r.result); }; r.onerror = () => { db.close(); ok(-1); }; } catch (e) { db.close(); ok(-1); } }; }))`;
// the 8 players' tables: kills, deaths, specials in the result screen's order (with the counted and
// the result's number side by side after the battle) ...
const plOrder = (root) => `[...document.querySelectorAll("${root} .pl-team")].every((t) => { const res = t.classList.contains("res"); const cells = [...t.querySelectorAll(res ? "tr.grp > th.pair" : "thead tr:last-child > th")].map((c) => c.textContent.trim()); return (res ? cells : cells.slice(1, 4)).join(",") === "キル,デス,SP" && (!res || [...t.querySelectorAll("thead tr:last-child > th")].slice(1, 7).map((c) => c.textContent.trim()).join(",") === "試合中,結果,試合中,結果,試合中,結果"); })`;
// ... and the two teams' number columns at the same places
const plCols = (root) => `(() => { const ts = [...document.querySelectorAll("${root} .pl-team")]; if (ts.length !== 2) return false; const xs = (t) => { const n = t.querySelectorAll("col.c-now, col.c-res").length; return [...t.querySelectorAll("tbody tr:first-child > *")].slice(0, n + 1).map((c) => c.getBoundingClientRect().left - t.getBoundingClientRect().left); }; const a = xs(ts[0]), b = xs(ts[1]); return a.length === b.length && a.every((x, i) => Math.abs(x - b[i]) <= 1.5); })()`;

export function scenarios(ctx) {
  const list = [];
  const add = (name, url, lang, size, more = {}) => list.push({ name: `${name}.${lang}.${size}`, url: `${url}${url.includes("?") ? "&" : "?"}lang=${lang}`, lang, ...dims(size), ...more });
  // 「本文へ移動」 (every page with a top bar): the Tab key's first stop, in sight while it has
  // the focus; Enter goes past the bar to the page's heading, and the next Tab into the page.
  const skipLink = async (page, check) => {
    await page.eval("(document.activeElement && document.activeElement.blur && document.activeElement.blur(), window.scrollTo(0, 0), document.body.focus())");
    await page.key("Tab");
    const first = await page.eval(`(() => { const a = document.activeElement, r = a.getBoundingClientRect(); return { skip: a.classList.contains("skip"), text: (a.textContent || "").trim(), seen: r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth && r.width > 20 }; })()`);
    check(`Tab の最初が「本文へ移動」で、フォーカスのあるあいだ見える (出たのは ${JSON.stringify(first)})`, first.skip && first.seen && first.text !== "");
    await page.key("Enter");
    const to = await page.eval(`(() => { const a = document.activeElement; return { tag: a.tagName, inMain: !!a.closest("main"), text: (a.textContent || "").trim().slice(0, 24), hidden: !a.getClientRects().length }; })()`);
    check(`「本文へ移動」で本文の見出しへ移る (出たのは ${JSON.stringify(to)})`, to.inMain && to.tag === "H1" && !to.hidden);
    await page.key("Tab");
    const next = await page.eval(`(() => { const a = document.activeElement; return { tag: a.tagName, inMain: !!a.closest("main"), inBar: !!a.closest(".appbar") }; })()`);
    check(`そのあとの Tab は本文の中へ進む (出たのは ${JSON.stringify(next)})`, next.inMain && !next.inBar);
    await page.eval("(document.activeElement && document.activeElement.blur && document.activeElement.blur(), window.scrollTo(0, 0))");
  };
  // a page as it opens, in both languages, and in a narrow and a wide window (looked at, walked
  // with Tab; pressed in the desk sizes; the skip link tried in each)
  const everySize = (name, url, more = {}) => {
    const all = { ...more, after: async (page, c, check) => { if (more.after) await more.after(page, c, check); await skipLink(page, check); } };
    add(name, url, "ja", "desk", all);
    add(name, url, "en", "desk", all);
    add(name, url, "ja", "narrow", { ...all, press: false });
    add(name, url, "en", "narrow", { ...all, press: false });
    add(name, url, "ja", "wide", { ...all, press: false, tab: false });
  };
  // (the test recordings by their names: the check hands the files to the pages)
  const battle = ctx.clipName;
  const nomodel = "nomodel_kombu.mp4";
  // a virtual camera's still picture (made by ui_check.mjs when it is not there)
  const vcamClip = "vcam_still.mp4";

  // ---------------------------------------------------------------- the first page
  everySize("home.first", "./", {
    expect: {
      "4 つの用事への入口": `document.querySelectorAll("main .task a.btn").length === 4`,
      "上のバーの現在地はどこにも付かない": `!document.querySelector(".appbar [aria-current]")`,
      "文字が読めたときは「文字を読み込めませんでした」の行は出ない": `document.querySelector("#texts_failed").hidden`,
    },
  });

  // ---------------------------------------------------------------- live analysis
  const liveReady = `!!document.querySelector("#setup")`;
  everySize("live.first", "live.html", {
    inject: capture({ clip: battle }), ready: liveReady,
    expect: {
      "キャプチャボードを探すボタン": shown("#ask_devices"),
      "まだ機器の一覧は出さない": `document.querySelector("#setup_form").hidden`,
      "上のバーの現在地": `document.querySelector('.appbar [aria-current="page"]').dataset.nav === "live"`,
    },
  });
  const askDevices = async (page) => {
    // (the box shows its question or its form once the page knows that no other page captures:
    // a page opened again right after one that captured waits up to a second for its answer)
    await page.until(`${shown("#ask_devices")} || ${shown("#vdev")}`, 20000);
    if (await page.eval(shown("#ask_devices"))) await page.press("#ask_devices");
    // (the stand-in card takes its recording as a file first: a moment longer when many browsers run)
    await page.until(shown("#vdev"), 20000);
  };
  const startLive = async (page) => {
    await askDevices(page);
    await page.press("#start");
    await page.until(`document.querySelector("#setup").hidden && !!document.querySelector("#status .dot")`, 60000);
  };
  add("live.form", "live.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: liveReady, setup: askDevices,
    expect: { "機器を選ぶ欄": shown("#vdev"), "開始ボタン": shown("#start") },
    // (「開始」 is pressed in the next state; here it would leave this one)
    skip: (c) => c.path.includes("#start"),
  });
  add("live.form", "live.html", "en", "narrow", { inject: capture({ clip: battle }), ready: liveReady, setup: askDevices, press: false });
  add("live.running", "live.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: liveReady, setup: startLive,
    expect: {
      "解析中の表示": `!!document.querySelector("#status .dot")`,
      "入力を選ぶ欄は閉じている": `document.querySelector("#setup").hidden`,
      "映像が出ている": `document.querySelector("#video").videoWidth > 0`,
    },
    restore: async (page) => { if (await page.eval(shown("#setup_close"))) await page.press("#setup_close"); },
  });
  add("live.change", "live.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: liveReady,
    setup: async (page) => { await startLive(page); await page.press("#open_setup"); await page.until(shown("#setup_close"), 5000); },
    expect: { "閉じるボタン": shown("#setup_close"), "機器を選ぶ欄": shown("#vdev"), "自分の解析を「ほかのページの解析」として出さない": `document.querySelector("#relay_offer").hidden` },
    skip: (c) => c.path.includes("#start") || c.path.includes("#setup_close"),
    // (Esc closes this box: the check's own Esc after a press would leave the state, so the box is
    // opened again instead)
    restore: async (page) => {
      if (await page.eval(`document.querySelector("#setup").hidden`)) { await page.press("#open_setup"); await page.until(shown("#setup_close"), 5000); }
    },
    after: async (page, c, check) => {
      await page.press("#setup_close");
      check("閉じると入力を選ぶ欄が消える", await page.until(`document.querySelector("#setup").hidden`, 3000));
      check("閉じたあとは「入力の設定」が出ている", await page.eval(shown("#open_setup")));
      check("閉じたあとフォーカスは「入力の設定」に戻る", await page.eval(`document.activeElement === document.querySelector("#open_setup")`));
      // the keyboard alone: open, the focus in the box, Escape closes it
      await page.key("Enter");
      check("Enter で開くと、フォーカスが欄の中に入る", await page.until(`!document.querySelector("#setup").hidden && document.querySelector("#setup").contains(document.activeElement)`, 5000));
      await page.key("Escape");
      check("Esc で閉じる", await page.until(`document.querySelector("#setup").hidden && document.activeElement === document.querySelector("#open_setup")`, 3000));
    },
  });
  // a whole battle, played eight times as fast: the panels fill, the battle ends, the next begins.
  // The live page shows nothing of the analysis during a battle (9b35b80), and at 8 times its speed
  // the test recording is in its next battle less than 3 s after the finished one is listed: the
  // stand-in card is paused, so the page stays as it is after a battle while it is looked at. It is
  // paused in the capturing page itself, at the first sight of the finished battle in the list, and
  // only while the recording is in its first 20 s (the battle is listed about 6 s after the
  // recording starts again, the next intro is read about 27 s in): paused after that intro, the
  // next battle would be open, and a page loaded again for the next steps would take it up
  // (0a51daf). A page loaded again lists the battle at once and is paused the same way.
  const holdAfterBattle = (listed) => `(() => { const vs = window.__captures || [], v = vs[vs.length - 1]; if (!v || !(${listed}) || v.currentTime > 20) return false; vs.forEach((x) => x.pause()); return true; })()`;
  const afterBattle = async (page) => {
    await page.until(holdAfterBattle(shown("#history button[data-i]")), 240000, 250);
  };
  const liveBattle = async (page) => {
    await startLive(page);
    await afterBattle(page);
  };
  add("live.battle", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, rate: 8 }), ready: liveReady, setup: liveBattle, settle: 700,
    expect: {
      "終わった試合が一覧にある": `!!document.querySelector("#history button[data-i]")`,
      "評価値が出ている": `${textOf("#ev_value")}.trim() !== ""`,
      "8 人のキル・デスが出ている": `document.querySelectorAll("#pl_body .pl-team tbody tr").length === 8`,
      "8 人の表がキル・デス・SP の順": plOrder("#pl_body"),
      "8 人の表の味方と相手の列がそろう": plCols("#pl_body"),
    },
    restore: async (page) => {
      if (await page.eval(shown("#back"))) await page.press("#back");
      if (await page.eval(shown("#setup_close"))) await page.press("#setup_close");
    },
    after: async (page, c, check) => {
      await page.press("#history button[data-i]");
      check("試合を選ぶと「いまの試合に戻る」が出る", await page.until(shown("#back"), 5000));
      check("選んだ試合の 8 人のキル・デス (試合中とリザルト画面)", await page.until(`document.querySelectorAll("#pl_body .pl-team tbody tr").length === 8 && !document.querySelector("#pl_body").classList.contains("live")`, 5000));
      await c.shot("opened");
      await page.press("#back");
      check("戻ると消える", await page.until(`document.querySelector("#back").hidden`, 5000));
    },
  });
  add("live.battle", "live.html", "en", "desk", { inject: capture({ clip: battle, rate: 8, named: true }), ready: liveReady, fresh: false, setup: afterBattle, press: false, tab: false });
  add("live.battle", "live.html", "ja", "narrow", { inject: capture({ clip: battle, rate: 8, named: true }), ready: liveReady, fresh: false, setup: afterBattle, press: false, tab: false });
  add("live.battle", "live.html", "ja", "wide", { inject: capture({ clip: battle, rate: 8, named: true }), ready: liveReady, fresh: false, setup: afterBattle, press: false, tab: false });
  // the page after a battle (the evaluation's table, the gear by name, the session) at the largest
  // text size in a phone's window and a very narrow one: nothing reaches past the window's edge
  // (the text size is put back afterwards: the states after these keep the browser's storage)
  for (const size of ["narrow", "small"]) {
    add("live.battle_xl", "live.html", "ja", size, {
      inject: TEXT_SIZE(1.5) + capture({ clip: battle, rate: 8, named: true }), ready: liveReady, fresh: false, press: false, tab: false,
      setup: afterBattle,
      expect: { "文字の大きさが 150% になっている": `getComputedStyle(document.documentElement).getPropertyValue("--fs").trim() === "1.5"` },
      after: async (page) => { await page.eval(`localStorage.removeItem("s3.textsize")`); },
    });
  }
  // the page opened again: the card chosen last time is taken at once, the session goes on
  add("live.resume", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, named: true }), ready: liveReady, fresh: false,
    setup: async (page) => { await page.until(`document.querySelector("#setup").hidden && !!document.querySelector("#status .dot")`, 60000); },
    expect: {
      "選び直さずに解析が始まる": `document.querySelector("#setup").hidden`,
      "前のセッションの続きだと知らせる": `document.querySelectorAll("#notes li").length > 0`,
      "前の試合が一覧にある": `!!document.querySelector("#history button[data-i]")`,
    },
    press: false, tab: false,
    after: async (page, c, check) => {
      page.acceptDialogs = true;
      await page.press("#new_session");
      await c.sleep(1500);
      await page.until(`document.querySelector("#setup") && document.querySelector("#setup").hidden && !!document.querySelector("#status .dot")`, 60000);
      check("「新しいセッションを始める」で一覧が空になる", await page.until(`!document.querySelector("#history button[data-i]")`, 8000));
      await c.shot("new_session");
    },
  });
  add("review.sessions", "review.html", "ja", "desk", {
    ready: `!document.querySelector("#library").hidden || !document.querySelector("#session").hidden`, fresh: false, settle: 700,
    setup: async (page) => { await page.until(`!document.querySelector("#sess_lib").hidden && !!document.querySelector('#sess button[data-act="open"]')`, 20000); },
    expect: { "ライブ解析の記録が一覧にある": `!!document.querySelector('#sess button[data-act="open"]')` },
    restore: async (page) => { if (await page.eval(`document.querySelector("#library").hidden`)) { await page.press("#to_library"); await page.until(`!document.querySelector("#library").hidden`, 5000); } },
    after: async (page, c, check) => {
      await page.press('#sess button[data-act="open"]');
      check("記録を開くと映像なしの振り返りになる", await page.until(`!document.querySelector("#session").hidden && ${shown("#vp_play")} && document.querySelectorAll("#history button[data-i]").length > 0`, 20000));
      check("録画を選ぶボタンは出ない (録画が無い記録)", !(await page.eval(shown("#relink"))));
      await c.shot("opened");
      await lifeChecks(page, c, check, { video: false, some: false, play: false });
      await page.press("#to_library");
      await page.until(`!document.querySelector("#library").hidden`, 5000);
      const n = await page.eval(`document.querySelectorAll('#sess button[data-act="delete"]').length`);
      if (n) {
        page.acceptDialogs = true;
        await page.press('#sess button[data-act="delete"]');
        check("「削除」で記録が消える", await page.until(`document.querySelectorAll('#sess button[data-act="delete"]').length === ${n - 1}`, 8000));
      }
    },
  });
  // ---------------------------------------------------------------- the battle's recording
  // (each in a browser emptied first: after the states that go on with live.battle's session)
  // 「試合を録画する」 on, a battle at its own speed: the page says it is recording and how much; the battle
  // over, it is kept (the last one); off ends a recording under way without keeping it; 「録画を保存」
  // hands it out as a file; 「録画で振り返る」 opens the review page with the recording beside the
  // battle's analysis (chart clicks, the splats' ▶, the lives).
  let sawRecording = "";
  const recordBattle = async (page) => {
    // (again after the page was opened anew: the battle's recording is kept, nothing to do)
    if (await page.eval(`!!document.querySelector("#rec_review") && !document.querySelector("#rec_review").hidden`)) return;
    if (!(await page.eval(`document.querySelector("#rec_on").checked`))) await page.press("#rec_on");
    await startLive(page);
    if (await page.until(`/録画中/.test(${textOf("#rec_state")})`, 120000, 500)) sawRecording = await page.eval(textOf("#rec_state"));
    // (the battle to its result: about 6 minutes)
    await page.until(`!document.querySelector("#rec_review").hidden && !/録画中/.test(${textOf("#rec_state")})`, 600000, 2000);
  };
  const isVideoFile = (f) => {
    try {
      const b = fs.readFileSync(f);
      return b.length > 50000 && (b.subarray(4, 8).toString("latin1") === "ftyp" || (b[0] === 0x1a && b[1] === 0x45 && b[2] === 0xdf && b[3] === 0xa3));
    } catch (e) { return false; }
  };
  add("live.record", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, rate: 1 }), ready: liveReady, setup: recordBattle, settle: 700, press: false, tab: false,
    expect: {
      "録画のオン・オフ": shown("#rec_on"),
      "録画はブラウザーの中だけで、どこにも送らないと書いてある": `/どこにも送りません/.test(${textOf("#rec_note")})`,
      "終わった試合の録画があり、その大きさが出る": `/第\\d+試合の録画あり \\(\\d+(\\.\\d)? MB\\)/.test(${textOf("#rec_state")})`,
      "録画で振り返る・録画を保存": `${shown("#rec_review")} && ${shown("#rec_save")}`,
      "録画の問題は出ていない": `document.querySelector("#rec_problem").hidden`,
    },
    after: async (page, c, check) => {
      check("試合中は「第 n 試合を録画中」と大きさが出る", /第\d+試合を録画中 \(\d+(\.\d)? MB(・グラフィックスで圧縮)?\)/.test(sawRecording));
      const kept = await page.eval(textOf("#rec_state"));
      const n = (/第(\d+)試合の録画あり/.exec(kept) || [])[1];
      // off: a battle being recorded now (the page went on reading) is not kept, the last one stays
      await page.press("#rec_on");
      check("オフにすると録画しない (この先の試合も)", await page.until(`!document.querySelector("#rec_on").checked && !/録画中/.test(${textOf("#rec_state")}) && localStorage.getItem("s3.record") === "0"`, 8000));
      check("オフにしても終わった試合の録画は残る", await page.until(`${textOf("#rec_state")}.includes("第${n}試合の録画あり") && ${shown("#rec_review")}`, 8000));
      await c.shot("off");
      // the recording as a file
      page.lastDownload = null;
      page.take(["download"]);
      await page.press("#rec_save");
      const file = await c.waitDownload(page);
      const named = page.take(["download"]).map((e) => e.text).join(" ");
      check("「録画を保存」で録画がファイルになる (映像のファイル)", !!file && isVideoFile(file));
      check("ファイルの名前に日時と試合の番号が入る", new RegExp(`^s3-live-\\d{8}-\\d{4}-battle${n}\\.(mp4|webm)$`).test(named.trim()));
      // the review page with the recording
      const href = await page.eval(`document.querySelector("#rec_review").href`);
      const p2 = await c.open(href, { width: 1440, height: 900 });
      const opened = await p2.until(`!document.querySelector("#session").hidden && document.querySelector("#video").videoWidth > 0 && document.querySelector("#video").readyState >= 2`, 30000);
      check("「録画で振り返る」で、その試合の録画が解析と並んで開く", opened);
      check("ライブで録画した試合だと書いてある", await p2.eval(`/ライブのページで録画/.test(document.body.innerText)`));
      check("振り返りのページにも「録画を保存」がある", await p2.eval(shown("#save_live")));
      await p2.shot(c.shotPath("review"), { full: true }).catch(() => {});
      // the chart and the splats' ▶ move the recording
      if (opened) {
        const at0 = await p2.eval(`document.querySelector("#video").currentTime`);
        const r = await p2.eval(`(() => { const e = document.querySelector("#flow"); e.scrollIntoView({ block: "center" }); const b = e.getBoundingClientRect(); return { x: b.left + b.width * 0.7, y: b.top + b.height * 0.5 }; })()`);
        await p2.click(r.x, r.y);
        check("グラフをクリックすると録画がその場面へ移る", await p2.until(`Math.abs(document.querySelector("#video").currentTime - ${at0}) > 2`, 5000));
        if (await p2.eval(`!!document.querySelector("#lives .advr button.seek")`)) {
          const at1 = await p2.eval(`document.querySelector("#video").currentTime`);
          await p2.press("#lives .advr button.seek");
          check("やられた記録の理由の ▶ で録画がその場面へ移る", await p2.until(`Math.abs(document.querySelector("#video").currentTime - ${at1}) > 0.5`, 5000));
        }
        await lifeChecks(p2, { ...c, shot: (x) => p2.shot(c.shotPath("review_" + x), { full: false }).catch(() => {}) }, check, { video: true, some: false });
        p2.lastDownload = null;
        await p2.press("#save_live");
        const f2 = await c.waitDownload(p2);
        check("振り返りのページの「録画を保存」でもファイルになる", !!f2 && isVideoFile(f2));
      }
      // the kept recording deleted (the browser asks first)
      page.acceptDialogs = true;
      page.take(["dialog"]);
      await page.press("#rec_delete");
      check("「録画を削除」は確かめてから録画を消す", await page.until(`document.querySelector("#rec_review").hidden && !/録画あり/.test(${textOf("#rec_state")})`, 8000) && page.take(["dialog"]).length > 0);
      page.acceptDialogs = false;
    },
  });
  // no room: the browser has less space for the site than a battle needs (its estimate made small)
  const SMALL_ROOM = `(() => { if (navigator.storage) navigator.storage.estimate = async () => ({ quota: 120e6, usage: 100e6 }); })();`;
  const recordOn = async (page) => {
    if (!(await page.eval(`document.querySelector("#rec_on").checked`))) await page.press("#rec_on");
    if (await page.eval(`!document.querySelector("#setup").hidden`)) await startLive(page);
    await page.until(`!document.querySelector("#rec_problem").hidden`, 120000, 500);
  };
  add("live.record_full", "live.html", "ja", "desk", {
    inject: SMALL_ROOM + capture({ clip: battle, rate: 1 }), ready: liveReady, setup: recordOn, press: false, tab: false,
    expect: {
      "空きが足りず録画できない理由と、空きと要る量が出る": `/空きが \\d+ MB.*\\d+ MB ほど要ります/.test(${textOf("#rec_problem")})`,
      "どうすればよいかが書いてある": `/ディスクの空きを増やす/.test(${textOf("#rec_problem")})`,
      "録画していない": `!/録画中/.test(${textOf("#rec_state")})`,
      "解析は続いている": `!!document.querySelector("#status .dot")`,
    },
  });
  // a browser without a recorder
  add("live.record_none", "live.html", "ja", "desk", {
    inject: `try { delete window.MediaRecorder; } catch (e) { window.MediaRecorder = undefined; }` + capture({ clip: battle, rate: 1 }), ready: liveReady, setup: recordOn, press: false, tab: false,
    expect: { "このブラウザーでは録画できないと出る": `/録画できません/.test(${textOf("#rec_problem")})`, "解析は続いている": `!!document.querySelector("#status .dot")` },
  });
  // ---------------------------------------------------------------- 「試合終了」
  // The battle's end not read (a result screen missed), the player ends it by hand, some 20 s into
  // it: it closes as an automatic end closes it (listed, its review and advice on show, its
  // recording kept, the open battle kept for a page loaded again gone), and the rest of the battle
  // still on screen opens none.
  add("live.end", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, rate: 4 }) + WATCH_STATE, ready: liveReady, press: false, tab: false, settle: 700,
    setup: async (page) => {
      if (!(await page.eval(`document.querySelector("#rec_on").checked`))) await page.press("#rec_on");
      await startLive(page);
      // (a battle of a few seconds with nothing after it ends as no battle)
      await page.until(`${shown("#end_battle")} && window.__st && window.__st.t_start != null && window.__st.t - window.__st.t_start > 20`, 240000, 500);
    },
    expect: {
      "試合中は「試合終了」がある": shown("#end_battle"),
      "試合中は、読み取っていることだけを出す": shown("#battle_hold"),
    },
    after: async (page, c, check) => {
      check("試合を録画している", await page.until(`/録画中/.test(${textOf("#rec_state")})`, 20000));
      check("終える前は、読み込み直したときのための試合がブラウザーに残っている", await page.until(`${OPEN_KEPT} > 0`, 10000));
      const n = await page.eval(`window.__st.battle.index`);
      // asked first: no, and nothing happens
      page.acceptDialogs = false;
      page.take(["dialog"]);
      await page.press("#end_battle");
      check("「試合終了」は確かめてから終える", page.take(["dialog"]).length > 0);
      await c.sleep(800);
      check("確かめで「キャンセル」なら試合は続く", await page.eval(`${shown("#end_battle")} && !window.__st.battle.finalized`));
      page.acceptDialogs = true;
      await page.press("#end_battle");
      page.acceptDialogs = false;
      check("「試合終了」で試合が終わり、一覧に入る", await page.until(`(window.__st.history || []).some((h) => h.index === ${n}) && !!document.querySelector("#history button[data-i]")`, 15000));
      check("終わると「試合終了」は消える", await page.until(`document.querySelector("#end_battle").hidden`, 5000));
      check("終えたことをノートで知らせる", await page.until(`/第${n}試合を「試合終了」で終えました/.test(${textOf("#notes")})`, 5000));
      check("終わると、その試合の振り返りとアドバイスが出る", await page.until(`!document.body.classList.contains("in-battle") && document.querySelector("#battle_hold").hidden && ${shown("#p_advice")} && ${shown("#p_players")}`, 15000));
      check("試合の録画が残る", await page.until(`!document.querySelector("#rec_review").hidden && ${textOf("#rec_state")}.includes("第${n}試合の録画あり")`, 20000));
      check("読み込み直したときのための試合は消える", await page.until(`${OPEN_KEPT} === 0`, 10000));
      await c.shot("ended");
      // the battle goes on on screen: no battle of its own (some 10 s of it at 4 times its speed)
      await c.sleep(2500);
      check("画面で続いている試合の残りは、新しい試合にならない", await page.eval(`window.__st.battle.index === ${n} && window.__st.battle.finalized && document.querySelector("#end_battle").hidden`));
    },
  });
  // ---------------------------------------------------------------- loaded again
  // The live page loaded again in the middle of a battle (at the battle's own speed): the same
  // battle goes on, its flow still from its start, the readings counted on, the time the page was
  // away shown as a gap; then, the battle over, loaded again once more: its flow is still there.
  // (what the first load saw is kept in this run's own context `c`, not beside the scenario:
  // ui_check's confirming run is a run of its own and starts the battle again)
  add("live.reload", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, rate: 1, named: true, resume: true }) + WATCH_STATE, ready: liveReady, press: false, tab: false, settle: 700,
    setup: async (page, c) => {
      if (c.reloadBefore) return;
      await startLive(page);
      // (about 50 s into the battle: its GO is about 39 s into the recording)
      await page.until(`window.__st && window.__st.t_start != null && window.__st.timeline.length > 300`, 240000, 1000);
      c.reloadBefore = await page.eval(`(() => { const s = window.__st; return { index: s.battle && s.battle.index, first: s.timeline[0][0], last: s.timeline[s.timeline.length - 1][0], n: s.timeline.length, deaths: (s.deaths || []).length, t_start: s.t_start }; })()`);
    },
    expect: {
      "解析している": `!!document.querySelector("#status .dot")`,
      "試合中は、読み取っていることだけを出す": `document.body.classList.contains("in-battle") && ${shown("#battle_hold")} && /第\\d+試合を読み取っています/.test(${textOf("#hold_title")})`,
      "試合中は、評価値・試合の流れ・8 人の表・やられた記録・アドバイスを出さない": `![${["#p_score", "#p_eval", "#p_flow", "#p_players", "#p_deaths", "#p_advice", "#p_gear", "#p_session"].map((x) => JSON.stringify(x)).join(", ")}].some((x) => { const e = document.querySelector(x); return e && getComputedStyle(e).display !== "none"; })`,
      "試合中も、キャプチャの映像は出る": shown("#p_game"),
    },
    after: async (page, c, check) => {
      const b = c.reloadBefore;
      check("読み込み直す前に試合を読んでいた", !!b && b.index > 0);
      if (!b) return;
      // (the page was opened again for these steps: it took the card up again by itself)
      check("読み込み直すと、キャプチャボードで続きを読み始める", await page.until(`!!document.querySelector("#status .dot") && window.__st && window.__st.battle`, 30000));
      check("同じ試合の続きになる", await page.until(`window.__st.battle && window.__st.battle.index === ${b.index} && !window.__st.battle.finalized`, 20000));
      check("試合の流れが試合の始めから残っている", await page.eval(`window.__st.timeline.length >= ${b.n} && window.__st.timeline[0][0] <= ${b.first} + 0.01 && window.__st.t_start === ${b.t_start}`));
      check("読み込み直したあとも読み続ける", await page.until(`window.__st.timeline[window.__st.timeline.length - 1][0] > ${b.last} + 5 && window.__st.timeline.length > ${b.n} + 20`, 30000));
      check("やられた記録が続いている", await page.eval(`(window.__st.deaths || []).length >= ${b.deaths}`));
      // (the flow is out of sight while the battle is on, and is drawn once it is over: the gap is
      // looked for in the analysis now, and in the flow after the battle)
      check("読み込み直していた間は空白として出る", await page.until(`(window.__st.events || []).some((e) => e.kind === "gap")`, 15000));
      await c.shot("resumed");
      // the battle to its end, then loaded again: the battle's flow is still on show
      check("試合が終わる", await page.until(`(window.__st.history || []).some((h) => h.index === ${b.index})`, 480000, 2000));
      check("試合が終わると、読み込み直していた間が試合の流れに空白として出る", await page.until(`${shown("#p_flow")} && !!document.querySelector("#flow rect.gap")`, 15000));
      const n1 = await page.eval(`window.__st.timeline.length`);
      await c.goto("live.html?lang=ja");
      check("試合が終わると、その試合の振り返りとアドバイスが出る", await page.until(`!document.body.classList.contains("in-battle") && document.querySelector("#battle_hold").hidden && ${shown("#p_flow")} && ${shown("#p_advice")} && !!document.querySelector("#advice_list li")`, 30000));
      check("試合のあとに読み込み直しても、その試合の流れが出ている", await page.until(`window.__st && (window.__st.history || []).some((h) => h.index === ${b.index}) && window.__st.timeline.length >= ${n1} - 5 && !!document.querySelector("#flow path[stroke-width='2.4']") && parseFloat(document.querySelector("#flow path[stroke-width='2.4']").getAttribute("d").slice(1)) < 70`, 30000));
      await c.shot("after");
    },
  });
  // A battle at the recording's own speed, longer than 140 s (the flow chart used to keep the last
  // 1,400 readings only: 140 s at 10 a second), on a stage with a 3D model: the whole battle stays
  // in the chart, the map shows the stage and the player's position (where the site has them);
  // another page opened in the middle of it leaves the analysis running, and a live page opened
  // again shows everything at once.
  // (the page is loaded again before the after-checks; since 0a51daf it takes its battle up again,
  // so the stand-in card goes on where the recording would be by then (resume), and the first
  // position is the one measured on the first load; kept in this run's context, as in live.reload)
  const realtime = async (page, c) => {
    if (c.realtimeFirst !== undefined) {
      await page.until(`!!document.querySelector("#status .dot") && window.__st && window.__st.timeline.length > 1500`, 60000, 1000);
      return;
    }
    await startLive(page);
    // (the battle starts about 39 s into the recording: more readings than the 1,400 kept before)
    await page.until(`window.__st && window.__st.t_start != null && window.__st.timeline.length > 1500`, 420000, 2000);
    c.realtimeFirst = await page.eval(`window.__firstFix || null`);
  };
  // (while the battle is on, the live page shows only the game and draws none of its panels: the
  // chart and the map are looked at where a player sees them during a battle, in the stream
  // layout's editor of this browser, which shows the capturing page's analysis)
  const flowFromStart = `(() => { const p = document.querySelector("#flow path[stroke-width='2.4']"); return !!p && parseFloat(p.getAttribute("d").slice(1)) < 70; })()`;
  // (the map and the position: only where the site has them)
  add("live.realtime", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, rate: 1, named: true, resume: true }) + WATCH_STATE, ready: liveReady, setup: realtime, settle: 700, press: false, tab: false,
    expect: {
      "試合の流れが試合の始めから残っている (1,400 点を超えても)": `window.__st.timeline.length > 1400 && window.__st.timeline[0][0] <= window.__st.t_start + 2`,
      ...(ctx.has.map && ctx.has.positions ? { "ステージの図面と自分の位置が分かっている": `!!window.__st.stage_map && !!window.__st.position` } : {}),
    },
    after: async (page, c, check) => {
      // the first fix after the battle started
      const first = c.realtimeFirst;
      // another page from the top bar while capturing: a new tab, the analysis goes on here
      const n0 = await page.eval(`window.__st.timeline.length`);
      page.take(["window"]);
      await page.press('.appbar a[data-nav="review"]');
      await c.sleep(1500);
      const opened = page.take(["window"]);
      check("解析中はほかのページが新しいタブで開く", opened.length > 0 && (await page.eval(`location.pathname.endsWith("/live.html")`)));
      // (the check closes the new tab; the live tab is brought to the front again)
      await page.send("Page.bringToFront").catch(() => {});
      check("ほかのページを開いても解析が続く", await page.until(`window.__st.timeline.length > ${n0 + 20}`, 30000));
      // a live page opened again in this browser: the running analysis at once (in the battle's
      // hold, as the battle is on)
      const p2 = await c.open("live.html?lang=ja", { inject: capture({ clip: battle, rate: 1 }) });
      const t0 = Date.now();
      const viewing = await p2.until(`document.body.classList.contains("viewing") && document.body.classList.contains("in-battle") && !document.querySelector("#battle_hold").hidden`, 15000, 200);
      check("戻ったライブのページが、解析しているページの試合を出す (試合中の表示)", viewing);
      check("戻ったライブのページに 5 秒以内に出る", viewing && Date.now() - t0 < 5000);
      await p2.shot(c.shotPath("returned"), { full: false }).catch(() => {});
      // the stream layout's editor: the whole battle (the time away included), the map, the player's place
      const p3 = await c.open("layout.html?lang=ja", { inject: capture({ clip: battle, rate: 1 }), width: 1440, height: 900 });
      const t1 = Date.now();
      const whole = await p3.until(flowFromStart, 15000, 200);
      check("配信画面のレイアウトに、離れていた間を含めて試合の始めから全部が出る (グラフの線が左端 5:00 から)", whole);
      check("配信画面のレイアウトに 5 秒以内に出る", whole && Date.now() - t1 < 5000);
      if (ctx.has.map) check("マップにステージの図面が出ている", await p3.until(`!!document.querySelector("#map svg.stage image")`, 10000));
      if (ctx.has.map && ctx.has.positions) check("マップに自分の位置が出ている", await p3.until(`!!document.querySelector("#map svg polygon")`, 15000));
      await p3.shot(c.shotPath("layout"), { full: false }).catch(() => {});
      if (first) check("最初の位置が試合開始から 15 秒以内", first.after <= 15);
    },
  });
  // a stage without a 3D model: the drawing, and why there is no position, as a player sees them
  // during the battle (in the stream layout's editor: the live page shows only the game then)
  // (resume: the page loaded again for the after-steps goes on with the same battle)
  add("live.nomodel", "live.html", "ja", "desk", {
    full: true,
    inject: capture({ clip: nomodel, rate: 1, resume: true }) + WATCH_STATE, ready: liveReady, press: false, tab: false,
    // (at its own speed: the stage's name in the battle's intro is read then)
    setup: async (page) => { await startLive(page); await page.until(`window.__st && window.__st.t_start != null && window.__st.t - window.__st.t_start > 10`, 240000, 2000); },
    expect: { "ステージの図面があり、3D モデルがないと分かっている": `!!window.__st.stage_map && !window.__st.position_model` },
    after: async (page, c, check) => {
      const p2 = await c.open("layout.html?lang=ja", { inject: capture({ clip: nomodel, rate: 1 }), width: 1440, height: 900 });
      check("マップにステージの図面が出ている", await p2.until(`!!document.querySelector("#map svg.stage image")`, 15000));
      check("位置が出ない理由が出ている", await p2.until(`${textOf("#map_note")}.includes("3D")`, 15000));
      await p2.shot(c.shotPath("layout"), { full: false }).catch(() => {});
    },
  });
  // the two counts at the chart's right end, drawn from made-up states: never one over the other,
  // the larger above, both inside the chart (and the map's words where the site has the map)
  add("flow.labels", "live.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: liveReady, press: false, tab: false,
    after: async (page, c, check) => {
      for (const [o, e] of [[50, 50], [50, 48], [48, 50], [51, 49], [3, 0], [0, 3], [0, 0], [100, 100], [100, 99], [99, 100], [70, 20]]) {
        const r = await page.eval(`import("./dashboard.js").then((m) => {
          const tl = []; for (let i = 0; i <= 40; i++) tl.push([100 + i * 5, 100 - (100 - ${o}) * i / 40, 100 - (100 - ${e}) * i / 40, 255]);
          tl.push([300, ${o}, ${e}, 255]);
          m.render({ t: 300, t_start: 100, battle: { index: 1, stage: null, rule_ja: "", stage_ja: "", kills: 0, assists: 0, deaths: 0, specials: 0 }, timeline: tl, hud: null });
          const svg = document.querySelector("#flow"), vb = svg.viewBox.baseVal;
          const ts = [...svg.querySelectorAll("text[font-size='13']")].map((x) => ({ v: +x.textContent, b: x.getBBox() }));
          const ours = ts.find((x) => x.v === ${o}), theirs = ts.filter((x) => x.v === ${e}).pop();
          const sep = ts.length === 2 ? Math.max(ts[0].b.y, ts[1].b.y) >= Math.min(ts[0].b.y + ts[0].b.height, ts[1].b.y + ts[1].b.height) - 0.5 : false;
          const inside = ts.every((x) => x.b.y >= 0 && x.b.y + x.b.height <= vb.height);
          const order = ${o} === ${e} ? true : (${o} > ${e} ? ts[0].b.y < ts[1].b.y : ts[0].b.y > ts[1].b.y);
          return { n: ts.length, sep, inside, order };
        })`);
        check(`カウント ${o} と ${e}: 2 つの数字が重ならず、多いほうが上で、グラフの中にある`, r.n === 2 && r.sep && r.inside && r.order);
      }
      await c.shot("labels");
      // the map in a battle whose stage is not read yet (joined midway), and between battles
      const mapText = (battle) => page.eval(`import("./dashboard.js").then((m) => {
        m.render({ t: 120, t_start: 100, battle: ${battle}, timeline: [[100, 100, 100, 255], [120, 90, 95, 255]], hud: null });
        return (document.querySelector("#map .nomap") || {}).textContent || "";
      })`);
      if (ctx.has.map) {
        check("試合中にステージが分からないときは、マップにそう出る", (await mapText(`{ index: 1, stage: null, rule: null, finalized: false }`)).includes("ステージをまだ読めていません"));
        check("試合のあとは「試合待ち」に戻る", (await mapText(`{ index: 1, stage: null, rule: null, finalized: true }`)) === "試合待ち");
      }
      // The time axes follow the battle's clock: 3:00 where the analysis says so (Turf War and
      // Tricolor: `clock_length: 180` on the battle), 5:00 where it says nothing. A made-up battle
      // 170 s long with a swing 100 s after GO, with and without the field.
      const axes = (len) => page.eval(`import("./dashboard.js").then((m) => {
        const tl = []; for (let i = 0; i <= 34; i++) tl.push([100 + i * 5, 100 - i, 100 - i / 2, 255]);
        const st = { t: 200, elapsed: 100, left: 0, overtime: false, count: [70, 85], penalty: [0, 0], alive: [4, 3], deaths: [1, 2], sp_ready: [0, 0] };
        m.render({ t: 270, t_start: 100, timeline: tl, hud: null,
          battle: { index: 1, stage: null, rule_ja: "", stage_ja: "", kills: 0, assists: 0, deaths: 0, specials: 0${len ? `, clock_length: ${len}` : ""} },
          eval: { index: 1, now: { value: 120, win: 0.57, factors: [100, 20, 0, 0], state: st }, curve: [[0, 50], [60, 55], [170, 57]], swings: [{ at: 100, delta: 300, win_from: 50, win_to: 62, factor: 1, from: st, to: st }], done: false, result: null } });
        const labels = (id) => [...document.querySelectorAll(id + " text")].map((x) => x.textContent).filter((s) => /^\\+?\\d+:\\d\\d$/.test(s)).join(" ");
        const span = (id) => JSON.parse(document.querySelector(id).dataset.axis || "{}").span;
        return { flow: labels("#flow"), flowSpan: span("#flow"), ev: labels("#ev_curve"), evSpan: span("#ev_curve"), swing: (document.querySelector("#ev_swings .t") || {}).textContent || "" };
      })`);
      const turf = await axes(180), ranked = await axes(0);
      check(`時計が 3:00 の試合 (ナワバリ): 流れと勝率の時間軸が 3:00 から 0:00 の 180 秒、GO から 100 秒の動きは 1:20 (出たのは ${JSON.stringify(turf)})`,
        turf.flow === "3:00 2:00 1:00 0:00" && turf.flowSpan === 180 && turf.ev === "3:00 2:00 1:00 0:00" && turf.evSpan === 180 && turf.swing === "1:20");
      check(`時計が 5:00 の試合: 時間軸は 5:00 から 0:00 の 300 秒、GO から 100 秒の動きは 3:20 (出たのは ${JSON.stringify(ranked)})`,
        ranked.flow === "5:00 4:00 3:00 2:00 1:00 0:00" && ranked.flowSpan === 300 && ranked.ev === "5:00 4:00 3:00 2:00 1:00 0:00" && ranked.evSpan === 300 && ranked.swing === "3:20");
    },
  });
  // ---------------------------------------------------------------- a virtual camera first in the list
  // (Windows often lists OBS Virtual Camera first: it was chosen, started, and kept)
  add("live.vcam", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, vcam: vcamClip }), ready: liveReady, setup: askDevices,
    expect: {
      "キャプチャボードが選ばれている (一覧の最初の仮想カメラではない)": `document.querySelector("#vdev").value === "s3-test-video"`,
      "キャプチャボードが仮想カメラより上に並ぶ": `document.querySelector("#vdev option").value === "s3-test-video"`,
      "仮想カメラはそうと分かる名前で並ぶ": `[...document.querySelectorAll("#vdev option")].some((o) => o.value === "s3-test-vcam" && o.textContent.includes("仮想カメラ"))`,
    },
    // (「開始」 starts the capture card; that is another state)
    skip: (c) => c.path.includes("#start"),
    after: async (page, c, check) => {
      await page.eval(`(() => { const s = document.querySelector("#vdev"); s.value = "s3-test-vcam"; s.dispatchEvent(new Event("change", { bubbles: true })); })()`);
      check("仮想カメラを選ぶと、そうと伝えてキャプチャボードを勧める", await page.until(`${shown("#vdev_note")} && ${textOf("#vdev_note")}.includes("キャプチャボード")`, 3000));
    },
  });
  // the virtual camera chosen before (it was first in the list): not started by itself
  add("live.vcam_saved", "live.html", "ja", "desk", {
    inject: `try { localStorage.setItem("s3.video", "OBS Virtual Camera"); } catch (e) { /* none */ }` + capture({ clip: battle, vcam: vcamClip, named: true }), ready: liveReady, press: false, tab: false,
    setup: async (page, c) => { await c.sleep(4000); },
    expect: {
      "前に選んだ仮想カメラで勝手に始めない": `!document.querySelector("#status .dot") && !document.querySelector("#setup").hidden`,
      "仮想カメラであることと変え方が出ている": shown("#vdev_note"),
    },
  });
  // started with the virtual camera all the same: its still picture is told, with how to change it
  add("live.vcam_still", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, vcam: vcamClip }), ready: liveReady, press: false, tab: false,
    setup: async (page) => {
      await askDevices(page);
      await page.eval(`(() => { const s = document.querySelector("#vdev"); s.value = "s3-test-vcam"; s.dispatchEvent(new Event("change", { bubbles: true })); })()`);
      await page.press("#start");
      await page.until(shown("#input_warn"), 60000, 1000);
    },
    expect: {
      "映像が止まっていると出る": `${shown("#input_warn")} && ${textOf("#input_warn_text")}.includes("止まった")`,
      "仮想カメラのことも出る": `${textOf("#input_warn_text")}.includes("仮想カメラ")`,
    },
    after: async (page, c, check) => {
      await page.press("#input_warn_fix");
      check("「入力を変える」で入力の設定が開く", await page.until(`!document.querySelector("#setup").hidden`, 5000));
    },
  });
  add("live.denied", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, fail: { when: "always", name: "NotAllowedError" } }), ready: liveReady,
    setup: async (page) => { await page.press("#ask_devices"); await page.until(shown("#setup_msg"), 5000); },
    expect: { "許可されていないと伝える": shown("#setup_msg"), "もう一度探すボタン": shown("#ask_devices") },
  });
  add("live.denied", "live.html", "en", "desk", {
    inject: capture({ clip: battle, fail: { when: "always", name: "NotAllowedError" } }), ready: liveReady,
    setup: async (page) => { await page.press("#ask_devices"); await page.until(shown("#setup_msg"), 5000); }, press: false, tab: false,
  });
  add("live.nocamera", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, devices: false }), ready: liveReady,
    expect: { "見つからないと伝える": shown("#setup_msg"), "もう一度探すボタン": shown("#ask_devices") },
  });
  add("live.unsupported", "live.html", "ja", "desk", {
    inject: NO_CAMERA_API, ready: liveReady,
    expect: { "取り込めないと伝える": shown("#setup_msg"), "押せないボタンは出さない": `!${shown("#ask_devices")} && !${shown("#start")}` },
  });
  add("live.busy", "live.html", "ja", "desk", {
    inject: capture({ clip: battle, named: true, fail: { when: "open", name: "NotReadableError" } }), ready: liveReady,
    setup: async (page) => { await page.until(shown("#start"), 8000); await page.press("#start"); await page.until(shown("#setup_msg"), 8000); },
    expect: { "ほかのアプリが使っていると伝える": shown("#setup_msg"), "選び直せる": shown("#vdev") },
    skip: (c) => c.path.includes("#start"),
  });
  // the recording ends: for the page, the capture card was unplugged
  add("live.ended", "live.html", "ja", "desk", {
    inject: capture({ clip: "h264_b.mp4", rate: 16, loop: false }), ready: liveReady,
    setup: async (page) => { await startLive(page); await page.until(`!document.querySelector("#setup").hidden && ${shown("#setup_msg")}`, 60000); },
    expect: { "入力が途切れたと伝える": shown("#setup_msg"), "選び直せる": shown("#vdev"), "自分の解析を「ほかのページの解析」として出さない": `document.querySelector("#relay_offer").hidden` },
    skip: (c) => c.path.includes("#start"),
  });
  // The analysis stops while it runs: its worker ends without a word, as when the browser takes it
  // away for lack of memory (the page's workers are kept within the check's reach, `__workers`,
  // and the analysis' one is ended from outside). The page notices within some seconds, says so in
  // its status line and in a note, and lets the player go: the links open in this tab again.
  const KEEP_WORKERS = `(() => { const W = window.Worker; window.__workers = []; window.Worker = class extends W { constructor(...a) { super(...a); window.__workers.push(this); } }; })();`;
  add("live.stopped", "live.html", "ja", "desk", {
    inject: KEEP_WORKERS + capture({ clip: battle }), ready: liveReady,
    setup: async (page) => {
      await startLive(page);
      await page.eval(`window.__workers[0].terminate()`);
      await page.until(`${textOf("#status")}.includes("解析が止まりました")`, 25000);
    },
    expect: {
      "状態の行が、解析が止まったと伝える": `${textOf("#status")}.includes("解析が止まりました")`,
      "読み込み直すよう伝える": `[...document.querySelectorAll("#notes li")].some((li) => li.textContent.includes("読み込み直して"))`,
      "ほかのページへのリンクは、このタブで開くように戻る": `!document.querySelector('.appbar a[data-nav="review"]').target`,
    },
    restore: async (page) => { if (await page.eval(shown("#setup_close"))) await page.press("#setup_close"); },
    after: async (page, c, check) => {
      // 「開始」 again in this state: no second analysis is started, the box says why
      await page.press("#open_setup");
      await page.until(shown("#start"), 8000);
      await page.press("#start");
      check("止まったあとに「開始」を押すと、止まっていることを入力の欄で伝える", await page.until(`${shown("#setup_msg")} && ${textOf("#setup_msg")}.includes("解析が止まりました")`, 10000));
      await c.shot("stopped");
    },
  });
  // The analysis cannot start: the analysis core's file does not come (the address is kept from
  // the page). The status line and the box for the input say so; nothing stays at 「準備中」.
  add("live.bootfail", "live.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: liveReady, block: ["*/pkg/s3_web_bg.wasm*"],
    setup: async (page) => {
      await askDevices(page);
      await page.press("#start");
      await page.until(`${textOf("#status")}.includes("解析を始められませんでした")`, 30000);
    },
    expect: {
      "状態の行が、解析を始められなかったと伝える": `${textOf("#status")}.includes("解析を始められませんでした")`,
      "入力の欄にも出て、選び直せる": `${shown("#setup_msg")} && ${textOf("#setup_msg")}.includes("読み込み直して") && ${shown("#vdev")}`,
      "「準備中」のままにならない": `!${textOf("#status")}.includes("準備中")`,
    },
    skip: (c) => c.path.includes("#start"),
  });
  // another page of this browser is capturing (the stream page): its analysis is shown. The stream
  // page's layout is the big preset with the battles' list (the session panel) in the splat log's
  // place: the states that wait for a battle's end look at that list, and a panel the layout
  // switches off is not drawn.
  const LISTED = `for (const p of l.panels) { if (p.id === "session") p.on = true; if (p.id === "deaths") p.on = false; }`;
  const streamLayout = (video) => `import("./layout.js").then((m) => { const l = m.presetLayout("big", { video: ${js(video)}, res: "max", sound: false }); ${LISTED} return m.saveLayout(l); })`;
  const otherStream = async (c, rate = 8) => {
    const boot = await c.open("about.html?lang=ja");
    await boot.eval(streamLayout("Test Capture"));
    await boot.close();
    const p2 = await c.open("stream.html?lang=ja", { width: 1920, height: 1080, inject: capture({ clip: battle, named: true, rate }) });
    await p2.until(`document.querySelector("#video") && document.querySelector("#video").videoWidth > 0`, 30000);
    return p2;
  };
  add("live.viewing", "live.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: liveReady,
    setup: async (page, c) => { await otherStream(c); await c.goto("live.html?lang=ja"); await page.until(`document.body.classList.contains("viewing")`, 20000); await page.until(`!!document.querySelector("#snap").getAttribute("src")`, 20000); },
    expect: {
      "配信画面の解析を表示中と分かる": `document.body.classList.contains("viewing") && ${textOf("#mode_note")}.trim() !== ""`,
      "配信画面の映像が出ている": `!!document.querySelector("#snap").getAttribute("src")`,
    },
    restore: async (page) => { if (await page.eval(shown("#setup_close"))) await page.press("#setup_close"); },
  });

  // ---------------------------------------------------------------- the stream page (OBS)
  const streamReady = `!!document.querySelector("#p_game")`;
  // OBS Virtual Camera named in the layout, the page inside OBS: OBS's own output would come back
  add("stream.vcam", "stream.html", "ja", "obs", {
    inject: `window.obsstudio = { pluginVersion: "test" };` + capture({ clip: battle, vcam: vcamClip, named: true }), ready: streamReady, noHeading: true, wideOk: true, press: false, tab: false,
    setup: async (page, c) => {
      await page.eval(streamLayout("OBS Virtual Camera"));
      await c.goto("stream.html?lang=ja");
      await page.until(`${textOf("#gamemsg")}.includes("OBS の中では")`, 20000);
    },
    expect: {
      "OBS の中では仮想カメラを開かず、そうと伝える": `${textOf("#gamemsg")}.includes("OBS の中では") && !(document.querySelector("#video").srcObject)`,
    },
  });
  for (const [lang, size] of [["ja", "obs"], ["en", "obs"], ["ja", "obs720"], ["ja", "obs4k"]]) {
    add("stream.first", "stream.html", lang, size, {
      // (a 4K canvas: only looked at; the stage is the same 1920x1080 page scaled up)
      ...(size === "obs4k" ? { press: false, tab: false } : {}),
      inject: capture({ clip: battle, named: true }), ready: streamReady, noHeading: true, wideOk: true,
      expect: { "キャプチャボードを選ぶよう案内する": `document.querySelector("#gamemsg").classList.contains("on")`, "編集ボタンはまだ出ていない": `document.querySelector("#obsbar").hidden` },
      after: async (page, c, check) => {
        await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 400, y: 300 });
        await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: 420, y: 320 });
        check("マウスを動かすと「配信画面を編集」が出る", await page.until(shown("#obs_edit"), 3000));
        await c.shot("bar", { full: false });
        await page.press("#obs_edit");
        check("押すと編集欄が開く", await page.until(`document.body.classList.contains("editing") && ${shown("#ed_done")}`, 8000));
      },
    });
  }
  // (a panel switched off by pressing its box is switched on again: only a shown panel has the
  // button that selects it, and that button is pressed next)
  const panelBack = async (page, c) => {
    const m = /#(ed_show_\w+)/.exec(c.path);
    if (m && !(await page.eval(`document.querySelector("#${m[1]}").checked`))) {
      await page.press(`#${m[1]}`);
      // (switching a panel on selects it: the selection is let go again, as it was before)
      await page.eval("document.activeElement && document.activeElement.blur()");
      await page.key("Escape");
    }
  };
  const openEditor = async (page) => {
    await page.eval("document.body.focus()");
    await page.key("e");
    await page.until(`document.body.classList.contains("editing") && ${shown("#ed_done")}`, 8000);
  };
  for (const lang of ["ja", "en"]) {
    add("stream.edit", "stream.html", lang, "obs", {
      inject: capture({ clip: battle, named: true }), ready: streamReady, noHeading: true, wideOk: true, setup: openEditor,
      expect: { "編集欄": shown("#editor"), "編集を終えるボタン": shown("#ed_done") },
      restore: async (page, c) => { if (!(await page.eval(`document.body.classList.contains("editing")`))) await openEditor(page); await panelBack(page, c); },
      after: async (page, c, check) => {
        await page.press("#ed_done");
        check("「編集を終える」で編集欄が消える", await page.until(`!document.body.classList.contains("editing")`, 5000));
      },
    });
  }
  const savedStream = (video) => async (page, c) => {
    if (!(await page.eval(`!!localStorage.getItem("s3.layout")`))) {
      await page.eval(streamLayout(video));
      await c.goto("stream.html?lang=ja");
    }
  };
  add("stream.battle", "stream.html", "ja", "obs", {
    inject: capture({ clip: battle, named: true, rate: 8 }), ready: streamReady, noHeading: true, wideOk: true,
    setup: async (page, c) => { await savedStream("Test Capture")(page, c); await page.until(`document.querySelectorAll("#history tr[data-i]").length > 0`, 240000, 1000); },
    expect: {
      "映像が出ている": `document.querySelector("#video").videoWidth > 0`,
      "案内は消えている": `!document.querySelector("#gamemsg").classList.contains("on")`,
      "終わった試合が一覧にある": `document.querySelectorAll("#history tr[data-i]").length > 0`,
    },
    press: false, tab: false,
  });
  add("stream.battle", "stream.html", "ja", "obs720", {
    inject: capture({ clip: battle, named: true, rate: 8 }), ready: streamReady, noHeading: true, wideOk: true, fresh: false,
    setup: async (page) => { await page.until(`document.querySelectorAll("#history tr[data-i]").length > 0`, 240000, 1000); }, press: false, tab: false,
  });
  // the stream with every player's numbers on (in the flow's place): the panel's text fits its box
  const plFits = `(() => { const p = document.querySelector("#p_players").getBoundingClientRect(); const t = [...document.querySelectorAll("#p_players .pl-team")].map((x) => x.getBoundingClientRect()); return t.length === 2 && t.every((r) => r.bottom <= p.bottom + 1 && r.right <= p.right + 1); })()`;
  add("stream.players", "stream.html", "ja", "obs", {
    inject: capture({ clip: battle, named: true, rate: 8 }), ready: streamReady, noHeading: true, wideOk: true,
    setup: async (page, c) => {
      await page.eval(`import("./layout.js").then((m) => { const l = m.presetLayout("big", { video: "Test Capture", res: "max", sound: false }); for (const p of l.panels) { if (p.id === "players") p.on = true; if (p.id === "flow") p.on = false; } ${LISTED} m.saveLayout(l); })`);
      await c.goto("stream.html?lang=ja");
      await page.until(`document.querySelectorAll("#history tr[data-i]").length > 0`, 240000, 1000);
      // (at 8 times its speed the test recording is in its next battle a few seconds later: stopped
      // here, the finished battle stays on show while it is looked at)
      await page.eval(`(window.__captures || []).forEach((v) => v.pause())`);
      // (the text is fitted to the box after each drawing)
      await page.until(plFits, 10000);
    },
    expect: {
      "8 人のキル・デスが出ている": `document.querySelectorAll("#p_players .pl-team tbody tr").length === 8 && !document.querySelector("#p_players").classList.contains("off")`,
      "表が枠に収まっている": plFits,
      "相手の表の右端にたおした・やられたの列": `[...document.querySelectorAll("#p_players .pl-team.theirs thead tr:last-child th")].slice(-2).map((c) => c.textContent.trim()).join(",") === "たおした,やられた"`,
      "8 人の表がキル・デス・SP の順で、試合中と結果が隣": plOrder("#p_players"),
      "8 人の表の味方と相手の列がそろう": plCols("#p_players"),
    },
    press: false, tab: false,
  });
  // The stream page (an OBS browser source loaded again: a scene switch, its cache refreshed)
  // (the first load's numbers kept in this run's context, as in live.reload)
  add("stream.reload", "stream.html", "ja", "obs", {
    inject: capture({ clip: battle, rate: 1, named: true, resume: true }) + WATCH_STATE, ready: streamReady, noHeading: true, wideOk: true, press: false, tab: false,
    setup: async (page, c) => {
      if (c.streamBefore) return;
      await savedStream("Test Capture")(page, c);
      await page.until(`window.__st && window.__st.t_start != null && window.__st.timeline.length > 300`, 240000, 1000);
      c.streamBefore = await page.eval(`(() => { const s = window.__st; return { index: s.battle && s.battle.index, first: s.timeline[0][0], last: s.timeline[s.timeline.length - 1][0], n: s.timeline.length }; })()`);
    },
    after: async (page, c, check) => {
      const b = c.streamBefore;
      check("配信画面が試合を読んでいた", !!b && b.index > 0);
      if (!b) return;
      check("読み込み直しても同じ試合を試合の始めから続ける", await page.until(`window.__st && window.__st.battle && window.__st.battle.index === ${b.index} && window.__st.timeline[0][0] <= ${b.first} + 0.01 && window.__st.timeline[window.__st.timeline.length - 1][0] > ${b.last} + 5`, 40000));
      check("読み込み直していた間は空白として出る", await page.until(`(window.__st.events || []).some((e) => e.kind === "gap")`, 15000));
      await c.shot("resumed");
    },
  });
  add("stream.notfound", "stream.html", "ja", "obs", {
    inject: capture({ clip: battle, named: true }), ready: streamReady, noHeading: true, wideOk: true,
    setup: async (page, c) => { await savedStream("Missing Card")(page, c); await page.until(`document.querySelector("#gamemsg").classList.contains("on")`, 10000); },
    expect: { "見つからない機器の名前を伝える": `${textOf("#gamemsg")}.includes("Missing Card")` },
    press: false, tab: false,
  });
  add("stream.nopermission", "stream.html", "ja", "obs", {
    inject: capture({ clip: battle, fail: { when: "always", name: "NotAllowedError" } }), ready: streamReady, noHeading: true, wideOk: true,
    setup: async (page, c) => { await savedStream("Test Capture")(page, c); await page.until(`document.querySelector("#gamemsg").classList.contains("on")`, 10000); },
    expect: { "OBS の起動オプションを案内する": `${textOf("#gamemsg")}.includes("--enable-media-stream")` },
    press: false, tab: false,
  });
  // the picture breaks off in the middle (the recording ends: for the page, the card was unplugged):
  // nobody is at an OBS source to choose it again, the page opens the capture again by itself
  add("stream.ended", "stream.html", "ja", "obs", {
    inject: capture({ clip: "h264_b.mp4", named: true, rate: 16, loop: false }), ready: streamReady, noHeading: true, wideOk: true,
    press: false, tab: false,
    after: async (page, c, check) => {
      await savedStream("Test Capture")(page, c);
      check("映像が途切れると、そのことを映像の場所に出す", await page.until(`(window.__captures || []).length >= 1 && document.querySelector("#gamemsg").classList.contains("on")`, 60000));
      check("自分でもう一度キャプチャを開く (5 秒ごと)", await page.until(`(window.__captures || []).length >= 2`, 15000));
    },
  });
  // the analysis stops on the stream page (its worker ended, as in live.stopped): no message on the
  // stream; the page loads itself again and goes on with the battle
  add("stream.stopped", "stream.html", "ja", "obs", {
    inject: KEEP_WORKERS + capture({ clip: battle, rate: 1, named: true, resume: true }) + WATCH_STATE, ready: streamReady, noHeading: true, wideOk: true,
    press: false, tab: false,
    after: async (page, c, check) => {
      await savedStream("Test Capture")(page, c);
      check("配信画面が試合を読み始める", await page.until(`window.__st && window.__st.t_start != null && window.__st.timeline.length > 60`, 240000, 1000));
      const b = await page.eval(`(() => { const s = window.__st; window.__first = true; return { index: s.battle && s.battle.index, n: s.timeline.length }; })()`);
      await page.eval(`window.__workers[0].terminate()`);
      check("解析が止まると、自分で読み込み直す (メッセージは出さない)", await page.until(`!window.__first`, 30000, 250));
      check("読み込み直したあと、同じ試合を続ける", await page.until(`window.__st && window.__st.battle && window.__st.battle.index === ${b.index} && window.__st.timeline.length > ${b.n}`, 60000, 500));
      check("映像の場所にメッセージは出ていない", await page.eval(`!document.querySelector("#gamemsg").classList.contains("on")`));
      await c.shot("again");
    },
  });
  // the addresses the stream page and its editor had before: an OBS source may still hold one
  list.push({ name: "old.stream.ja.obs", url: "./?layout=stream&lang=ja", lang: "ja", ...dims("obs"), inject: capture({ clip: battle, named: true }), ready: streamReady, noHeading: true, wideOk: true, press: false, tab: false, expect: { "配信画面に移る": `location.pathname.endsWith("/stream.html") && location.search.includes("lang=ja")` } });
  list.push({ name: "old.edit.ja.desk", url: "./?layout=edit&lang=ja", lang: "ja", ...dims("desk"), press: false, tab: false, expect: { "レイアウトの編集に移る": `location.pathname.endsWith("/layout.html")` } });

  // ---------------------------------------------------------------- the stream layout editor
  const edReady = `!!document.querySelector("#ed_plist button")`;
  everySize("layout.first", "layout.html", {
    inject: capture({ clip: battle }), ready: edReady, wideOk: true, restore: panelBack,
    expect: {
      "見本の試合が出ている": `document.querySelector("#timer").textContent.trim() !== "-:--"`,
      "OBS に入れる URL": `${textOf("#ed_url")}.includes("stream.html")`,
      "上のバーの現在地": `document.querySelector('.appbar [aria-current="page"]').dataset.nav === "layout"`,
    },
  });
  // (the game panel when it is shown, else the first panel that is)
  const selectPanel = async (page) => {
    if (await page.eval(shown("#ed_x"))) return;
    await page.press('#ed_plist li:not(.off) button[aria-pressed="false"]');
    await page.until(shown("#ed_x"), 5000);
  };
  add("layout.selected", "layout.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: edReady, wideOk: true, setup: selectPanel,
    expect: { "選んだパネルの位置と大きさの欄": shown("#ed_x") },
    restore: async (page, c) => { await panelBack(page, c); if (!(await page.eval(shown("#ed_x")))) await selectPanel(page); },
    after: async (page, c, check) => {
      // from a known layout (the pressing above showed and hid panels): the first preset, the game chosen
      await page.press("#editor .presets button");
      await page.press('#ed_plist li[data-id="game"] button');
      check("一覧でパネルを選ぶと位置と大きさの欄が出る", await page.until(shown("#ed_x"), 5000));
      // the game's own button: the whole stage
      await page.press("#ed_fill");
      check("「画面いっぱい」でゲーム画面が 1920×1080 になる", await page.until(`+document.querySelector("#ed_x").value === 0 && +document.querySelector("#ed_y").value === 0 && +document.querySelector("#ed_w").value === 1920 && +document.querySelector("#ed_h").value === 1080`, 3000));
      await page.press("#editor .presets button");
      await page.press('#ed_plist li[data-id="game"] button');
      await page.until(shown("#ed_x"), 5000);
      // the keyboard on the selected panel: arrows move it
      const x0 = +(await page.eval(`document.querySelector("#ed_x").value`));
      await page.eval(`document.activeElement && document.activeElement.blur()`);
      await page.key("ArrowRight");
      check("矢印キーで 1px 動く", await page.until(`+document.querySelector("#ed_x").value === ${x0 + 1}`, 3000));
      // the pointer: drag the panel on the stage
      const r = await page.eval(`(() => { const b = document.querySelector("#stage .panel.sel .ed-frame").getBoundingClientRect(); return [b.left + b.width / 2, b.top + b.height / 2]; })()`);
      await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: r[0], y: r[1] });
      await page.send("Input.dispatchMouseEvent", { type: "mousePressed", x: r[0], y: r[1], button: "left", buttons: 1, clickCount: 1 });
      for (let i = 1; i <= 4; i++) await page.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: r[0] + 10 * i, y: r[1] + 6 * i, button: "left", buttons: 1 });
      await page.send("Input.dispatchMouseEvent", { type: "mouseReleased", x: r[0] + 40, y: r[1] + 24, button: "left", clickCount: 1 });
      check("ドラッグで動く", await page.until(`+document.querySelector("#ed_x").value > ${x0 + 5}`, 3000));
      // Delete hides the selected panel
      await page.eval(`document.activeElement && document.activeElement.blur()`);
      await page.key("Delete");
      check("Delete で隠れる", await page.until(`document.querySelector('#ed_plist li[data-id="game"]').classList.contains("off")`, 3000));
      // (the editor saves 250 ms after a change: waited for, so the page opened again for the Tab walk
      // shows the panel hidden however fast this check runs)
      await page.until(`document.querySelector("#ed_saved").classList.contains("ok")`, 5000);
      await c.shot("dragged");
    },
  });
  add("layout.devices", "layout.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: edReady, wideOk: true, restore: panelBack,
    setup: async (page) => { if (await page.eval(shown("#ed_devask"))) await page.press("#ed_devask"); await page.until(`document.querySelectorAll("#ed_vdev option").length > 1`, 8000); },
    expect: { "機器の名前が選べる": `[...document.querySelectorAll("#ed_vdev option")].some((o) => o.textContent.includes("Test Capture"))` },
  });
  add("layout.live", "layout.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: edReady, wideOk: true,
    setup: async (page, c) => { await otherStream(c, 1); await c.goto("layout.html?lang=ja"); await page.until(`${textOf("#ed_live")}.includes("Test Capture")`, 30000); },
    expect: { "配信画面の入力と更新の時刻が出る": `${textOf("#ed_live")}.includes("Test Capture")` },
    press: false, tab: false,
  });

  // ---------------------------------------------------------------- recording review
  const libReady = `!document.querySelector("#library").hidden || !document.querySelector("#session").hidden`;
  everySize("review.first", "review.html", {
    ready: libReady,
    expect: {
      "録画ファイルを選ぶボタン": shown("#pick"),
      "まだ録画がないと伝える": `document.querySelectorAll("#recs tr").length === 1`,
      "上のバーの現在地": `document.querySelector('.appbar [aria-current="page"]').dataset.nav === "review"`,
    },
  });
  add("review.failed", "review.html", "ja", "desk", {
    ready: libReady,
    setup: async (page) => { await page.setFiles("#pick_input", [ctx.broken]); await page.until(`!!document.querySelector("#recs .bad, #recs .rv-err")`, 30000); },
    expect: { "読めなかった理由が出る": `!!document.querySelector("#recs .bad, #recs .rv-err")` },
  });
  add("review.reading", "review.html", "ja", "desk", {
    ready: libReady,
    setup: async (page) => { await page.setFiles("#pick_input", [ctx.clip]); await page.until(`!!document.querySelector("#recs .prog")`, 30000); },
    expect: { "進み具合の棒": `!!document.querySelector("#recs .prog")`, "中止ボタン": `!!document.querySelector('#recs button[data-act="cancel"]')` },
    after: async (page, c, check) => {
      if (await page.eval(`!!document.querySelector('#recs button[data-act="cancel"]')`)) {
        await page.press('#recs button[data-act="cancel"]');
        check("中止すると進み具合の棒が消える", await page.until(`!document.querySelector("#recs .prog")`, 15000));
        await c.shot("cancelled");
        check("中止のあと「読み取る」が出る", await page.until(`!!document.querySelector('#recs button[data-act="read"]')`, 5000));
        await page.press('#recs button[data-act="read"]');
        check("「読み取る」でもう一度読み始める", await page.until(`!!document.querySelector("#recs .prog")`, 30000));
        await page.press('#recs button[data-act="cancel"]');
        await page.until(`!document.querySelector("#recs .prog")`, 15000);
      }
    },
  });
  // the whole recording read: the review opens by itself
  // A battle life by life (review page): a life's ▶ plays it from its start and stops at its death
  // (at its own speed: the shortest life that ended in a death); the playhead's life is marked;
  // 「前の命」「次の命」 and the keys , . move between lives. (`o.play` false: the panel only, for a
  // session read faster than its own speed)
  const lifeChecks = async (page, c, check, o) => {
    const n = await page.eval(`document.querySelectorAll("#lives tr[data-life]").length`);
    // (`o.some`: the battle is known to have lives; a live session's battle may have been cut short)
    if (o.some !== false) check("命ごとの一覧に命が並ぶ", n > 0);
    else check("命ごとの一覧がある", await page.eval(`!!document.querySelector("#p_lives") && document.querySelectorAll("#lives tr").length > 0`));
    if (o.play === false) return;
    const life = await page.eval(`(() => { const rs = [...document.querySelectorAll("#lives tr[data-death]")].map((r) => ({ k: +r.dataset.life, from: +r.dataset.from, to: +r.dataset.to })); rs.sort((a, b) => (a.to - a.from) - (b.to - b.from)); return rs[0] || null; })()`);
    const next = await page.eval(`(() => { const r = document.querySelector('#lives tr[data-life="${life ? life.k + 1 : -1}"]'); return r ? +r.dataset.from : null; })()`);
    // (where the page stops it: a moment after the death, before the next life)
    const stopAt = life ? (next != null ? Math.max(life.to, Math.min(life.to + 1.5, next - 0.7)) : life.to + 1.5) : 0;
    if (!life) return;
    const now = o.video ? `(document.querySelector("#video").currentTime + (+document.querySelector("#video").dataset.offset || 0))` : `(+document.querySelector("#vp_pos").value)`;
    const paused = o.video ? `document.querySelector("#video").paused` : `document.querySelector("#vp_play").textContent.trim() === "▶"`;
    await page.press(`#lives tr[data-life="${life.k}"] button.seek`);
    check("命の ▶ でその命の始まりから再生する", await page.until(`!(${paused}) && ${now} >= ${life.from - 1.5} && ${now} < ${life.from + 6}`, 5000));
    check("再生している命に印が付き、何番目かが出る", await page.until(`document.querySelector('#lives tr[data-life="${life.k}"]').classList.contains("sel") && ${textOf("#lives_now")}.includes("${life.k + 1}")`, 3000));
    await c.shot("life");
    const wait = (stopAt - life.from) * 1000 + 20000;
    check("やられたところで止まる", await page.until(`(${paused}) && Math.abs(${now} - ${stopAt}) < 3`, wait, 250));
    const sel = (k) => `!!document.querySelector('#lives tr[data-life="${k}"].sel')`;
    check("止まったところでも、その命に印が付いている", await page.eval(sel(life.k)));
    await c.shot("life_end");
    if (n > life.k + 1) {
      await page.eval(`document.activeElement && document.activeElement.blur()`);
      await page.key(".");
      check(". キーで次の命へ移る", await page.until(sel(life.k + 1), 5000));
      await page.key(",");
      check(", キーで前の命へ戻る", await page.until(sel(life.k), 5000));
      await page.press("#life_next");
      check("「次の命」で次の命へ移る", await page.until(sel(life.k + 1), 5000));
      await page.press("#life_prev");
      check("「前の命」で前の命へ戻る", await page.until(sel(life.k), 5000));
    }
    await page.eval(`document.activeElement && document.activeElement.blur()`);
    await page.key(" ");
    await page.until(paused, 3000);
    if (!(await page.eval(paused))) await page.key(" ");
  };
  const readClip = async (page) => {
    if (await page.eval(`!document.querySelector("#session").hidden`)) return;
    await readClipOpen(page);
    if (await page.eval(shown("#relink"))) {
      await page.setFiles("#relink_input", [ctx.clip]);
      await page.until(`document.querySelector("#video").videoWidth > 0`, 20000);
    }
  };
  // A recording read in this browser, waited for as long as its reading moves on (its row's bar or
  // step changes within 2 minutes): a slower or busier PC only takes longer, a reading that has
  // stopped still fails. At most 30 minutes.
  const READ_STEP = `(() => { const r = document.querySelector("#recs .prog"), p = document.querySelector("#recs .rv-phase"); return (r ? r.getAttribute("aria-valuenow") : "-") + "|" + (p ? p.textContent : ""); })()`;
  const untilRead = async (page, done) => {
    const end = Date.now() + 1800000;
    let last = null, moved = Date.now();
    while (Date.now() < end) {
      if (await page.eval(`!!(${done})`).catch(() => false)) return true;
      const step = await page.eval(READ_STEP).catch(() => null);
      if (step !== last) { last = step; moved = Date.now(); } else if (Date.now() - moved > 120000) return false;
      await new Promise((r) => setTimeout(r, 1000));
    }
    return false;
  };
  const readClipOpen = async (page) => {
    if (!(await page.eval(`!!document.querySelector('#recs button[data-act="open"]')`))) {
      await page.setFiles("#pick_input", [ctx.clip]);
      await untilRead(page, `!document.querySelector("#session").hidden`);
    } else {
      await page.press('#recs button[data-act="open"]');
      await page.until(`!document.querySelector("#session").hidden`, 30000);
    }
    await page.until(`document.querySelectorAll("#history button[data-i]").length > 0`, 30000);
  };
  add("review.session", "review.html", "ja", "desk", {
    ready: libReady, setup: readClip, settle: 700,
    expect: {
      "録画の映像": `document.querySelector("#video").videoWidth > 0`,
      "試合の一覧": `document.querySelectorAll("#history button[data-i]").length > 0`,
      "やられた記録と命ごとが 1 つの表": `!document.querySelector("#dtable") && !document.querySelector("#dadvice") && document.querySelectorAll("#lives tr").length > 0`,
      "8 人のキル・デス": `document.querySelectorAll("#pl_body .pl-team tbody tr").length === 8`,
      "命ごとの一覧": `document.querySelectorAll("#lives tr[data-life]").length > 0`,
      "この試合のアドバイスの欄": `${shown("#p_advice")} && !!document.querySelector("#advice_list li")`,
      "8 人の表がキル・デス・SP の順で、試合中と結果が隣": plOrder("#pl_body"),
      "8 人の表の味方と相手の列がそろう": plCols("#pl_body"),
    },
    // (the language chooser loads the page again, and the recording's picture would be gone for
    // the controls after it: it is pressed in the other states)
    skip: (c) => c.path.includes("#lang"),
    restore: async (page) => { if (await page.eval(`document.querySelector("#session").hidden`)) { await page.press('#recs button[data-act="open"]'); await page.until(`!document.querySelector("#session").hidden`, 30000); } },
    after: async (page, c, check) => {
      // (the page was opened again for these steps: the recording's file is chosen again first)
      if (await page.eval(shown("#relink"))) await page.setFiles("#relink_input", [ctx.clip]);
      check("録画を選び直すと映像が出る", await page.until(`document.querySelector("#video").videoWidth > 0 && document.querySelector("#video").readyState >= 2`, 20000));
      const t0 = await page.eval(`document.querySelector("#video").currentTime`);
      await page.eval(`document.activeElement && document.activeElement.blur()`);
      await page.key("ArrowRight");
      check("→ キーで 5 秒進む", await page.until(`Math.abs(document.querySelector("#video").currentTime - ${t0} - 5) < 0.6`, 3000));
      await page.key(" ");
      check("Space で再生する", await page.until(`!document.querySelector("#video").paused`, 3000));
      await page.key(" ");
      check("Space で止まる", await page.until(`document.querySelector("#video").paused`, 3000));
      if (await page.eval(`!!document.querySelector("#lives .advr button.seek")`)) {
        await page.press("#lives .advr button.seek");
        check("やられた記録の理由の ▶ を押すとその場面へ移る", await page.until(`Math.abs(document.querySelector("#video").currentTime - ${t0} - 5) > 1`, 3000));
      }
      await lifeChecks(page, c, check, { video: true });
      await page.press("#to_library");
      check("「録画の一覧」で一覧に戻る", await page.until(`!document.querySelector("#library").hidden && !!document.querySelector('#recs button[data-act="open"]')`, 5000));
      await c.shot("library");
    },
  });
  // the page opened again: the reading is kept, the recording's file has to be chosen again
  const reopen = async (page) => {
    await page.until(`!!document.querySelector('#recs button[data-act="open"]')`, 20000);
    await page.press('#recs button[data-act="open"]');
    await page.until(`!document.querySelector("#session").hidden && document.querySelectorAll("#history button[data-i]").length > 0`, 30000);
  };
  add("review.library", "review.html", "ja", "desk", {
    ready: libReady, fresh: false,
    setup: async (page) => { await page.until(`!!document.querySelector('#recs button[data-act="open"]')`, 20000); },
    expect: { "読み取った録画が一覧にある": `!!document.querySelector('#recs button[data-act="open"]')`, "保存している量": `${textOf("#lib_store")}.trim() !== ""` },
    // (reading again and finding positions take minutes: pressed in their own states)
    skip: (c) => /data-act|rv-recs/.test(c.path) && /読み直す|位置を求める|Read again|Find positions/.test(c.name),
    restore: async (page) => { if (await page.eval(`document.querySelector("#library").hidden`)) { await page.press("#to_library"); await page.until(`!document.querySelector("#library").hidden`, 5000); } },
    after: async (page, c, check) => {
      // (the page was opened again, so reading again or finding positions asks for the recording's
      // file: the browser's file dialog is answered with the test recording)
      await page.eval("__uic.pickerFails = true");
      page.files = [ctx.clip];
      // positions (where the site has them): started (or taken up again) and stopped
      const pos = '#recs button[data-act="positions"], #recs button[data-act="positions_cpu"]';
      if (await page.eval(`!!document.querySelector(${js(pos)})`)) {
        await page.press(pos);
        check("ファイルを選び直すと「選び直してください」は消える", await page.until(`${textOf("#lib_msg")}.trim() === ""`, 20000));
        check("「位置を求める」で位置を求め始める", await page.until(`!!document.querySelector("#recs .rv-pos .prog")`, 60000));
        await c.shot("positions");
        await page.press('#recs .rv-more button[data-act="cancel"]');
        check("「位置を止める」で止まる", await page.until(`!document.querySelector("#recs .rv-pos .prog")`, 30000));
      }
      // reading again: started and cancelled (the reading there was is kept)
      await page.press('#recs button[data-act="reread"]');
      check("「読み直す」で読み始める", await page.until(`!!document.querySelector("#recs .prog")`, 30000));
      await page.press('#recs button[data-act="cancel"]');
      check("中止すると前の読み取りに戻る", await page.until(`!document.querySelector("#recs .prog") && !!document.querySelector('#recs button[data-act="open"]')`, 20000));
    },
  });
  for (const [lang, size] of [["ja", "desk"], ["en", "desk"], ["ja", "narrow"], ["en", "narrow"], ["ja", "wide"]]) {
    add("review.novideo", "review.html", lang, size, {
      ready: libReady, fresh: false, setup: reopen, settle: 700,
      expect: { "録画を開くボタン": shown("#relink"), "映像なしで場面を動かす操作": shown("#vp_play"), "8 人の表の味方と相手の列がそろう": plCols("#pl_body"), ...(lang === "ja" ? { "8 人の表がキル・デス・SP の順で、試合中と結果が隣": plOrder("#pl_body") } : {}) },
      press: size === "desk" && lang === "ja", tab: size !== "wide",
      restore: async (page) => { if (await page.eval(`document.querySelector("#session").hidden`)) await reopen(page); },
      ...(lang === "ja" && size === "desk" ? {
        after: async (page, c, check) => {
          // without the picture the page's own clock moves through the battle
          const p0 = +(await page.eval(`document.querySelector("#vp_pos").value`));
          await page.eval(`document.activeElement && document.activeElement.blur()`);
          await page.key("ArrowRight");
          check("映像なしでも → キーで 5 秒進む", await page.until(`Math.abs(+document.querySelector("#vp_pos").value - ${p0} - 5) < 0.6`, 3000));
          await page.key(" ");
          check("映像なしでも Space で進み始める", await page.until(`document.querySelector("#vp_play").textContent === "⏸"`, 3000));
          await page.key(" ");
          check("もう一度 Space で止まる", await page.until(`document.querySelector("#vp_play").textContent === "▶"`, 3000));
          await page.setFiles("#relink_input", [ctx.clip]);
          check("録画を選び直すと映像が出る", await page.until(`document.querySelector("#video").videoWidth > 0 && !document.querySelector("#videobox").hidden`, 20000));
          await c.shot("relinked");
          // the reading as a file, and back in from it
          page.lastDownload = null;
          await page.press("#export");
          const file = await c.waitDownload(page);
          check("「書き出す」でファイルが保存される", !!file);
          if (file) {
            await page.press("#to_library");
            await page.until(`!document.querySelector("#library").hidden`, 5000);
            const n0 = await page.eval(`document.querySelectorAll('#recs tr[data-id]').length`);
            await page.setFiles("#import_input", [file]);
            check("書き出したファイルを読み込める (一覧に 1 行増える)", await page.until(`document.querySelectorAll('#recs tr[data-id]').length === ${n0 + 1} && !document.querySelector("#lib_msg").classList.contains("bad")`, 20000));
            await c.shot("imported");
          }
        },
      } : {}),
    });
  }
  for (const [v, id] of [[1, "s"], [1.15, "m"], [1.3, "l"], [1.5, "xl"]]) {
    for (const size of ["desk", "narrow"]) {
      add(`review.players_${id}`, "review.html", "ja", size, {
        inject: TEXT_SIZE(v), ready: libReady, fresh: false, setup: reopen, settle: 700, press: false, tab: false,
        expect: {
          [`文字の大きさが ${Math.round(v * 100)}% になっている`]: `getComputedStyle(document.documentElement).getPropertyValue("--fs").trim() === "${v}"`,
          "8 人の表がキル・デス・SP の順で、試合中と結果が隣": plOrder("#pl_body"),
          "8 人の表の味方と相手の列がそろう": plCols("#pl_body"),
          "8 人の表の数字が欄からはみ出さない": `[...document.querySelectorAll("#pl_body .pl-team td")].every((c) => c.scrollWidth <= c.clientWidth + 1)`,
        },
        // (the text size goes back for the states after these)
        after: async (page) => { await page.eval(`localStorage.removeItem("s3.textsize")`); },
      });
    }
  }
  add("review.delete", "review.html", "ja", "desk", {
    ready: libReady, fresh: false, press: false, tab: false,
    setup: async (page) => { await page.until(`!!document.querySelector('#recs button[data-act="delete"]')`, 20000); },
    after: async (page, c, check) => {
      const n = await page.eval(`document.querySelectorAll('#recs button[data-act="delete"]').length`);
      page.acceptDialogs = true;
      await page.press('#recs button[data-act="delete"]');
      check("「削除」で一覧から消える", await page.until(`document.querySelectorAll('#recs button[data-act="delete"]').length === ${n - 1}`, 8000));
      await c.shot("deleted");
    },
  });

  // ---------------------------------------------------------------- a site without the map and the positions
  // (every site while they are switched off, `position::ENABLED`; the public one, `s3 site build
  // --public`, whatever the switch: the stage drawings and the position estimation left out; the
  // pages are made without them, not with a note that they are missing)
  if (!ctx.has.map && !ctx.has.positions) {
  add("public.site", "about.html", "ja", "desk", {
    press: false, tab: false,
    after: async (page, c, check) => {
      const without = await page.eval(`fetch("data/manifest.json").then((r) => r.json()).then((m) => m.without || [])`);
      check("公開版は位置推定とステージの図面なしで作られている", without.includes("positions") && without.includes("stages"));
      check("このサイトについて: 図面・位置のモデル・ONNX Runtime のクレジットは出ない", await page.eval(`!/ALIKED|LightGlue|ONNX|Sunfish|図面/.test(document.querySelector("main").innerText)`));
      const files = await page.eval(`Promise.all(["pos_worker.js", "vendor/ort/ort.webgpu.bundle.min.mjs", "licenses/onnxruntime-MIT.txt"].map((f) => fetch(f).then((r) => r.status)))`);
      check("位置推定のためのファイル (ONNX Runtime、位置の処理) はサイトにない", files.every((x) => x === 404));
      // (those three were asked for on purpose: not failed requests of the page)
      await c.sleep(300);
      page.take(["request"]);
      for (const [url, what] of [["./?lang=ja", "最初のページ"], ["live.html?lang=ja", "ライブ解析"], ["stream.html?lang=ja", "配信画面"], ["review.html?lang=ja", "録画の振り返り"], ["layout.html?lang=ja", "配信画面のレイアウト"]]) {
        await c.goto(url);
        if (url.startsWith("layout")) await page.until(edReady, 20000);
        await c.sleep(800);
        check(`${what}: マップのパネルも位置の説明もない`, await page.eval(`!document.querySelector('[data-panel="map"], #map, #map_note') && !/マップ ×|位置を求め|3D モデル/.test(document.body.innerText)`));
        // (the worker is there for the position networks' threads alone: without them the page
        // registers none and is not loaded a second time on the first visit)
        check(`${what}: サービスワーカーを登録しない (読み込みは 1 回)`, await page.eval(`navigator.serviceWorker.getRegistrations().then((r) => r.length === 0 && !navigator.serviceWorker.controller && sessionStorage.getItem("s3.isolating") == null)`));
      }
      // (the last page of the walk: the layout editor)
      check("レイアウトの編集: パネルの一覧にマップがない", await page.eval(`document.querySelectorAll("#ed_plist li").length > 0 && ![...document.querySelectorAll("#ed_plist li")].some((li) => li.dataset.id === "map")`));
      await page.press('#editor .presets button[data-preset="info"]');
      check("レイアウトの編集: プリセットにマップがない (その場所はやられた記録)", await page.until(`!document.querySelector('#stage [data-panel="map"]') && !document.querySelector('#stage [data-panel="deaths"]').classList.contains("off")`, 5000));
      await c.shot("layout");
    },
  });
  // a recording read on the public site: no position pass, no position buttons, no map, no place column
  add("public.review", "review.html", "ja", "desk", {
    ready: libReady, press: false, tab: false,
    setup: async (page) => {
      // (read once: the page is opened again for the checks after)
      if (await page.eval(`!!document.querySelector('#recs button[data-act="open"]')`)) return;
      await page.setFiles("#pick_input", [ctx.clip]);
      // the reading over, the page opens the battles itself (as long as the reading moves on)
      await untilRead(page, `!document.querySelector("#session").hidden && document.querySelectorAll("#history button[data-i]").length > 0`);
    },
    expect: {
      "マップのパネルがない": `!document.querySelector('[data-panel="map"], #map')`,
      "やられた記録に場所の欄がない": `[...document.querySelectorAll("#dwrap .c-zone, #p_lives .c-zone")].every((e) => getComputedStyle(e).display === "none")`,
      "命ごとの一覧": `document.querySelectorAll("#lives tr[data-life]").length > 0`,
    },
    after: async (page, c, check) => {
      // (the page again: the library with the recording read)
      check("読み終わると位置を求めず、そのまま終わる (一覧に位置のことが出ない)", await page.until(`!!document.querySelector('#recs button[data-act="open"]') && !document.querySelector("#recs .prog") && !/位置/.test(document.querySelector("#recs").innerText)`, 20000));
      check("位置を求めるボタンがない", await page.eval(`!document.querySelector('#recs button[data-act="positions"], #recs button[data-act="positions_cpu"]')`));
      await c.shot("library");
    },
  });
  }

  // ---------------------------------------------------------------- win/loss analysis
  const insReady = `!!document.querySelector("#pick")`;
  everySize("insights.first", "insights.html", {
    ready: insReady,
    expect: {
      "エクスポートを選ぶボタン": shown("#pick"),
      "手順が出ている": `document.querySelectorAll("#own_how li").length === 3 && ${shown("#own_how")}`,
      "結果の欄はまだない": `document.querySelector("#summary").hidden && document.querySelector("#inav").hidden`,
      "上のバーの現在地": `document.querySelector('.appbar [aria-current="page"]').dataset.nav === "insights"`,
    },
  });
  add("insights.failed", "insights.html", "ja", "desk", {
    ready: insReady,
    setup: async (page) => { await page.setFiles("#file", [ctx.broken]); await page.until(`document.querySelector("#own_msg").classList.contains("bad")`, 60000); },
    expect: { "読めなかった理由が出る": `document.querySelector("#own_msg").classList.contains("bad") && ${textOf("#own_msg")}.trim() !== ""`, "進み具合の棒は消えている": `document.querySelector("#own_prog").hidden`, "選び直せる": `!document.querySelector("#pick").disabled` },
  });
  const analyse = async (page) => {
    if (await page.eval(`!document.querySelector("#summary").hidden`)) return;
    await page.setFiles("#file", [ctx.export]);
    await page.until(`!document.querySelector("#summary").hidden`, 300000, 500);
  };
  add("insights.done", "insights.html", "ja", "desk", {
    ready: insReady, setup: analyse,
    expect: {
      "要点": `document.querySelectorAll("#points li").length > 0`,
      "試合ごとの説明": `document.querySelectorAll("#blist > *").length > 0`,
      "分析の目次": shown("#inav"),
      "手順は消えている": `!${shown("#own_how")}`,
    },
  });
  for (const [lang, size] of [["en", "desk"], ["ja", "narrow"], ["en", "narrow"], ["ja", "wide"]]) {
    add("insights.done", "insights.html", lang, size, {
      ready: insReady, fresh: false, press: false, tab: size !== "wide",
      setup: async (page) => { await page.until(`!document.querySelector("#summary").hidden`, 60000); },
      expect: { "保存した分析が出る": `document.querySelectorAll("#points li").length > 0` },
    });
  }
  add("insights.cleared", "insights.html", "ja", "desk", {
    ready: insReady, fresh: false, press: false, tab: false,
    setup: async (page) => { await page.until(`!document.querySelector("#summary").hidden`, 60000); },
    after: async (page, c, check) => {
      page.acceptDialogs = true;
      await page.press("#clear");
      check("「分析を消す」で最初の状態に戻る", await page.until(`document.querySelector("#summary").hidden && ${shown("#own_how")}`, 8000));
      await c.shot("cleared");
    },
  });

  // ---------------------------------------------------------------- about
  everySize("about.first", "about.html", {
    expect: { "上のバーの現在地": `document.querySelector('.appbar [aria-current="page"]').dataset.nav === "about"`, "保存している量": `${textOf("#usage")}.trim() !== ""` },
    after: async (page, c, check) => {
      // the top bar at the page's end: in sight in a wide window; in a narrow one (720 px or less,
      // where it is three lines high) gone up with the page
      const bar = await page.eval(`(async () => { window.scrollTo(0, document.documentElement.scrollHeight); await new Promise((r) => setTimeout(r, 250)); const b = document.querySelector(".appbar").getBoundingClientRect(); const r = { narrow: innerWidth <= 720, scrolled: Math.round(scrollY), seen: Math.max(0, Math.round(Math.min(innerHeight, b.bottom) - Math.max(0, b.top))) }; window.scrollTo(0, 0); return r; })()`);
      if (bar.scrolled > 250) check(`上のバー: 狭い窓ではページと一緒に上へ流れ、広い窓では見えたまま (出たのは ${JSON.stringify(bar)})`, bar.narrow ? bar.seen === 0 : bar.seen > 30);
    },
  });

  // ---------------------------------------------------------------- the texts could not be loaded
  // (the catalogs kept from the page, as on a connection that dropped: the page keeps the texts it
  // holds, Japanese, or English for an English page, and its top bar says so in both languages)
  const noTexts = {
    block: ["*/locales/*.json"], press: false,
    expect: {
      "「文字を読み込めませんでした」の行が出る": shown("#texts_failed"),
      "その行は日本語と英語の両方": `${textOf("#texts_failed")}.includes("文字を読み込めませんでした") && ${textOf("#texts_failed")}.includes("Texts could not be loaded")`,
      "上のバーは ID ではなくページの文字のまま": `[...document.querySelectorAll(".appbar [data-i18n]")].every((e) => e.textContent.trim() && !/^[a-z]+\\.[a-z_.]+$/.test(e.textContent.trim()))`,
    },
  };
  add("texts.failed", "./", "ja", "desk", { ...noTexts, expect: { ...noTexts.expect, "日本語の文字": `${textOf('.appbar [data-nav="live"]')} === "ライブ解析"` } });
  add("texts.failed", "./", "en", "desk", { ...noTexts, expect: { ...noTexts.expect, "英語の文字 (ページに書いてある英語)": `${textOf('.appbar [data-nav="live"]')} === "Live analysis"` } });
  add("texts.failed", "live.html", "ja", "narrow", { ...noTexts, inject: capture({ clip: battle }), ready: liveReady });

  // ---------------------------------------------------------------- a new version of the site
  // The site built again while a page is open (`s3 site build`): one reload of the page shows the
  // new version, still cross-origin isolated. Each page that brings in the service worker is
  // opened on a copy of the site at a new address (its first visit there: the worker comes in with
  // one more load of the page); then the copy's pages and a module they all import change on disk.
  // (only on a site with the positions: one without them registers no worker, see public.site; the
  // pages are the ones under test when the check is given the working copy of them)
  if (ctx.site && ctx.siteDir && ctx.has.positions) {
    add("reload.new_version", "about.html", "ja", "desk", {
      press: false, tab: false,
      after: async (page, c, check) => {
        const roots = [...c.site.split(",").map((f) => path.resolve(c.root, f.trim())).filter((r) => !fs.existsSync(path.join(r, "data", "manifest.json"))), c.siteDir];
        const from = (f) => roots.map((r) => path.join(r, f)).find((x) => fs.existsSync(x));
        const dir = path.join(c.out, "reload_site");
        const PAGES = ["live.html", "review.html", "stream.html"];
        const mark = (v) => {
          fs.mkdirSync(dir, { recursive: true });
          for (const f of PAGES) fs.writeFileSync(path.join(dir, f), fs.readFileSync(from(f), "utf8").replace("<head>", `<head>
<meta name="build" content="${v}">`));
          fs.writeFileSync(path.join(dir, "env.js"), fs.readFileSync(from("env.js"), "utf8") + `
self.__build = "${v}";
`);
        };
        const now = `(() => ({ page: (document.querySelector('meta[name="build"]') || {}).content || null, module: self.__build || null, isolated: self.crossOriginIsolated }))()`;
        for (const pg of PAGES) {
          fs.rmSync(dir, { recursive: true, force: true });
          mark("A");
          const site = await c.serve([dir, ...roots].join(","));
          try {
            const p2 = await c.open(site.url + pg + "?lang=ja");
            check(`${pg}: 初めて開くと分離される (サービスワーカーでもう一度読み込む)`, await p2.until(`self.crossOriginIsolated && document.readyState === "complete"`, 20000));
            for (const v of ["B", "C"]) {
              mark(v);
              const loaded = p2.waitFor("Page.loadEventFired", 20000);
              await p2.send("Page.reload", {});
              await loaded;
              await c.sleep(1500);
              const st = await p2.eval(now).catch(() => ({}));
              check(`${pg}: 1 回読み込み直すと新しい版 ${v} になる (出ていたのは ${st.page}/${st.module})`, st.page === v && st.module === v);
              check(`${pg}: 読み込み直しても分離されたまま`, st.isolated === true);
            }
          } finally { site.stop(); }
        }
        fs.rmSync(dir, { recursive: true, force: true });
      },
    });
  }

  // ---------------------------------------------------------------- every text size (looked at)
  for (const [v, id] of [[1, "s"], [1.15, "m"], [1.3, "l"], [1.5, "xl"]]) {
    for (const [name, url, more] of [
      ["home", "./", {}], ["about", "about.html", {}], ["insights", "insights.html", { ready: insReady }],
      ["review", "review.html", { ready: libReady }], ["live", "live.html", { ready: liveReady, inject: capture({ clip: battle }) }],
      ["layout", "layout.html", { ready: edReady, inject: capture({ clip: battle }), wideOk: true }],
    ]) {
      for (const size of ["desk", "narrow"]) {
        add(`text.${id}.${name}`, url, "ja", size, {
          ...more, inject: TEXT_SIZE(v) + (more.inject || ""), press: false, tab: false,
          expect: { [`文字の大きさが ${Math.round(v * 100)}% になっている`]: `getComputedStyle(document.documentElement).getPropertyValue("--fs").trim() === "${v}" && document.querySelector("#textsize").value === "${v}"` },
        });
      }
    }
  }
  // the size chosen on the top bar: applied at once, kept for the next page
  add("text.choose", "live.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: liveReady, press: false, tab: false,
    after: async (page, c, check) => {
      await page.eval(`(() => { const s = document.querySelector("#textsize"); s.value = "1.5"; s.dispatchEvent(new Event("change", { bubbles: true })); })()`);
      check("選ぶとすぐ大きくなる", await page.until(`getComputedStyle(document.body).zoom === "1.5"`, 3000));
      await c.goto("about.html?lang=ja");
      check("ほかのページでも同じ大きさ", await page.until(`getComputedStyle(document.body).zoom === "1.5"`, 5000));
    },
  });

  // ---------------------------------------------------------------- the first page, with things kept
  // (after a live battle, a recording read and an analysis: run the whole list for this one)
  add("home.kept", "./", "ja", "desk", {
    fresh: false,
    setup: async (page, c) => {
      // a live session, a recording and an analysis in this browser (the states above leave
      // none when they clean up after themselves)
      const p2 = await c.open("live.html?lang=ja", { inject: capture({ clip: battle, rate: 8, named: false }) });
      await p2.until(`!!document.querySelector("#setup")`, 20000);
      if (!(await p2.eval(`!!document.querySelector("#history button[data-i]")`))) {
        if (await p2.eval(shown("#ask_devices"))) { await p2.press("#ask_devices"); await p2.until(shown("#start"), 8000); await p2.press("#start"); }
        await p2.until(`!!document.querySelector("#history button[data-i]")`, 240000, 1000);
      }
      await p2.close();
      const p3 = await c.open("insights.html?lang=ja");
      if (await p3.eval(`document.querySelector("#summary").hidden`)) { await p3.setFiles("#file", [ctx.export]); await p3.until(`!document.querySelector("#summary").hidden`, 300000, 500); }
      await p3.close();
      const p4 = await c.open("about.html?lang=ja");
      await p4.eval(streamLayout("Test Capture"));
      await p4.close();
      await c.goto("./?lang=ja");
      await page.until(`${textOf("#st_live")}.trim() !== ""`, 10000);
    },
    expect: {
      "前回のセッション": `${textOf("#st_live")}.trim() !== ""`,
      "保存したレイアウト": `${textOf("#st_stream")}.trim() !== ""`,
      "分析済みの戦績": `${textOf("#st_insights")}.trim() !== ""`,
    },
    press: false, tab: false,
  });
  // ---------------------------------------------------------------- with a local `s3 app` (--host)
  const onHost = (name, url, lang, size, more) => add(name, url, lang, size, { ...more, needsHost: true });
  onHost("host.home", "./", "ja", "desk", { expect: { "4 つの用事への入口": `document.querySelectorAll("main .task a.btn").length === 4` } });
  // (what the host says it does without, `api/host` "without": the stage drawings and the positions
  // while they are switched off; its pages are then made without the map, as a built site's are)
  // (the host's answer is asked for in the setup: an expectation is read at once, not awaited)
  const hostSays = (page) => page.eval(`fetch("api/host", { cache: "no-store" }).then((r) => r.json()).then((h) => { window.__hostWithout = h.without || []; })`);
  const hostWithout = (what, expr) => `!!window.__hostWithout && (!window.__hostWithout.includes(${js(what)}) || (${expr}))`;
  const noMapPanel = `!document.querySelector('[data-panel="map"], #map, #map_note')`;
  onHost("host.live", "live.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: liveReady, setup: hostSays,
    expect: {
      "キャプチャボードを探すボタン": shown("#ask_devices"),
      "s3 app が図面なしと言うとき、マップのパネルはない": hostWithout("stages", noMapPanel),
    },
  });
  // the layout is kept in the host's file: every browser on the PC has the same one
  onHost("host.layout", "layout.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: edReady, wideOk: true, restore: panelBack, setup: hostSays,
    expect: {
      "OBS に入れる URL にレイアウトのコードは付かない (ファイルで共有)": `!${textOf("#ed_url")}.includes("l=s3l1")`,
      "s3 app が図面なしと言うとき、パネルの一覧にも配信画面にもマップはない": hostWithout("stages", `${noMapPanel} && document.querySelectorAll("#ed_plist li").length > 0 && !document.querySelector('#ed_plist li[data-id="map"]')`),
    },
    after: async (page, c, check) => {
      await page.press("#editor .presets button:nth-child(2)");
      check("変更がホストのファイルに保存される", await page.until(`fetch("api/layout", { cache: "no-store" }).then((r) => r.status === 200 ? r.json() : null).then((l) => !!l && l.preset === "full")`, 8000));
      await page.press("#editor .presets button");
    },
  });
  // the OBS page captures in another browser: this one shows its analysis through the host
  onHost("host.relay", "live.html", "ja", "desk", {
    inject: capture({ clip: battle }), ready: liveReady, settle: 700,
    setup: async (page, c) => {
      await page.eval(streamLayout("Test Capture"));
      // the stream page reads the battle and is paused after it, in its own page (see afterBattle).
      // (the steps after open both pages again: the battle is read by then, and the stream page's
      // recording goes at its own speed, far from its next intro, until it is paused)
      const p2 = await c.openElsewhere("stream.html?lang=ja", { width: 1920, height: 1080, inject: capture({ clip: battle, named: true, rate: c.relayHeld ? 1 : 8 }) });
      await p2.until(`document.querySelector("#video") && document.querySelector("#video").videoWidth > 0`, 30000);
      await p2.until(holdAfterBattle(`!!document.querySelector("#history tr[data-i]")`), 240000, 250);
      c.relayHeld = true;
      await c.goto("live.html?lang=ja");
      await page.until(`document.body.classList.contains("viewing")`, 30000);
      await page.until(`!!document.querySelector("#snap").getAttribute("src")`, 30000);
      await page.until(shown("#history button[data-i]"), 60000, 500);
    },
    expect: {
      "別のブラウザの配信画面の解析が出る": `document.body.classList.contains("viewing")`,
      "その映像が出る": `!!document.querySelector("#snap").getAttribute("src")`,
      "終わった試合が一覧にある": `!!document.querySelector("#history button[data-i]")`,
    },
    restore: async (page) => {
      if (await page.eval(shown("#back"))) await page.press("#back");
      if (await page.eval(shown("#setup_close"))) await page.press("#setup_close");
    },
    after: async (page, c, check) => {
      await page.press("#history button[data-i]");
      check("終わった試合を開ける (ホスト経由)", await page.until(shown("#back"), 8000));
      await c.shot("opened");
    },
  });
  // the host's own reading of a recording on this PC
  const hostRead = async (page) => {
    await page.until(`!document.querySelector("#host_lib").hidden && document.querySelectorAll("#host_recs tr[data-id]").length > 0`, 20000);
    if (!(await page.eval(`!!document.querySelector('#host_recs button[data-act="open"]')`))) {
      await page.press('#host_recs button[data-act="read"]');
      await page.until(`!!document.querySelector('#host_recs button[data-act="open"]') || !document.querySelector("#session").hidden`, 1200000, 1500);
    }
    if (await page.eval(`!document.querySelector("#session").hidden`)) { await page.press("#to_library"); await page.until(`!document.querySelector("#library").hidden`, 5000); }
  };
  onHost("host.review", "review.html", "ja", "desk", {
    ready: libReady, setup: async (page, c) => { await hostRead(page, c); await hostSays(page); }, settle: 700,
    expect: {
      "この PC の s3 app で読み取る欄": shown("#host_lib"),
      "読み取った録画を振り返れる": `!!document.querySelector('#host_recs button[data-act="open"]')`,
      "s3 app が位置なしと言うとき、位置を求めるボタンはない": hostWithout("positions", `!document.querySelector('#recs button[data-act="positions"], #recs button[data-act="positions_cpu"]')`),
    },
    // (「録画ファイルを選ぶ…」 of the host opens a Windows file dialog on this PC's own screen: not pressed)
    skip: (c) => c.path.includes("#host_pick"),
    restore: async (page) => { if (await page.eval(`document.querySelector("#library").hidden`)) { await page.press("#to_library"); await page.until(`!document.querySelector("#library").hidden`, 5000); } },
    after: async (page, c, check) => {
      await page.press('#host_recs button[data-act="open"]');
      check("ホストが読み取った録画の振り返りが開く", await page.until(`!document.querySelector("#session").hidden && document.querySelectorAll("#history button[data-i]").length > 0`, 30000));
      check("映像はホストから届く", await page.until(`document.querySelector("#video").videoWidth > 0`, 30000));
      await c.shot("opened");
    },
  });

  // ---------------------------------------------------------------- under `s3 live --http` (--live)
  list.push({
    name: "native.live.ja.desk", url: "live.html?lang=ja", lang: "ja", ...dims("desk"), needsLive: true, ready: liveReady, settle: 700,
    setup: async (page) => { await page.until(`document.body.classList.contains("viewing") && ${textOf("#status")}.trim() !== ""`, 30000); await page.until(`!!document.querySelector("#snap").getAttribute("src")`, 30000); },
    expect: {
      "s3 live の解析を表示していると分かる": `document.body.classList.contains("viewing") && ${textOf("#mode_note")}.includes("s3 live")`,
      "入力の状態が出る": `${textOf("#status")}.trim() !== ""`,
      "ゲームの映像が出る": `!!document.querySelector("#snap").getAttribute("src")`,
      "入力の設定のボタンがある (s3 live の入力を選ぶ)": shown("#open_setup"),
    },
    // (「この機器を読む」 would make s3 live open a real device of this PC)
    skip: (c) => c.path.includes("#nuse"),
    restore: async (page) => {
      if (await page.eval(shown("#back"))) await page.press("#back");
      if (await page.eval(shown("#nclose"))) await page.press("#nclose");
    },
    after: async (page, c, check) => {
      await page.press("#open_setup");
      check("s3 live の入力を選ぶ欄が出る (ブラウザのカメラではない)", await page.until(`${shown("#native_form")} && !${shown("#setup_form")}`, 8000));
      check("s3 live に見える機器が並ぶ", await page.until(`document.querySelectorAll("#ndev option").length > 0`, 15000));
      const r = await page.eval(`fetch("api/input").then((x) => x.json()).then((j) => ({ how: j.how, file: j.file, n: (j.devices || []).length, sorted: (j.devices || []).every((d, i, a) => i === 0 || a[i - 1].rank >= d.rank) }))`);
      check("いま読んでいるもの (ファイル) とその理由が分かる", r.how === "given" && r.file === true);
      check("機器は良い順 (キャプチャボードが先、仮想カメラが後)", r.sorted);
      const bad = await page.eval(`fetch("api/input", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ video: "no such device (s3 check)" }) }).then((x) => x.status)`);
      check("知らない機器の名前は断る", bad === 400);
      // (that refusal was asked for: not a failed request of the page)
      await c.sleep(300);
      page.take(["request"]);
      await c.shot("input");
    },
  });
  // 「試合終了」 under `s3 live`: the program closes its open battle (`api/end_battle`), and the page
  // shows it ended
  const nativeState = `fetch("api/live", { cache: "no-store" }).then((r) => r.json())`;
  list.push({
    name: "native.end.ja.desk", url: "live.html?lang=ja", lang: "ja", ...dims("desk"), needsLive: true, ready: liveReady, settle: 700, press: false, tab: false,
    setup: async (page) => {
      await page.until(`document.body.classList.contains("viewing")`, 30000);
      // (a battle of a few seconds with nothing after it ends as no battle)
      await page.until(`${shown("#end_battle")} && ${nativeState}.then((s) => s.t_start != null && s.t - s.t_start > 15)`, 300000, 1000);
    },
    expect: { "s3 live が試合を読んでいるあいだは「試合終了」がある": shown("#end_battle") },
    after: async (page, c, check) => {
      const n = await page.eval(`${nativeState}.then((s) => s.battle.index)`);
      const bad = await page.eval(`fetch("api/end_battle", { method: "POST", body: "{}" }).then((x) => x.status)`);
      check("JSON でない「試合終了」の要求は断る", bad === 415);
      await c.sleep(300);
      page.take(["request"]);
      page.acceptDialogs = true;
      await page.press("#end_battle");
      page.acceptDialogs = false;
      check("「試合終了」で s3 live の試合が終わる", await page.until(`${nativeState}.then((s) => (s.history || []).some((h) => h.index === ${n} && h.finalized))`, 15000, 500));
      check("ページの一覧にも入り、「試合終了」は消える", await page.until(`!!document.querySelector("#history button[data-i]") && document.querySelector("#end_battle").hidden`, 10000));
      check("終えたことをノートで知らせる", await page.until(`/第${n}試合を「試合終了」で終えました/.test(${textOf("#notes")})`, 5000));
      await c.shot("ended");
    },
  });
  return list;
}
