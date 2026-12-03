// The page's analysis time line across capture tracks (clock.js): node rust/web/app/test/clock.mjs
import { Timeline } from "../clock.js";

const fails = [];
const ok = (c, m) => { if (!c) fails.push(m); };
const O = 1_700_000_000_000; // the page's time line starts here (ms since the epoch)

// a capture card: its own clock, 60 frames a second, the first one 0.3 s after the start
const c = new Timeline();
c.track(O);
let t = 0, prev = -1;
for (let i = 0; i < 360 * 60; i++) {
  t = c.at(1000 + i / 60, O + (0.3 + i / 60) * 1000);
  ok(t > prev, "the time line never goes back (track 1)");
  prev = t;
}
ok(Math.abs(t - 360.28) < 0.05, `track 1 ends near 360.3 s, got ${t}`);

// the card reopened 0.8 s later (another device or sound setting): its clock starts again at 0
c.track(O);
const first2 = c.at(0, O + 361.1 * 1000);
ok(Math.abs(first2 - 361.1) < 0.01, `the reopened card goes on at 361.1 s, got ${first2}`);
prev = first2;
for (let i = 1; i < 600; i++) {
  const v = c.at(i / 60, O + (361.1 + i / 60) * 1000);
  ok(v > prev, "the time line never goes back (track 2)");
  prev = v;
}

// frames read up to 2 s late (a busy worker) do not move the time line
for (let i = 600; i < 1200; i++) {
  const lag = (i % 120) / 60;
  const v = c.at(i / 60, O + (361.1 + i / 60 + lag) * 1000);
  ok(v > prev, "the time line never goes back (late frames)");
  ok(Math.abs(v - (361.1 + i / 60)) < 0.01, `late frames keep the card's timing, got ${v}`);
  prev = v;
}

// the card's clock jumps 100 s inside a track: anchored to the page's clock again
const j = c.at(1200 / 60 + 100, O + (361.1 + 1200 / 60) * 1000);
ok(Math.abs(j - 381.1) < 0.05, `a jump in the card's clock is re-anchored, got ${j}`);

// a recording: its own media time from 0; a second track goes on from the last time
const r = new Timeline();
r.track(null);
ok(r.at(5.0, 0) === 0, "a recording starts at 0");
ok(Math.abs(r.at(6.5, 0) - 1.5) < 1e-9, "a recording follows its own time");
r.track(null);
const r2 = r.at(0.0, 0);
ok(r2 > 1.5 && r2 < 1.6, `the next recording track goes on, got ${r2}`);

if (fails.length) {
  console.log("FAIL\n" + [...new Set(fails)].join("\n"));
  process.exit(1);
}
console.log("clock: all checks passed");
