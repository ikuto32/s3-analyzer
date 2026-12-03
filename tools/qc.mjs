// The whole quality check of one commit, beside the development: the commit is checked out in a
// working copy of its own, built there, and checked there, while `main` in the project folder goes
// on being edited.
//
//   node tools/qc.mjs [COMMIT] [--accuracy] [--accuracy-compare DIR] [--jobs N] [--no-ui] [--no-tests] [--main DIR]
//   node tools/qc.mjs --watch [--branch main] [--interval 60] [--each] [--accuracy] [--jobs N]
//   node tools/qc.mjs link DIR | unlink DIR [--data] | clean
//
// COMMIT (default: what the project folder has checked out, i.e. the tip of main) is checked:
//   1. checked out (detached) in a working copy of qc's own: .claude/worktrees/qc-1 (qc-2, ... when
//      another check is using it). The copy is kept between checks, so its builds are incremental.
//   2. the large data linked into it from the project folder (tools/qc_links.mjs: junctions and
//      hard links, read only; what the checks write stays in the copy or in the report's folder)
//   3. built, with the steps of tools/build.mjs: s3.exe (cargo build --release), the wasm
//      (tools/build_wasm.mjs, which also fails when the wasm holds no vector code), the public site
//      (s3 site build --public -> dist)
//   4. checked, each a step of its own in the report:
//        cargo test --release --lib
//        cargo check --release --examples        the probe programs of rust/examples still compile
//        examples/demux_check on the test clips  the containers and codecs the review page reads
//        no warnings                             in the output of the builds and of the three above
//        node test/clock.mjs, test/tags.mjs      the page code's own tests
//        tools/locales.py check                  every text id used is in every catalog
//        tools/crate_licenses.mjs --check        the list of the core's libraries is the wasm build's
//        the tools' syntax                       tools/*.mjs, rust/web/app/test/*.mjs, tools/**/*.py
//        tools/battle_numbers.mjs                the test battle read by the browser build: its
//                                                numbers against tools/battle_numbers.json
//        tools/ui_check.mjs                      on several browsers, with `s3 app` and
//                                                `s3 live --http` started for their states
//      and with --accuracy the accuracy measurement (tools/accuracy_run.mjs: three recordings, two
//      readers, side by side). It fails when a count of right readings is lower than in the last
//      checked commit that has the numbers (an ancestor of this commit when one was measured):
//      which field, from what to what, is in the report.
//   5. reported in data/qc/<commit>/report.md (and report.json; the UI check's report and pictures
//      in ui/, the accuracy's in accuracy/, every step's output in logs/); data/qc/index.md lists
//      every commit checked. Findings are compared with the check of the commit's parent, when
//      there is one. A commit checked again gets a new report; the accuracy measurement of its
//      earlier check is kept (and shown as such) unless this check measures again.
// Nothing needs downloading (cargo --offline); everything runs below normal priority
// (S3_PRIORITY=normal in the environment: at normal priority, see tools/low_priority.mjs).
//
// --no-tests  only the builds and the UI check (none of the other checks of step 4)
// --no-ui     without the UI check
// --jobs N    browsers side by side in the UI check (default: tools/ui_check.mjs decides)
// --accuracy-compare DIR
//             with --accuracy: every value of every reading compared with an earlier measurement's
//             (its accuracy/ folder; tools/compare_runs.py), written into the accuracy summary
// --main DIR  the folder that holds the data, the working copies and the reports (default: the
//             repository's first working tree, wherever this is run from). A session working in
//             another working tree names that tree to keep a check of its own inside it.
// --watch     check each new tip of the branch in turn (polls `git rev-parse` every --interval
//             seconds; while one check runs, newer commits wait and only the newest is checked
//             next, unless --each). Uses fewer browsers (--jobs 3) unless told.
// link DIR    link the large data into another working copy (git worktree) of this repository
// unlink DIR  take every link out of a working copy, so that it can be deleted safely
//             (--data: only the links to the data, for a copy kept: its build keeps working)
// clean       delete qc's working copies (links first, checked to be gone)
//
// An option this does not know is an error (a mistyped --accuracy would otherwise be a check
// without it). Exits 1 when a step failed or something was found, 2 when it could not start.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { runBuild } from "./build.mjs";
import { lowPriority } from "./low_priority.mjs";
import { accuracyBase, accuracyFalls } from "./qc_accuracy.mjs";
import { applyLinks, findLinks, isLink, linkPlan, removeLink, removeStaleLinks, removeTree, trackedSet, unlinkAll, unlinkOwn } from "./qc_links.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const self = path.resolve(here, "..");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const USAGE = `usage: node tools/qc.mjs [COMMIT] [--accuracy] [--accuracy-compare DIR] [--jobs N] [--no-ui] [--no-tests] [--main DIR]
       node tools/qc.mjs --watch [--branch main] [--interval 60] [--each] [--accuracy] [--jobs N]
       node tools/qc.mjs link DIR | unlink DIR [--data] | clean`;
const FLAGS = ["--accuracy", "--no-ui", "--no-tests", "--watch", "--each", "--data"];
const VALUED = ["--jobs", "--branch", "--interval", "--accuracy-compare", "--main"];

/// The command line: { pos, flags, vals }. Anything it does not know stops the program.
function parseArgs(argv) {
  const pos = [], flags = new Set(), vals = {};
  const stop = (msg) => { console.error(`${msg}\n${USAGE}`); process.exit(2); };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (FLAGS.includes(a)) flags.add(a);
    else if (VALUED.includes(a)) {
      if (i + 1 >= argv.length || argv[i + 1].startsWith("--")) stop(`${a} needs a value`);
      vals[a] = argv[++i];
    } else if (a.startsWith("-")) stop(`unknown option ${a}`);
    else pos.push(a);
  }
  const want = pos[0] === "link" || pos[0] === "unlink" ? 2 : pos[0] === "clean" ? 1 : flags.has("--watch") ? 0 : 1;
  if (pos.length > want || ((pos[0] === "link" || pos[0] === "unlink") && pos.length < 2)) stop(pos.length > want ? `too many arguments: ${pos.slice(want).join(" ")}` : `${pos[0]} needs a folder`);
  if (flags.has("--data") && pos[0] !== "unlink") stop("--data goes with unlink DIR");
  return { pos, flags, vals };
}
const { pos, flags, vals } = parseArgs(process.argv.slice(2));
const opt = (name, def) => (name in vals ? vals[name] : def);
const flag = (name) => flags.has(name);

function git(dir, ...argv) {
  const r = spawnSync("git", ["-C", dir, ...argv], { encoding: "utf8", maxBuffer: 64 << 20 });
  if (r.status !== 0) throw new Error(`git ${argv.join(" ")}: ${(r.stderr || r.stdout).trim()}`);
  return r.stdout.trim();
}

/// The project folder: the repository's first working tree, where the large data lives; or the
/// working tree --main names (one of this repository's).
function mainFolder() {
  const trees = git(self, "worktree", "list", "--porcelain").split("\n").filter((l) => l.startsWith("worktree ")).map((l) => path.resolve(l.slice("worktree ".length)));
  const named = opt("--main", null);
  if (!named) return trees[0];
  const dir = path.resolve(named);
  if (!trees.some((t) => t.toLowerCase() === dir.toLowerCase())) throw new Error(`--main ${dir} is not a working tree of this repository (git worktree list)`);
  return dir;
}

const mmss = (s) => { const t = Math.round(s); return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`; };
/// A moment in this PC's own time (the reports are read here), to the minute.
const local = (iso) => {
  const d = new Date(iso), p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
};

/// Run a program; its output into `log` (after what is there, with `append`). Resolves with
/// { code, seconds }.
function run(cmd, argv, { cwd, log, env = process.env, append = false }) {
  return new Promise((resolve) => {
    const fd = fs.openSync(log, append ? "a" : "w");
    const t0 = Date.now();
    let ended = false;
    const end = (code, err) => {
      if (ended) return;
      ended = true;
      fs.closeSync(fd);
      if (err) fs.appendFileSync(log, `\n${err.message}\n`);
      resolve({ code, seconds: (Date.now() - t0) / 1000 });
    };
    const p = spawn(cmd, argv, { cwd, env, stdio: ["ignore", fd, fd], windowsHide: true });
    p.on("error", (e) => end(-1, e));
    p.on("exit", (code) => end(code == null ? -1 : code));
  });
}

const alive = (pid) => { try { process.kill(pid, 0); return true; } catch (e) { return e.code === "EPERM"; } };

/// A working copy for the check: the first of qc-1, qc-2, ... no other check holds. Returns
/// { dir, release() }.
function takeSlot(main) {
  const locks = path.join(main, "data", "qc");
  fs.mkdirSync(locks, { recursive: true });
  for (let n = 1; n <= 8; n++) {
    const lock = path.join(locks, `.lock-qc-${n}`);
    try {
      const pid = parseInt(fs.readFileSync(lock, "utf8"), 10);
      if (pid && pid !== process.pid && alive(pid)) continue;
    } catch (e) { /* free */ }
    fs.writeFileSync(lock, String(process.pid));
    return { dir: path.join(main, ".claude", "worktrees", `qc-${n}`), release: () => { try { fs.rmSync(lock); } catch (e) { /* gone */ } } };
  }
  throw new Error("eight checks are running already");
}

/// The working copy `dir` at `sha`, with the large data linked from `main`.
function checkout(main, dir, sha, log) {
  const tracked = trackedSet(main, sha);
  const plan = linkPlan(main, tracked);
  if (!fs.existsSync(path.join(dir, ".git"))) {
    if (fs.existsSync(dir) && fs.readdirSync(dir).length) throw new Error(`${dir} is in the way (not a working copy of this repository)`);
    git(main, "worktree", "prune");
    git(main, "worktree", "add", "--detach", dir, sha);
  } else {
    // links where the commit has files are taken out before git writes there
    removeStaleLinks(dir, plan, log, tracked);
    git(dir, "checkout", "--detach", "--force", sha);
  }
  const { links, skipped } = applyLinks(dir, plan, log);
  return { links: links.length, skipped };
}

/// The report folder of a commit checked before, emptied but for the entries `keep` names (the
/// folders the UI check's programs ran in may hold links: taken out, never followed).
function clearReport(out, keep) {
  if (!fs.existsSync(out)) return;
  for (const name of fs.readdirSync(out)) {
    if (keep.includes(name)) continue;
    const p = path.join(out, name);
    if (isLink(p)) removeLink(p);
    else if (fs.lstatSync(p).isDirectory()) removeTree(p);
    else fs.rmSync(p);
  }
}

function testCounts(log) {
  const t = { passed: 0, failed: 0, ignored: 0 };
  for (const m of fs.readFileSync(log, "utf8").matchAll(/test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored/g)) {
    t.passed += +m[1]; t.failed += +m[2]; t.ignored += +m[3];
  }
  return t;
}

/// The warnings the compiler wrote into the logs `names` (not cargo's count of them).
function warningsIn(logs, names) {
  const found = [];
  for (const n of names) {
    let text;
    try { text = fs.readFileSync(logs(n), "utf8"); } catch (e) { continue; }
    for (const m of text.matchAll(/^warning(?:\[[^\]]*\])?: (.*)$/gm)) if (!/generated \d+ warnings?/.test(m[1])) found.push(`${n}: ${m[1].trim()}`);
  }
  return found;
}

/// The recordings of the test clips that differ in container and codec (not the battles).
function formatClips(wt) {
  const dir = path.join(wt, "rust", "web", "app", "test", "clips");
  let names = [];
  try { names = fs.readdirSync(dir); } catch (e) { /* none */ }
  return names.filter((n) => /^(av1|h264|hevc|vp8|vp9)[^/\\]*\.(mp4|mkv|webm)$/i.test(n)).sort().map((n) => path.join(dir, n));
}

/// Which player each icon at the top is, for the accuracy measurement: one file for every check
/// and for the tools run by hand (until 2026-11-15 qc kept one of its own in data/qc: taken over).
function slotsFile(main) {
  const file = path.join(main, "data", "accuracy", "slot_players.json");
  const old = path.join(main, "data", "qc", "slot_players.json");
  if (!fs.existsSync(file) && fs.existsSync(old)) {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.copyFileSync(old, file);
  }
  return file;
}

const norm = (s) => String(s).replace(/127\.0\.0\.1:\d+/g, "127.0.0.1:*");
const findingKey = (p) => `${p.scenario}|${p.kind}|${norm(p.text)}`;

/// Check one commit; returns the report's summary.
async function check(main, commit, o) {
  const sha = git(main, "rev-parse", "--verify", `${commit}^{commit}`);
  const [, short, subject, author, date] = git(main, "log", "-1", "--format=%H%x00%h%x00%s%x00%an%x00%cI", sha).split("\0");
  const out = path.join(main, "data", "qc", short);
  // (the measurement of an earlier check of this commit took 50 minutes: it stays unless this
  // check measures again)
  const keptAccuracy = !o.accuracy && fs.existsSync(path.join(out, "accuracy", "summary.md"));
  clearReport(out, keptAccuracy ? ["accuracy"] : []);
  fs.mkdirSync(path.join(out, "logs"), { recursive: true });
  const logs = (n) => path.join(out, "logs", `${n}.log`);
  const steps = [];
  const t0 = Date.now();
  const say = (s) => console.log(`[${mmss((Date.now() - t0) / 1000)}] ${s}`);
  const slot = takeSlot(main);
  const wt = slot.dir;
  say(`${short} ${subject}: checking in ${wt}`);
  // one step of the report: one command or several (stopped at the first that fails), their
  // output in the step's log
  const step = async (name, what, cmds) => {
    const log = logs(name);
    const t = Date.now();
    let code = 0;
    fs.writeFileSync(log, "");
    for (const c of cmds) {
      if (cmds.length > 1) fs.appendFileSync(log, `$ ${path.basename(c.cmd)} ${c.argv.join(" ")}\n`);
      const r = await run(c.cmd, c.argv, { cwd: c.cwd, log, env: c.env, append: true });
      if (r.code !== 0) { code = r.code; break; }
    }
    const seconds = (Date.now() - t) / 1000;
    steps.push({ name, what, ok: code === 0, code, seconds });
    say(`${what}: ${code === 0 ? "ok" : `FAILED (exit ${code}, ${path.relative(main, log)})`} in ${mmss(seconds)}`);
    return code === 0;
  };
  const one = (name, what, cmd, argv, cwd, env) => step(name, what, [{ cmd, argv, cwd, env }]);
  const last = () => steps[steps.length - 1];
  let ui = null, tests = null, acc = null, accuracy = keptAccuracy ? { kept: true } : null;
  try {
    // 1-2. the commit in the working copy, the data linked
    const c0 = Date.now();
    const notes = [];
    const co = checkout(main, wt, sha, (m) => notes.push(m));
    fs.writeFileSync(logs("checkout"), [`${sha} in ${wt}`, `${co.links} links`, ...notes, ...(co.skipped.length ? [`not linked: ${co.skipped.join(", ")}`] : [])].join("\n") + "\n");
    steps.push({ name: "checkout", what: "取り出し (データはリンク)", ok: true, seconds: (Date.now() - c0) / 1000 });
    say(`checked out, ${co.links} links`);
    // 3. builds (tools/build.mjs): the native program and the wasm side by side, then the public site
    const { nativeOk, wasmOk, sitesOk } = await runBuild(wt, { offline: true, run: (s) => one(s.name, s.what, s.cmd, s.argv, s.cwd) });
    // 4. the checks: what compiles first, then the short ones, then the browsers
    const rust = path.join(wt, "rust");
    const venv = path.join(wt, ".venv", process.platform === "win32" ? "Scripts/python.exe" : "bin/python");
    const py = fs.existsSync(venv) ? venv : "python";
    const pyEnv = { ...process.env, PYTHONDONTWRITEBYTECODE: "1", PYTHONIOENCODING: "utf-8" };
    if (!o.noTests) {
      if (nativeOk) {
        await one("cargo_test", "テスト (cargo test --release --lib)", "cargo", ["test", "--release", "--lib", "--offline"], rust);
        tests = testCounts(logs("cargo_test"));
        last().detail = `${tests.passed} 成功、${tests.failed} 失敗、${tests.ignored} 無視`;
        await one("check_examples", "例のプログラム (cargo check --release --examples)", "cargo", ["check", "--release", "--examples", "--offline"], rust);
        const clips = formatClips(wt);
        if (clips.length) {
          await one("demux_check", `録画の入れ物の読み取り (examples/demux_check、テスト用の ${clips.length} 本)`, "cargo", ["run", "--release", "--offline", "--example", "demux_check", "--", ...clips], rust);
        } else {
          steps.push({ name: "demux_check", what: "録画の入れ物の読み取り (examples/demux_check)", ok: false, seconds: 0, detail: "rust/web/app/test/clips にテスト用の録画がない" });
          say("demux_check: FAILED (no test clips in rust/web/app/test/clips)");
        }
      }
      const warnings = warningsIn(logs, ["build_native", "build_wasm", "cargo_test", "check_examples", "demux_check"]);
      fs.writeFileSync(logs("warnings"), warnings.length ? warnings.join("\n") + "\n" : "no warnings\n");
      steps.push({ name: "warnings", what: "警告なし (ビルド・テスト・例の出力)", ok: !warnings.length, seconds: 0, detail: warnings.length ? `${warnings.length} 件: ${warnings.slice(0, 3).join(" / ")}${warnings.length > 3 ? " …" : ""}` : "" });
      say(`warnings: ${warnings.length ? `FAILED (${warnings.length}, ${path.relative(main, logs("warnings"))})` : "none"}`);
      const test = path.join(wt, "rust", "web", "app", "test");
      await step("node_tests", "Node のテスト (test/clock.mjs、test/tags.mjs)", ["clock.mjs", "tags.mjs"].map((f) => ({ cmd: process.execPath, argv: [path.join(test, f)], cwd: wt })));
      await one("locales", "文字の ID (tools/locales.py check)", py, ["-I", "tools/locales.py", "check"], wt, pyEnv);
      // (the list of the core's libraries the about page links to follows the wasm build's own)
      if (fs.existsSync(path.join(wt, "tools", "crate_licenses.mjs"))) await one("crate_licenses", "ライブラリの一覧 (tools/crate_licenses.mjs --check)", process.execPath, [path.join(wt, "tools", "crate_licenses.mjs"), "--check"], wt);
      const mjs = [path.join(wt, "tools"), test].flatMap((d) => fs.readdirSync(d).filter((f) => f.endsWith(".mjs")).sort().map((f) => path.join(d, f)));
      const pys = [path.join(wt, "tools"), path.join(wt, "tools", "stage3d")].flatMap((d) => (fs.existsSync(d) ? fs.readdirSync(d).filter((f) => f.endsWith(".py")).sort().map((f) => path.join(d, f)) : []));
      const parse = "import ast, sys\nfor f in sys.argv[1:]:\n    ast.parse(open(f, encoding='utf-8-sig').read(), f)\nprint(len(sys.argv) - 1, 'Python files parse')";
      await step("tools_syntax", `道具の構文 (.mjs ${mjs.length} 本、.py ${pys.length} 本)`, [
        ...mjs.map((f) => ({ cmd: process.execPath, argv: ["--check", f], cwd: wt })),
        { cmd: py, argv: ["-I", "-c", parse, ...pys], cwd: wt, env: pyEnv },
      ]);
      if (wasmOk) {
        // (a commit from before this check has no script of its own: this one reads its battle)
        const own = path.join(wt, "tools", "battle_numbers.mjs");
        await one("battle_numbers", "テスト用の試合の数字 (ブラウザ版の読み取り、tools/battle_numbers.json と同じか)", process.execPath, [fs.existsSync(own) ? own : path.join(here, "battle_numbers.mjs"), "--root", wt], wt);
      }
    }
    if (sitesOk && !o.noUi) {
      // the commit's own runner when it runs states side by side; else this one, with its states
      const own = path.join(wt, "tools", "ui_check.mjs");
      const ownParallel = fs.existsSync(own) && fs.readFileSync(own, "utf8").includes("--jobs");
      const runner = ownParallel ? own : path.join(here, "ui_check.mjs");
      const argv = [runner, "--out", path.join(out, "ui"), "--host", "auto", "--live", "auto", "--timings", path.join(main, "data", "qc", "ui_timings.json")];
      if (!ownParallel) argv.push("--root", wt, "--scenarios", path.join(wt, "tools", "ui_scenarios.mjs"));
      if (o.jobs) argv.push("--jobs", String(o.jobs));
      await one("ui_check", "画面の確認 (tools/ui_check.mjs)", process.execPath, argv, wt);
      try {
        const r = JSON.parse(fs.readFileSync(path.join(out, "ui", "report.json"), "utf8"));
        ui = { states: r.scenarios.length, problems: r.problems, once: r.once || [], jobs: r.meta.jobs || 1, seconds: r.meta.seconds };
        const s = last();
        s.ok = !ui.problems.length && s.code <= 1;
        s.detail = `${ui.states} 状態、ブラウザー ${ui.jobs} 個、見つかったこと ${ui.problems.length} 件${ui.once.length ? `(ほかに 1 回だけ出たこと ${ui.once.length} 件)` : ""}`;
      } catch (e) { /* the step's log says why */ }
    }
    if (o.accuracy && nativeOk && wasmOk) {
      const own = path.join(wt, "tools", "accuracy_run.mjs");
      const runner = fs.existsSync(own) ? own : path.join(here, "accuracy_run.mjs");
      const argv = [runner, "--out", path.join(out, "accuracy"), "--slots", slotsFile(main), "--root", wt];
      if (o.accuracyBefore) argv.push("--compare", path.resolve(o.accuracyBefore));
      const ok = await one("accuracy", "精度 (tools/accuracy_run.mjs: 録画 3 本 × 読み取り 2 通り)", process.execPath, argv, wt);
      // against the last measurement before this one: no count of right readings may be lower
      const base = accuracyBase(main, sha, short);
      accuracy = { base: base ? base.short : null, falls: [] };
      if (ok && base) {
        accuracy.falls = accuracyFalls(path.join(out, "accuracy"), base.dir);
        const s = last();
        if (accuracy.falls.length) {
          s.ok = false;
          s.detail = `${base.short} の測定より正しく読めた数が減った項目 ${accuracy.falls.length} 件`;
          for (const f of accuracy.falls) say(`  accuracy fell: ${f.what} ${f.from} -> ${f.to} (against ${base.short})`);
        } else s.detail = `${base.short} の測定から、正しく読めた数の減った項目なし`;
      } else if (ok) last().detail = "比べる前の測定がない";
    }
    try { acc = fs.readFileSync(path.join(out, "accuracy", "summary.md"), "utf8"); } catch (e) { /* not measured, or failed */ }
  } catch (e) {
    steps.push({ name: "error", what: "確認が止まった", ok: false, seconds: 0, detail: e.message });
    say(`stopped: ${e.message}`);
  } finally {
    // (the copy keeps no junction into the data between checks: linked again by the next one)
    try { unlinkOwn(wt); } catch (e) { say(`could not take the links out of ${wt}: ${e.message}`); }
    slot.release();
  }
  const seconds = (Date.now() - t0) / 1000;
  // against the check of the parent commit
  let parent = null, diff = null;
  try {
    const p = git(main, "rev-parse", "--short", `${sha}^`);
    const prev = JSON.parse(fs.readFileSync(path.join(main, "data", "qc", p, "report.json"), "utf8"));
    parent = p;
    if (ui && prev.ui) {
      const before = new Set(prev.ui.problems.map(findingKey)), now = new Set(ui.problems.map(findingKey));
      diff = { added: ui.problems.filter((x) => !before.has(findingKey(x))), gone: prev.ui.problems.filter((x) => !now.has(findingKey(x))) };
    }
  } catch (e) { /* no earlier check */ }
  const ok = steps.every((s) => s.ok);
  const report = { sha, short, subject, author, date, checked: new Date(t0).toISOString(), seconds: Math.round(seconds), worktree: wt, ok, steps, tests, ui, accuracy, parent, diff };
  fs.writeFileSync(path.join(out, "report.json"), JSON.stringify(report, null, 1));
  fs.writeFileSync(path.join(out, "report.md"), renderReport(report, acc));
  updateIndex(main, report);
  say(`${ok ? "all good" : "NOT all good"}: ${path.join(out, "report.md")} (${mmss(seconds)})`);
  return report;
}

function renderReport(r, acc) {
  const L = [`# 品質の確認 ${r.short}`, "", `${r.subject}`, "", `- コミット: ${r.sha}(${r.author}、${local(r.date)})`, `- 確認: ${local(r.checked)} から ${mmss(r.seconds)}、作業フォルダー ${r.worktree}`, `- 結果: ${r.ok ? "すべて通った" : "通らなかったものがある"}`, ""];
  L.push("| 段階 | 結果 | 時間 |", "|---|---|---|");
  for (const s of r.steps) L.push(`| ${s.what} | ${s.ok ? "○" : "×"}${s.detail ? " " + s.detail : ""} | ${mmss(s.seconds)} |`);
  L.push("");
  if (r.ui) {
    L.push(`## 画面の確認: 見つかったこと ${r.ui.problems.length} 件`, "", `詳しい報告と写真: [ui/report.md](ui/report.md)`, "");
    for (const p of r.ui.problems) L.push(`- [${p.scenario}] ${p.kind}: ${p.text}`);
    if (r.ui.problems.length) L.push("");
    if (r.ui.once && r.ui.once.length) {
      L.push(`### 1 回だけ出たこと: ${r.ui.once.length} 件(全部を同時に回したときと、もう一度回したときの片方だけ。負荷や時間の取り方で変わる)`, "");
      for (const p of r.ui.once) L.push(`- [${p.scenario}] ${p.kind}: ${p.text}(${p.when === "all" ? "全部を同時に回したときだけ" : "もう一度回したときだけ"})`);
      L.push("");
    }
  }
  if (r.diff) {
    L.push(`## 親のコミット ${r.parent} の確認との違い`, "");
    if (!r.diff.added.length && !r.diff.gone.length) L.push("見つかったことは同じ。", "");
    for (const p of r.diff.added) L.push(`- 新しく: [${p.scenario}] ${p.kind}: ${p.text}`);
    for (const p of r.diff.gone) L.push(`- 消えた: [${p.scenario}] ${p.kind}: ${p.text}`);
    if (r.diff.added.length || r.diff.gone.length) L.push("");
  }
  if (acc) {
    L.push(`## 精度${r.accuracy && r.accuracy.kept ? "(このコミットの前の確認で測ったもの。今回は測っていない)" : ""}`, "", "詳しい表: [accuracy/summary.md](accuracy/summary.md)、`accuracy/accuracy_*.txt`", "");
    if (r.accuracy && r.accuracy.falls && r.accuracy.falls.length) {
      L.push(`### ${r.accuracy.base} の測定より、正しく読めた数が減った項目`, "");
      for (const f of r.accuracy.falls) L.push(`- ${f.what}: ${f.from} → ${f.to}`);
      L.push("");
    }
    L.push(...acc.split("\n").slice(2), "");
  }
  L.push("各段階の出力: `logs/`");
  return L.join("\n") + "\n";
}

function updateIndex(main, r) {
  const dir = path.join(main, "data", "qc");
  const file = path.join(dir, "index.json");
  let all = [];
  try { all = JSON.parse(fs.readFileSync(file, "utf8")); } catch (e) { /* first */ }
  const row = {
    short: r.short, subject: r.subject, date: r.date, checked: r.checked, ok: r.ok, seconds: r.seconds, tests: r.tests, ui: r.ui ? r.ui.problems.length : null, states: r.ui ? r.ui.states : null,
    accuracy: !r.accuracy ? null : r.accuracy.kept ? "kept" : r.accuracy.falls.length ? "fell" : r.steps.some((s) => s.name === "accuracy" && !s.ok) ? "failed" : "measured",
    failed: r.steps.filter((s) => !s.ok).map((s) => s.name),
  };
  all = [row, ...all.filter((x) => x.short !== r.short)];
  fs.writeFileSync(file, JSON.stringify(all, null, 1));
  // (rows written before the column was there: by whether the commit's folder has a measurement)
  const measured = (x) => (x.accuracy !== undefined ? x.accuracy : fs.existsSync(path.join(dir, x.short, "accuracy", "summary.md")) ? "measured" : null);
  const cell = { measured: "○", fell: "× 減った項目あり", failed: "× 測れなかった", kept: "(前の確認の測定)" };
  const L = ["# 品質の確認の一覧", "", "| 確認した日時 | コミット | 件名 | 結果 | テスト | 画面の確認 | 精度 | 時間 |", "|---|---|---|---|---|---|---|---|"];
  for (const x of all) L.push(`| ${local(x.checked)} | [${x.short}](${x.short}/report.md) | ${x.subject.replace(/\|/g, "\\|")} | ${x.ok ? "○" : `× ${x.failed.join(", ")}`} | ${x.tests ? `${x.tests.passed} / 失敗 ${x.tests.failed}` : "-"} | ${x.ui == null ? "-" : `${x.states} 状態、${x.ui} 件`} | ${cell[measured(x)] || "-"} | ${mmss(x.seconds)} |`);
  fs.writeFileSync(path.join(dir, "index.md"), L.join("\n") + "\n");
}

async function watch(main, o) {
  const branch = opt("--branch", "main");
  const every = Math.max(10, parseInt(opt("--interval", "60"), 10)) * 1000;
  const done = new Set();
  try { for (const x of JSON.parse(fs.readFileSync(path.join(main, "data", "qc", "index.json"), "utf8"))) done.add(x.short); } catch (e) { /* none yet */ }
  let last = null;
  console.log(`watching ${branch} every ${every / 1000} s (Ctrl+C to stop)`);
  for (;;) {
    let tip;
    try { tip = git(main, "rev-parse", "--short", branch); } catch (e) { console.log(e.message); await sleep(every); continue; }
    if (tip !== last && !done.has(tip)) {
      // the commits since the last one checked, oldest first; only the newest unless --each
      let todo = [tip];
      if (flag("--each") && last) {
        try { todo = git(main, "rev-list", "--reverse", "--abbrev-commit", `${last}..${tip}`).split("\n").filter(Boolean).map((s) => git(main, "rev-parse", "--short", s)); } catch (e) { todo = [tip]; }
      }
      for (const c of todo) {
        if (done.has(c)) continue;
        await check(main, c, o).catch((e) => console.log(`check of ${c} stopped: ${e.message}`));
        done.add(c);
      }
    }
    last = tip;
    await sleep(every);
  }
}

async function main() {
  lowPriority();
  const main = mainFolder();
  const cmd = pos[0];
  if (cmd === "link" || cmd === "unlink") {
    const dir = path.resolve(pos[1]);
    if (path.resolve(dir).toLowerCase() === main.toLowerCase()) throw new Error("that is the project folder itself");
    if (cmd === "link") {
      const r = applyLinks(dir, linkPlan(main, trackedSet(dir)), console.log);
      console.log(`${r.links.length} links into ${dir}${r.skipped.length ? `; not linked (in the way): ${r.skipped.join(", ")}` : ""}`);
    } else if (flag("--data")) {
      // (only the links to the data: the builds' own links, the ONNX Runtime DLLs, stay)
      console.log(`${unlinkOwn(dir, console.log)} data links taken out of ${dir}`);
    } else {
      const left = unlinkAll(dir, console.log);
      console.log(left ? `${left} links are left in ${dir}` : `no links left in ${dir}: it can be deleted`);
      process.exit(left ? 1 : 0);
    }
    return;
  }
  if (cmd === "clean") {
    for (let n = 1; n <= 8; n++) {
      const dir = path.join(main, ".claude", "worktrees", `qc-${n}`);
      if (!fs.existsSync(dir)) continue;
      const lock = path.join(main, "data", "qc", `.lock-qc-${n}`);
      try { const pid = parseInt(fs.readFileSync(lock, "utf8"), 10); if (alive(pid)) { console.log(`${dir}: a check is using it (pid ${pid})`); continue; } } catch (e) { /* free */ }
      const links = findLinks(dir).length;
      removeTree(dir, () => {});
      console.log(`removed ${dir} (its ${links} links first)`);
    }
    git(main, "worktree", "prune");
    return;
  }
  const o = {
    accuracy: flag("--accuracy"), noUi: flag("--no-ui"), noTests: flag("--no-tests"),
    jobs: parseInt(opt("--jobs", flag("--watch") ? "3" : "0"), 10) || 0,
    accuracyBefore: opt("--accuracy-compare", null),
  };
  if (flag("--watch")) return watch(main, o);
  const commit = cmd || git(main, "rev-parse", "HEAD");
  const r = await check(main, commit, o);
  process.exit(r.ok ? 0 : 1);
}

main().catch((e) => { console.error(e.message || e); process.exit(2); });
