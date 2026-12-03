// The stream layout made whole (layout_model.js `normalize`) and carried as a code
// (layout_store.js): node rust/web/app/test/layout.mjs
// A layout reaches a page from the editor, from a file, from a code and from a page address: what is
// not of its kind must not get through, and a code must not unpack to more than a layout can be.
import { normalize, presetLayout, PRESETS, PANELS, STAGE_W, STAGE_H } from "../layout_model.js";
import { layoutCode, parseLayoutCode } from "../layout_store.js";
import { pack } from "../zip.js";

const fails = [];
const ok = (c, m) => { if (!c) fails.push(m); };
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// every preset is whole as it stands, and a layout made whole stays as it is
for (const p of PRESETS) {
  const l = presetLayout(p.key, { video: "Live Gamer EXTREME 3", audio: "HDMI/Line In", res: "max", sound: true });
  ok(same(normalize(l), l), `preset ${p.key}: normalize changes a whole layout`);
  ok(l.panels.length === PANELS.length, `preset ${p.key}: ${l.panels.length} panels, ${PANELS.length} kinds`);
  ok(l.panels.every((x) => x.x >= 0 && x.y >= 0 && x.x + x.w <= STAGE_W && x.y + x.h <= STAGE_H), `preset ${p.key}: a panel off the stage`);
  ok(l.preset === p.key && l.capture.video === "Live Gamer EXTREME 3" && l.capture.sound === true, `preset ${p.key}: preset or input lost`);
}

// what is not of its kind is left out
const odd = normalize({
  preset: { key: "big" }, bg: "<img>", lang: "../../x", text: "big",
  capture: { video: { toString: 1 }, audio: 7, res: "4k", sound: "yes", more: "x".repeat(10) },
  panels: [{ id: "score", x: -50, y: "top", w: 1e9, h: NaN, z: 99, a: -1, o: { title: "no", evil: true } }, { id: "<script>" }, { id: "score" }, null],
});
ok(odd.preset === null, "a preset that is not a known key");
ok(odd.bg === "dark" && odd.lang === "ja" && odd.text === 1, "background, language or text size not of their kind");
ok(same(odd.capture, {}), `an input not of its kind: ${JSON.stringify(odd.capture)}`);
ok(odd.panels.filter((p) => p.id === "score").length === 1 && odd.panels.every((p) => PANELS.some((i) => i.id === p.id)), "panels: unknown or twice");
const sc = odd.panels.find((p) => p.id === "score");
ok(sc.x === 0 && sc.y === 0 && sc.w === STAGE_W && sc.h === 300 && sc.z === 3 && sc.a === 0, `a panel's numbers out of range: ${JSON.stringify(sc)}`);
ok(Object.keys(sc.o).every((k) => typeof sc.o[k] === "boolean") && !("evil" in sc.o), "a panel's options not of their kind");
ok(same(normalize({ capture: { video: "x".repeat(201), audio: "", res: "720", sound: false } }).capture, { audio: "", res: "720", sound: false }), "an input: a name too long, an empty name, a size, the sound");
ok(same(normalize(null), normalize({})), "no layout at all");

// a layout as a code and back
const big = presetLayout("big", { video: "Test Capture", res: "1080", sound: false });
const code = await layoutCode(big);
ok(/^s3l1\.[A-Za-z0-9_-]+$/.test(code) && code.length < 2000, `a layout's code: ${code.length} characters`);
ok(same(await parseLayoutCode(code), big), "a layout does not come back from its code as it went in");
ok((await parseLayoutCode("s3l1.AAAA")) === null && (await parseLayoutCode("hello")) === null && (await parseLayoutCode("")) === null, "what is not a code");
// (a few kilobytes that unpack to 64 MB: refused, not unpacked whole)
const bomb = new Uint8Array(await (await pack(new Uint8Array(64 << 20), "deflate-raw")).arrayBuffer());
let s = "";
for (let i = 0; i < bomb.length; i += 0x8000) s += String.fromCharCode(...bomb.subarray(i, i + 0x8000));
const t0 = performance.now();
ok((await parseLayoutCode("s3l1." + btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, ""))) === null, "a code that unpacks to 64 MB is taken");
ok(performance.now() - t0 < 2000, "a code that unpacks to 64 MB is unpacked whole before it is refused");

if (fails.length) {
  for (const f of [...new Set(fails)]) console.error("FAIL: " + f);
  process.exit(1);
}
console.log("layout: all checks passed");
