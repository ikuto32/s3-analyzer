// The accuracy measurement of the README (「精度検証」) in one command: the three test recordings
// read by both readers side by side — the browser build (the page's code in Node,
// rust/web/app/test/analyze.mjs) and the native `s3 analyze` (its default reading: glyph matching ten times a second, as the
// browser build reads, since 2026-11-16; OCR twice a second before) — and then every
// reading compared with the player's stat.ink export (tools/accuracy.py; which player each icon at
// the top is, from tools/slot_players.py).
//
//   node tools/accuracy_run.mjs [--out DIR] [--readers browser,native] [--recordings KEY,KEY,KEY]
//                               [--sequential] [--no-read] [--compare DIR] [--slots FILE] [--s3 FILE]
//                               [--root DIR]
// (an option this does not know is an error)
//
// --out         where the readings, the logs and the summary go (default data/accuracy/<date-time>);
//               <out>/browser/<KEY>.json and <out>/native/<KEY>.json are the readings,
//               <out>/accuracy_<reader>.txt what tools/accuracy.py prints, <out>/summary.md the table
// --recordings  the recordings in video/, by the start of their names (default: the three test
//               sessions 2026_02_09, 2026_02_15, 2026_07_04: 119 battles, 110 of them matched with
//               stat.ink)
// --sequential  one reading after another, as the measurement was run before (for timing it)
// --no-read     only compare: the readings already in --out are used (after changing accuracy.py)
// --compare DIR an earlier run's folder: every value of every reading compared (tools/compare_runs.py)
//               and the accuracy tables side by side
// --slots       which player each top icon is (made by tools/slot_players.py the first time and
//               kept: default data/accuracy/slot_players.json); it depends on the recordings and the
//               stat.ink export only, not on the readers
// --s3          the native program (default rust/target/release/s3.exe)
// --root        the project folder whose readers are measured (default: the one this script is in)
//
// The readings do not depend on how many run at once: each splits its recording into a fixed
// number of time ranges (browser 12, native 8 workers), whether side by side or one after another.
// Everything runs below normal priority. The stat.ink export (data/statink) is only read.
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { lowPriority } from "./low_priority.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const VALUED = ["--out", "--readers", "--recordings", "--compare", "--slots", "--s3", "--root"], FLAGS = ["--sequential", "--no-read"];
const vals = {}, flags = new Set();
for (let i = 0; i < args.length; i++) {
  const a = args[i];
  if (FLAGS.includes(a)) flags.add(a);
  else if (VALUED.includes(a) && i + 1 < args.length && !args[i + 1].startsWith("--")) vals[a] = args[++i];
  else {
    // (a mistyped option would otherwise be left out without a word, and the measurement takes 50 minutes)
    console.error(`${VALUED.includes(a) ? `${a} needs a value` : `unknown option ${a}`}\nusage: node tools/accuracy_run.mjs [--out DIR] [--readers browser,native] [--recordings KEY,KEY,KEY] [--sequential] [--no-read] [--compare DIR] [--slots FILE] [--s3 FILE] [--root DIR]`);
    process.exit(2);
  }
}
const opt = (name, def) => (name in vals ? vals[name] : def);
const flag = (name) => flags.has(name);
const root = path.resolve(opt("--root", path.resolve(here, "..")));

/// The three hard sessions of the README's table (5 h 39 min, 4 h 43 min, 2 h 41 min).
export const TEST_SESSIONS = ["2026_02_09", "2026_02_15", "2026_07_04"];
/// Time ranges per recording: fixed, so a reading is the same however many run at once.
const BROWSER_RANGES = 12, NATIVE_JOBS = 8;

const stamp = () => new Date().toISOString().replace(/[-:]/g, "").replace("T", "_").slice(0, 15);
const python = () => {
  const venv = path.join(root, ".venv", process.platform === "win32" ? "Scripts/python.exe" : "bin/python");
  return fs.existsSync(venv) ? venv : "python";
};

/// A recording of video/ whose name starts with `key` (and a space): exactly one. By its real place
/// (video/ of a working copy is a link to the project's): the readings name their recording, and a
/// reading from another working copy then names the same file the same way.
function recording(key) {
  const dir = path.join(root, "video");
  const hits = fs.readdirSync(dir).filter((f) => f.startsWith(key + " ") && /\.(mp4|mkv|webm)$/i.test(f));
  if (hits.length !== 1) throw new Error(hits.length ? `several recordings start with ${key}: ${hits.join(", ")}` : `no recording in ${dir} starts with "${key} "`);
  return fs.realpathSync.native(path.join(dir, hits[0]));
}

/// Run a program; its output into `log`. Resolves with { code, seconds }.
function run(cmd, argv, { log, cwd = root, env = process.env } = {}) {
  return new Promise((resolve) => {
    const fd = log ? fs.openSync(log, "w") : "ignore";
    const t0 = Date.now();
    const p = spawn(cmd, argv, { cwd, env, stdio: ["ignore", fd, fd], windowsHide: true });
    p.on("error", (e) => { if (log) fs.appendFileSync(log, `\n${e.message}\n`); resolve({ code: -1, seconds: (Date.now() - t0) / 1000 }); });
    p.on("exit", (code) => { if (typeof fd === "number") fs.closeSync(fd); resolve({ code, seconds: (Date.now() - t0) / 1000 }); });
  });
}

/// The fields of tools/accuracy.py's table, as numbers: { field: [right, wrong, unread] } and the
/// icons' { group: { what: [n, exact, |d|, d, read, true] } }.
function table(json) {
  const t = JSON.parse(fs.readFileSync(json, "utf8")).total;
  return t;
}

const FIELDS = [
  ["rule", "ルール"], ["stage", "ステージ"], ["result", "勝敗"], ["knockout", "ノックアウト"],
  ["count_ours", "最終カウント 味方"], ["count_theirs", "最終カウント 相手"],
  ["sb_kill_or_assist", "スコアボード K+A"], ["sb_death", "スコアボード デス"], ["sb_special", "スコアボード SP"], ["sb_inked", "スコアボード 塗り"],
  ["sb_weapons", "スコアボード 8 人のブキ"],
  ["hud_kill", "試合中のキル"], ["hud_death", "試合中のデス"], ["hud_special", "試合中のスペシャル"], ["my_slot", "自分のアイコン"],
];

function pct(r, n) { return n ? `${((r / n) * 100).toFixed(1)} %` : "-"; }

function summary(out, readers, times, totalSeconds, sequential, compared, readSeconds) {
  const m = (s) => { const t = Math.round(s); return `${Math.floor(t / 60)} 分 ${t % 60} 秒`; };
  const lines = ["# 精度の測定", "", `${new Date().toISOString()}  ・  ${sequential ? "1 本ずつ順に" : "すべて同時に"}  ・  読み取り ${m(readSeconds)}、全体 ${m(totalSeconds)}`, ""];
  lines.push("## 読み取りにかかった時間", "", "| 読み取り | 録画 | 秒 | 結果 |", "|---|---|---|---|");
  for (const t of times) lines.push(`| ${t.reader} | ${t.key} | ${Math.round(t.seconds)} | ${t.code === 0 ? "ok" : `失敗 (終了コード ${t.code}、${path.relative(out, t.log)})`} |`);
  lines.push("");
  const tabs = {};
  for (const r of readers) { try { tabs[r] = table(path.join(out, `accuracy_${r}.json`)); } catch (e) { /* not made */ } }
  const rs = readers.filter((r) => tabs[r]);
  if (rs.length) {
    lines.push("## 項目ごとの正しく読めた割合(読めた中 / 全体)", "", `| 項目 | ${rs.map((r) => (r === "browser" ? "ブラウザ版" : "ネイティブ")).join(" | ")} |`, `|---|${rs.map(() => "---").join("|")}|`);
    lines.push(`| 試合 (stat.ink と対応 / 見つからない) | ${rs.map((r) => `${tabs[r].matched} / ${tabs[r].missed}`).join(" | ")} |`);
    for (const [k, label] of FIELDS) {
      if (!rs.some((r) => tabs[r].fields[k])) continue;
      lines.push(`| ${label} | ${rs.map((r) => { const f = tabs[r].fields[k]; if (!f) return "-"; const [ri, w, u] = f; return `${pct(ri, ri + w)} / ${pct(ri, ri + w + u)} (${ri}/${ri + w + u})`; }).join(" | ")} |`);
    }
    const g = { me: "自分のアイコン", ally: "味方 3 人", enemy: "相手 4 人" };
    for (const grp of ["me", "ally", "enemy"]) {
      for (const [what, label] of [["death", "デス"], ["special", "スペシャル"]]) {
        if (!rs.some((r) => tabs[r].fields.lamp && tabs[r].fields.lamp[grp] && tabs[r].fields.lamp[grp][what])) continue;
        lines.push(`| ${g[grp]}の${label}(1 人 1 試合がぴったり、かっこはずれの合計) | ${rs.map((r) => { const f = tabs[r].fields.lamp && tabs[r].fields.lamp[grp] && tabs[r].fields.lamp[grp][what]; return f ? `${pct(f[1], f[0])} (${f[2]})` : "-"; }).join(" | ")} |`);
      }
    }
    lines.push("");
  }
  if (compared.length) {
    lines.push("## 前の測定との比較", "");
    for (const c of compared) lines.push(`- ${c}`);
    lines.push("");
  }
  fs.writeFileSync(path.join(out, "summary.md"), lines.join("\n"));
}

async function main() {
  lowPriority();
  const t0 = Date.now();
  const out = path.resolve(root, opt("--out", path.join("data", "accuracy", stamp())));
  const readers = (opt("--readers", "browser,native")).split(",").map((s) => s.trim()).filter(Boolean);
  const keys = (opt("--recordings", TEST_SESSIONS.join(","))).split(",").map((s) => s.trim()).filter(Boolean);
  const sequential = flag("--sequential");
  const s3 = path.resolve(opt("--s3", path.join(root, "rust", "target", "release", process.platform === "win32" ? "s3.exe" : "s3")));
  const slots = path.resolve(root, opt("--slots", path.join("data", "accuracy", "slot_players.json")));
  fs.mkdirSync(path.join(out, "logs"), { recursive: true });
  const jobs = [];
  for (const key of keys) {
    const video = recording(key);
    for (const reader of readers) {
      fs.mkdirSync(path.join(out, reader), { recursive: true });
      const file = path.join(out, reader, `${key}.json`);
      const log = path.join(out, "logs", `${reader}_${key}.log`);
      if (reader === "browser") jobs.push({ reader, key, log, cmd: process.execPath, argv: [path.join(root, "rust/web/app/test/analyze.mjs"), video, "--out", file, "--jobs", String(BROWSER_RANGES)] });
      else if (reader === "native") jobs.push({ reader, key, log, cmd: s3, argv: ["analyze", video, "--out", file, "--jobs", String(NATIVE_JOBS), "--position-fps", "0"] });
      else throw new Error(`unknown reader ${reader} (browser, native)`);
    }
  }
  const times = [];
  if (flag("--no-read")) {
    // (the readings of an earlier run in this folder)
    for (const j of jobs) times.push({ reader: j.reader, key: j.key, log: j.log, code: fs.existsSync(path.join(out, j.reader, `${j.key}.json`)) ? 0 : -1, seconds: 0 });
    console.log(`comparing the readings in ${out}`);
  } else {
    console.log(`${jobs.length} readings ${sequential ? "one after another" : "side by side"} -> ${out}`);
    const one = async (j) => {
      const r = await run(j.cmd, j.argv, { log: j.log });
      times.push({ reader: j.reader, key: j.key, log: j.log, ...r });
      console.log(`  ${j.reader} ${j.key}: ${r.code === 0 ? "done" : `FAILED (exit ${r.code}, ${j.log})`} in ${Math.round(r.seconds)} s`);
    };
    if (sequential) { for (const j of jobs) await one(j); } else await Promise.all(jobs.map(one));
  }
  const readSeconds = (Date.now() - t0) / 1000;
  times.sort((a, b) => readers.indexOf(a.reader) - readers.indexOf(b.reader) || keys.indexOf(a.key) - keys.indexOf(b.key));

  // which player each icon is (kept: computed for battles not in the file yet)
  const py = python();
  const pyEnv = { ...process.env, PYTHONDONTWRITEBYTECODE: "1", PYTHONIOENCODING: "utf-8" };
  const firstOk = readers.find((r) => times.some((t) => t.reader === r && t.code === 0));
  if (firstOk) {
    fs.mkdirSync(path.dirname(slots), { recursive: true });
    const r = await run(py, [path.join(root, "tools", "slot_players.py"), path.join(out, firstOk), "--out", slots], { log: path.join(out, "logs", "slot_players.log"), env: pyEnv });
    if (r.code !== 0) console.log(`  slot_players.py failed (${path.join(out, "logs", "slot_players.log")}): the icons' players are not compared`);
  }
  for (const reader of readers) {
    if (!times.some((t) => t.reader === reader && t.code === 0)) continue;
    const txt = path.join(out, `accuracy_${reader}.txt`);
    const r = await run(py, [path.join(root, "tools", "accuracy.py"), path.join(out, reader), "--slots", slots, "--json", path.join(out, `accuracy_${reader}.json`)], { log: txt, env: pyEnv });
    console.log(`  accuracy.py ${reader}: ${r.code === 0 ? txt : `FAILED (${txt})`}`);
  }
  // against an earlier run: every value, and the tables
  const compared = [];
  const before = opt("--compare", null);
  if (before) {
    const b = path.resolve(root, before);
    for (const reader of readers) {
      if (!fs.existsSync(path.join(b, reader))) continue;
      const log = path.join(out, `compare_${reader}.txt`);
      const r = await run(py, [path.join(root, "tools", "compare_runs.py"), path.join(b, reader), path.join(out, reader)], { log, env: pyEnv });
      const last = fs.readFileSync(log, "utf8").trim().split("\n").pop();
      compared.push(`${reader}: ${last}${r.code === 0 ? "" : ` (${path.relative(out, log)})`}`);
      const A = path.join(b, `accuracy_${reader}.txt`), B = path.join(out, `accuracy_${reader}.txt`);
      if (fs.existsSync(A) && fs.existsSync(B)) {
        const strip = (f) => fs.readFileSync(f, "utf8").split("\n").map((l) => l.trimEnd());
        const a = strip(A), bb = strip(B);
        const diff = a.length === bb.length ? a.filter((l, i) => l !== bb[i]).length : Math.abs(a.length - bb.length) + 1;
        compared.push(`${reader}: tools/accuracy.py の表 ${diff ? `${diff} 行が違う` : "同じ"}`);
      }
    }
  }
  const total = (Date.now() - t0) / 1000;
  summary(out, readers, times, total, sequential, compared, readSeconds);
  const ms = (s) => { const t = Math.round(s); return `${Math.floor(t / 60)} min ${t % 60} s`; };
  console.log(`done in ${ms(total)} (reading ${ms(readSeconds)}): ${path.join(out, "summary.md")}`);
  for (const c of compared) console.log(`  ${c}`);
  process.exit(times.every((t) => t.code === 0) ? 0 : 1);
}

main().catch((e) => { console.error(e); process.exit(2); });
