// The public repository on GitHub gets the files of `main`, never its history: the history stays
// on this computer (it was written while the repository was private, and what is public once
// cannot be taken back). Each publication is one commit on the local branch `public`, whose files
// are those of the published commit without the paths of `PRIVATE` below (notes and a tool that
// stay on this computer), and whose parent is the publication before it.
//
//   node tools/publish.mjs [COMMIT] [-m MESSAGE] [--push]
//   node tools/publish.mjs [COMMIT] --check      only the search of step 1
//
// COMMIT (default: main) is what gets published. Nothing in any working folder is touched: the
// commit is made from COMMIT's tree directly.
//   1. the tree, without the private paths, is searched for what must not be public (key-shaped
//      strings, mail addresses, recording names with a video id, the download of archives, files
//      under data/ other than the models and glyphs, files over 50 MiB): anything found stops the
//      publication and is listed
//   2. a commit with that tree is added to `public` (none when the tree is what `public` already
//      has). Its message is MESSAGE, or else the subjects of the commits of COMMIT since the one
//      published last; its last line names the published commit ("Published-from: <hash>")
//   3. with --push: `public` is sent to the branch `main` of the remote `public`
//      (https://github.com/ikuto32/s3-analyzer). Without it the command to do so is printed.
// The first run adds the remote and a pre-push hook that refuses to send anything else there
// (`git push public main` would publish the whole history).
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const REMOTE = "public";
const URL = "https://github.com/ikuto32/s3-analyzer.git";
const BRANCH = "public";
const MAX_FILE = 50 * 1024 * 1024;
// paths of main that are never published: private/ (notes taken out of the README: how the
// author's own archives are fetched, checks on other players' recordings) and the tool that
// fetches the archives
const PRIVATE = ["private", "tools/archives.py"];
// what a public tree must not hold, each with what it is
const PATTERNS = [
  ["a key or token", String.raw`(ghp_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{30,}|-----BEGIN [A-Z ]*PRIVATE KEY)`],
  ["a mail address", String.raw`[A-Za-z0-9._%+-]+@(gmail|yahoo|outlook|hotmail|icloud)\.[a-z.]+`],
  ["the download of archives", String.raw`yt-dlp|--cookies|archives_s3`],
  ["a recording's name with its video id", String.raw`\[[A-Za-z0-9_-]{11}\]\.(mp4|mkv|webm)|_[A-Za-z0-9_-]{11}\.json=|youtu\.be/[A-Za-z0-9_-]{11}|watch\?v=[A-Za-z0-9_-]{11}`],
];
const DATA_OK = /^data\/(models\/(hud|eval)\/|glyphs\/fonts(\.report)?\.json$)/;

function git(args, { input, allow = [0], env } = {}) {
  const r = spawnSync("git", args, { encoding: "utf8", input, env, maxBuffer: 1 << 28 });
  if (!allow.includes(r.status)) throw new Error(`git ${args.join(" ")}: ${(r.stderr || r.stdout || "").trim()}`);
  return { out: r.stdout.trim(), status: r.status };
}

function parse(argv) {
  const a = { commit: "main", message: null, push: false, check: false };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--push") a.push = true;
    else if (argv[i] === "--check") a.check = true;
    else if (argv[i] === "-m") a.message = argv[++i];
    else if (argv[i].startsWith("-")) throw new Error(`unknown option ${argv[i]}`);
    else a.commit = argv[i];
  }
  if (a.message === undefined) throw new Error("-m needs a message");
  return a;
}

/// The tree of the commit `source` without the PRIVATE paths (made in an index of its own).
function publicTree(source) {
  const index = path.join(os.tmpdir(), `s3_publish_${process.pid}.index`);
  const env = { ...process.env, GIT_INDEX_FILE: index };
  try {
    git(["read-tree", source], { env });
    git(["rm", "--cached", "-r", "-q", "--ignore-unmatch", "--", ...PRIVATE], { env });
    return git(["write-tree"], { env }).out;
  } finally {
    fs.rmSync(index, { force: true });
  }
}

/// What must not be public in the tree `commit`: lines "<what>: <path>[:<line>]".
function findings(commit) {
  const found = [];
  for (const [what, pattern] of PATTERNS) {
    const r = git(["grep", "-I", "-n", "-E", pattern, commit, "--", ".", ":!rust/Cargo.lock", ":!uv.lock", ":!tools/publish.mjs"], { allow: [0, 1] });
    for (const line of r.out.split("\n").filter(Boolean)) found.push(`${what}: ${line.slice(commit.length + 1, commit.length + 161)}`);
  }
  for (const line of git(["ls-tree", "-r", "-l", commit]).out.split("\n")) {
    const m = /^(\d+) (\w+) [0-9a-f]+\s+(\d+|-)\t(.*)$/.exec(line);
    if (!m) continue;
    const [, mode, type, size, file] = m;
    if (type !== "blob") found.push(`not a file (${type}): ${file}`);
    if (mode === "120000") found.push(`a link: ${file}`);
    if (Number(size) > MAX_FILE) found.push(`over 50 MiB: ${file}`);
    if (file.startsWith("data/") && !DATA_OK.test(file)) found.push(`data outside the models and glyphs: ${file}`);
    if (/(^|\/)(cookies\.txt|\.env[^/]*|[^/]*\.pem|id_rsa[^/]*)$/.test(file)) found.push(`a private file by its name: ${file}`);
  }
  return found;
}

/// The remote and the hook that keeps everything but `public` away from it.
function setUp() {
  const remotes = git(["remote"]).out.split("\n");
  if (!remotes.includes(REMOTE)) git(["remote", "add", REMOTE, URL]);
  git(["config", `remote.${REMOTE}.push`, `refs/heads/${BRANCH}:refs/heads/main`]);
  const hooks = path.resolve(git(["rev-parse", "--git-common-dir"]).out, "hooks");
  const hook = path.join(hooks, "pre-push");
  const text = `#!/bin/sh
# written by tools/publish.mjs: the remote "${REMOTE}" is a public repository. Only the branch
# "${BRANCH}" (the published files, without the history) may go there, as its branch "main".
[ "$1" = "${REMOTE}" ] || exit 0
while read local_ref local_sha remote_ref remote_sha; do
  if [ "$local_ref" != "refs/heads/${BRANCH}" ] || [ "$remote_ref" != "refs/heads/main" ]; then
    echo "refused: $local_ref -> ${REMOTE} $remote_ref. Only ${BRANCH} -> main goes to the public repository (node tools/publish.mjs --push)." >&2
    exit 1
  fi
done
exit 0
`;
  if (!fs.existsSync(hook)) { fs.mkdirSync(hooks, { recursive: true }); fs.writeFileSync(hook, text, { mode: 0o755 }); }
  else if (fs.readFileSync(hook, "utf8") !== text) throw new Error(`${hook} exists and is not this tool's: add its check there by hand, or remove the file`);
}

function main() {
  const a = parse(process.argv.slice(2));
  const source = git(["rev-parse", "--verify", `${a.commit}^{commit}`]).out;
  const tree = publicTree(source);
  const found = findings(tree);
  if (found.length) {
    console.error(`not published: ${found.length} thing(s) in ${a.commit} must not be public`);
    for (const f of found.slice(0, 40)) console.error(`  ${f}`);
    process.exit(1);
  }
  if (a.check) { console.log(`${a.commit} (${source.slice(0, 7)}): nothing found that must not be public`); return; }
  setUp();
  const last = git(["rev-parse", "--verify", "-q", `refs/heads/${BRANCH}`], { allow: [0, 1] }).out;
  let tip = last;
  if (last && git(["rev-parse", `${last}^{tree}`]).out === tree) {
    console.log(`${BRANCH} already has the files of ${a.commit} (${source.slice(0, 7)}): no new commit`);
  } else {
    let message = a.message;
    if (!message) {
      const from = last ? (/^Published-from: ([0-9a-f]{40})$/m.exec(git(["log", "-1", "--format=%B", last]).out) || [])[1] : null;
      if (!from) throw new Error("the first publication needs a message (-m)");
      const subjects = git(["log", "--reverse", "--format=- %s", `${from}..${source}`]).out;
      message = `Update\n\n${subjects}`;
    }
    const args = ["commit-tree", tree, "-F", "-"];
    if (last) args.push("-p", last);
    tip = git(args, { input: `${message.trim()}\n\nPublished-from: ${source}\n` }).out;
    git(["update-ref", `refs/heads/${BRANCH}`, tip, last || ""]);
    console.log(`${BRANCH}: ${tip.slice(0, 7)} holds the files of ${a.commit} (${source.slice(0, 7)})`);
  }
  if (a.push) {
    const r = spawnSync("git", ["push", REMOTE, `refs/heads/${BRANCH}:refs/heads/main`], { stdio: "inherit" });
    process.exit(r.status ?? 1);
  }
  console.log(`to send it: node tools/publish.mjs ${a.commit} --push`);
}

try { main(); } catch (e) { console.error(String(e.message || e)); process.exit(2); }
