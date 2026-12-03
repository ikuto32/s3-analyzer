// The pages of the browser app (rust/web/app/*.html) are plain files, served as they are: what
// they repeat from elsewhere is written into them by this tool, and checked.
//
//   node tools/pages.mjs            write what is out of step into the pages
//   node tools/pages.mjs --check    say what is out of step and exit 1 (nothing is written)
//   [--root DIR]                    the project folder (default: the one this script is in)
//
// What is kept in step:
//   - the texts a page shows before its script has run: every element with `data-i18n="<id>"`
//     holds the Japanese catalog's text of that id (locales/ja.json), every `data-i18n-label` its
//     `aria-label`, the page's `<title>` its name. The script puts the same texts there again in
//     the display language (i18n.js `localizeDom`): a page whose built-in text differs shows the
//     old text first and moves when the catalog's text takes its place;
//   - a text that stands in the page in both languages (`data-ja="<id>"`, `data-en="<id>"`: the
//     line that says the texts could not be loaded), from the two catalogs;
//   - the same texts in English: a page with a top bar holds, in `<script type="application/json"
//     id="texts-en">`, the English catalog's text of every id it is marked with, and its name
//     (`title`). head.js puts them in while a page that will be in English is being read: that
//     page is drawn in English from the start (without them it showed its Japanese until the
//     catalogs came, and moved);
//   - the top bar, the same on every page that has one (index.html's is the one copied);
//   - the page's first script: `<script data-from="head.js">` holds head.js without its comment
//     lines (the text size and the first files asked for, before anything is drawn);
//   - the page's Content-Security-Policy: `<meta http-equiv="Content-Security-Policy">`, right
//     after the charset line, holds `POLICY` below with the hash of that first script as the page
//     holds it (the only script written into a page; any other, or an `on...=` handler, is told
//     as a problem: the policy would refuse it);
//   - the page's modules: between `<!-- modules ... -->` and `<!-- /modules -->` stands one
//     `<link rel="modulepreload">` for every module the page's script imports, directly or
//     through another module. Without the list the browser learns of a module only when it has
//     read the one that imports it: four to six rounds of asking, one after the other.
// `tools/ui_check.mjs` runs the check before it opens a browser.
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

/// The policy every page carries, as a <meta> so that it holds on any host (one that sends no
/// headers of the site's choosing too): what a page loads comes from the site itself, and nothing
/// on it can send the player's recordings or records anywhere else. A text from outside that
/// reached the page as markup could then neither run as a script nor call out. The one exception
/// is the review page, which may call stat.ink (`CALLS_OUT`): the player sends battles there with
/// their own API key when they press its button.
///   script-src   the site's own files, the one script written into the page (by its hash:
///                `headHash`), and WebAssembly (the analysis core)
///   style-src    'unsafe-inline': the panels write `style="..."` into their markup, and OBS puts a
///                browser source's custom CSS into the page as a <style> element
///   img-src, media-src   blob: a recording chosen from the disk, a picture of the capture
/// (Who may frame the page and where refusals are reported cannot be said in a <meta>.)
/// Pages that may call a site other than their own, and the sites.
export const CALLS_OUT = { "review.html": ["https://stat.ink"] };

export const POLICY = (headHash, page = "") => [
  "default-src 'self'",
  `script-src 'self' 'wasm-unsafe-eval' 'sha256-${headHash}'`,
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self' blob:",
  "media-src 'self' blob:",
  ["connect-src 'self'", ...(CALLS_OUT[page] || [])].join(" "),
  "worker-src 'self'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
].join("; ");

const escText = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const escAttr = (s) => escText(s).replace(/"/g, "&quot;");

/// The page with its built-in texts from the catalog `ja`; what cannot be done is added to `problems`.
function builtInTexts(html, ja, name, problems) {
  const text = (id) => {
    if (typeof ja[id] !== "string") { problems.push(`${name}: ${id} is not in locales/ja.json`); return null; }
    return ja[id];
  };
  let n = 0;
  let out = html.replace(/(<([a-zA-Z][a-zA-Z0-9]*)\b[^<>]*\bdata-i18n="([^"]+)"[^<>]*>)([^<]*)(<\/\2>)/g, (all, open, tag, id, old, close) => {
    n++;
    const s = text(id);
    return s == null ? all : open + escText(s) + close;
  });
  // (an element with other elements inside cannot hold a catalog text: localizeDom would wipe them)
  const marked = (html.match(/\bdata-i18n="/g) || []).length;
  if (marked !== n) problems.push(`${name}: ${marked - n} element(s) with data-i18n hold more than a text`);
  out = out.replace(/<[a-zA-Z][a-zA-Z0-9]*\b[^<>]*\bdata-i18n-label="([^"]+)"[^<>]*>/g, (tag, id) => {
    const s = text(id);
    if (s == null) return tag;
    const label = `aria-label="${escAttr(s)}"`;
    return /\baria-label="[^"]*"/.test(tag) ? tag.replace(/\baria-label="[^"]*"/, () => label) : tag.replace(/\bdata-i18n-label="/, () => `${label} data-i18n-label="`);
  });
  return out;
}

/// A text that stands in the page in both languages at once, whatever the page's language: an
/// element with `data-ja="<id>"` holds the Japanese catalog's text, one with `data-en="<id>"` the
/// English one's (the line that says the texts could not be loaded: no catalog is there to take
/// it from then, and no script writes into these elements).
function bothLanguages(html, cats, name, problems) {
  return html.replace(/(<([a-zA-Z][a-zA-Z0-9]*)\b[^<>]*\bdata-(ja|en)="([^"]+)"[^<>]*>)([^<]*)(<\/\2>)/g, (all, open, tag, lang, id, old, close) => {
    const s = cats[lang][id];
    if (typeof s !== "string") { problems.push(`${name}: ${id} is not in locales/${lang}.json`); return all; }
    return open + escText(s) + close;
  });
}

/// The English texts of the ids the page is marked with, and the page's name, as the JSON head.js
/// reads (`<` written as an escape: the text stands inside a script element).
function englishTexts(html, en, title, name, problems) {
  const ids = new Set();
  for (const m of html.matchAll(/\bdata-i18n(?:-label|-title|-alt)?="([^"]+)"/g)) ids.add(m[1]);
  const out = { title };
  for (const id of [...ids].sort()) {
    if (id === "title") problems.push(`${name}: an id named "title" cannot be told from the page's name`);
    else if (typeof en[id] !== "string") problems.push(`${name}: ${id} is not in locales/en.json`);
    else out[id] = en[id];
  }
  return JSON.stringify(out).replace(/</g, "\\u003c");
}

/// The page's own script (its `<script type="module" src>`), by its file name.
const entryOf = (html) => { const m = /<script type="module" src="\.\/([^"]+)"><\/script>/.exec(html); return m ? m[1] : null; };

/// The id of a page's name: what its script hands to `startPage({ title })` (none: the first page).
function titleId(app, html) {
  const entry = entryOf(html);
  if (!entry) return null;
  let js = "";
  try { js = fs.readFileSync(path.join(app, entry), "utf8"); } catch (e) { return null; }
  const t = /startPage\(\{[^}]*\btitle:\s*"([^"]+)"/.exec(js);
  return t ? t[1] : null;
}

/// Every module `entry` loads before it runs: what it imports, and what those import, in the order
/// they are met (the entry itself left out; modules loaded on demand and workers are not part of it).
function moduleGraph(app, entry, name, problems) {
  const seen = new Set([entry]), order = [], queue = [entry];
  while (queue.length) {
    const f = queue.shift();
    let js;
    try { js = fs.readFileSync(path.join(app, f), "utf8"); } catch (e) { problems.push(`${name}: ${f} is imported but not there`); continue; }
    // (comments out: an import written in one is none)
    js = js.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
    // import ... from "./x.js", import "./x.js", export { ... } from "./x.js", export * from "./x.js"
    for (const m of js.matchAll(/^\s*(?:import\s+(?:[\w$*{}\s,]+\s+from\s+)?|export\s+(?:\*|\{[^}]*\})\s*from\s*)["'](\.\/[^"']+)["']/gm)) {
      const dep = path.posix.normalize(path.posix.join(path.posix.dirname(f), m[1]));
      if (seen.has(dep)) continue;
      seen.add(dep);
      order.push(dep);
      queue.push(dep);
    }
  }
  return order;
}

const HEAD = /(<script data-from="head\.js">)([\s\S]*?)(<\/script>)/;
const CSP = /(<meta http-equiv="Content-Security-Policy" content=")[^"]*(">)/;
const TEXTS = /(<script type="application\/json" id="texts-en">)[\s\S]*?(<\/script>)/;
const MODULES = /(<!-- modules[^>]*-->\n)[\s\S]*?(<!-- \/modules -->)/;

export function pages(root, { check = false } = {}) {
  const app = path.join(root, "rust", "web", "app");
  const ja = JSON.parse(fs.readFileSync(path.join(app, "locales", "ja.json"), "utf8"));
  const en = JSON.parse(fs.readFileSync(path.join(app, "locales", "en.json"), "utf8"));
  const names = fs.readdirSync(app).filter((f) => f.endsWith(".html")).sort();
  const BAR = /<header class="appbar">[\s\S]*?<\/header>/;
  const master = BAR.exec(fs.readFileSync(path.join(app, "index.html"), "utf8").replace(/\r\n/g, "\n"));
  // (head.js without the lines that are comments: every page carries the script, its notes stay in the file)
  const head = fs.readFileSync(path.join(app, "head.js"), "utf8").replace(/\r\n/g, "\n").replace(/^[ \t]*\/\/.*\n/gm, "").trim();
  const problems = [], changed = [];
  for (const name of names) {
    const file = path.join(app, name);
    const raw = fs.readFileSync(file, "utf8");
    const crlf = raw.includes("\r\n");
    const before = raw.replace(/\r\n/g, "\n");
    let html = before;
    if (master && name !== "index.html" && BAR.test(html)) html = html.replace(BAR, () => master[0]);
    html = builtInTexts(html, ja, name, problems);
    html = bothLanguages(html, { ja, en }, name, problems);
    const id = titleId(app, html);
    const title = id && typeof ja[id] === "string" ? `${ja[id]} - ${ja["app.name"]}` : ja["app.name"];
    html = html.replace(/<title>[^<]*<\/title>/, () => `<title>${escText(title)}</title>`);
    // (the stream page has no top bar and follows its layout's language: it holds no English texts)
    const enTitle = id && typeof en[id] === "string" ? `${en[id]} - ${en["app.name"]}` : en["app.name"];
    if (TEXTS.test(html)) html = html.replace(TEXTS, (all, open, close) => open + englishTexts(html, en, enTitle, name, problems) + close);
    else if (BAR.test(html)) problems.push(`${name}: no <script type="application/json" id="texts-en"> before its head script`);
    if (HEAD.test(html)) html = html.replace(HEAD, (all, open, old, close) => `${open}\n${head}\n${close}`);
    else problems.push(`${name}: no <script data-from="head.js"> in its head`);
    // the policy: the head script by the hash of its text as the page holds it; nothing else in
    // the page may be a script of its own
    const inline = HEAD.exec(html);
    if (!CSP.test(html)) problems.push(`${name}: no <meta http-equiv="Content-Security-Policy" content=""> after its charset line`);
    else if (inline) {
      html = html.replace(CSP, (all, open, close) => open + POLICY(crypto.createHash("sha256").update(inline[2], "utf8").digest("base64"), name) + close);
      if (html.search(CSP) > html.search(/<script\b|<link\b/)) problems.push(`${name}: the policy stands after a script or a link: it must come first, after the charset line`);
    }
    for (const m of html.matchAll(/<script\b([^>]*)>/g)) {
      if (/\bsrc=/.test(m[1]) || /\bdata-from="head\.js"/.test(m[1]) || /\btype="application\/json"/.test(m[1])) continue;
      problems.push(`${name}: a script written into the page (<script${m[1]}>) that the policy would refuse`);
    }
    if (/<[a-zA-Z][^<>]*\son[a-z]+="/.test(html)) problems.push(`${name}: an on...= handler in the markup that the policy would refuse`);
    const entry = entryOf(html);
    if (!entry) problems.push(`${name}: no <script type="module" src="./...">`);
    else if (MODULES.test(html)) html = html.replace(MODULES, (all, open, close) => open + moduleGraph(app, entry, name, problems).map((f) => `<link rel="modulepreload" href="./${f}">\n`).join("") + close);
    else problems.push(`${name}: no <!-- modules --> ... <!-- /modules --> in its head`);
    if (html === before) continue;
    changed.push(name);
    if (!check) fs.writeFileSync(file, crlf ? html.replace(/\n/g, "\r\n") : html);
  }
  return { changed, problems, pages: names.length };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const root = path.resolve(args.includes("--root") ? args[args.indexOf("--root") + 1] : path.resolve(here, ".."));
  const check = args.includes("--check");
  const r = pages(root, { check });
  for (const p of r.problems) console.log(p);
  if (check) {
    for (const n of r.changed) console.log(`${n}: out of step with the catalog or the top bar (node tools/pages.mjs writes it)`);
    console.log(r.changed.length || r.problems.length ? `${r.changed.length} of ${r.pages} pages out of step` : `${r.pages} pages in step`);
  } else {
    console.log(r.changed.length ? `written: ${r.changed.join(", ")}` : `${r.pages} pages in step: nothing to write`);
  }
  process.exit(r.problems.length || (check && r.changed.length) ? 1 : 0);
}
