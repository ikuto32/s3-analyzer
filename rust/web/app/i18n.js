// The page's texts by id in the display language: the message catalogs locales/<lang>.json, the
// same files the analysis core reads for its own texts (death advice, names).
// Japanese is built into the page as the fallback, and a missing id falls back to English, then
// Japanese. Placeholders are {name}. Static texts carry data-i18n="<id>" (and data-i18n-title).
import { early } from "./env.js";

const cats = new Map(); // lang -> {id: template}
let lang = "ja";
// the languages the site has no catalog for (asked for, answered 404); whether the texts of the
// language asked for could not be loaded (`textsMissing`)
const absent = new Set();
let missing = false;

async function fetchCatalog(code) {
  if (cats.has(code)) return cats.get(code);
  const url = new URL(`./locales/${encodeURIComponent(code)}.json`, import.meta.url).href;
  let c = null;
  // (asked for once more when no answer comes or the answer cannot be read: a catalog missed is a
  // page without its texts; a language the site does not have is not asked for again)
  for (let k = 0; k < 2 && !c; k++) {
    try {
      const r = await (k ? fetch(url, { cache: "no-cache" }) : early(url, { cache: "no-cache" }));
      if (r.ok) c = await r.json();
      else if (r.status === 404) { absent.add(code); break; }
    } catch (e) { /* once more */ }
  }
  cats.set(code, c);
  return c;
}

/// Load a language (and the fallbacks). Unknown languages fall back to Japanese.
export async function setLang(code) {
  const want = (code || "ja").toLowerCase();
  await Promise.all([fetchCatalog("ja"), fetchCatalog("en"), want === "ja" || want === "en" ? null : fetchCatalog(want)]);
  // (no catalog came at all: the page stays in the language its own texts are in, English where the
  // head script put the page's English texts in)
  lang = cats.get(want) ? want : cats.get("ja") ? "ja" : document.documentElement.lang === "en" ? "en" : "ja";
  // (a language the site does not have is shown in Japanese as it should be; one it has, or the
  // Japanese in its place, that did not come is texts missing)
  missing = !cats.get(lang) || (!cats.get(want) && !absent.has(want));
  document.documentElement.lang = lang;
  return lang;
}

export const currentLang = () => lang;
/// Whether the texts of the language asked for could not be loaded (the page keeps the ones it holds).
export const textsMissing = () => missing;

let langList = null;
/// The languages there are catalogs for (`locales/index.json`: `[{ code, name }]`; Japanese and
/// English when it cannot be read). Asked once per page.
export function languages() {
  if (!langList) {
    langList = early(new URL("./locales/index.json", import.meta.url).href, { cache: "no-cache" })
      .then((r) => (r.ok ? r.json() : null))
      .catch(() => null)
      .then((l) => (Array.isArray(l) && l.length ? l : [{ code: "ja", name: "日本語" }, { code: "en", name: "English" }]));
  }
  return langList;
}

/// The catalog JSON of the current language (for the analysis core, when it is not built in).
export function catalogJson() {
  const c = cats.get(lang);
  return c ? JSON.stringify(c) : "";
}

/// The text of `id` with its {placeholders} filled from `params`.
export function t(id, params) {
  const pick = c => (c && typeof c[id] === "string" ? c[id] : null);
  let s = pick(cats.get(lang)) ?? pick(cats.get("en")) ?? pick(cats.get("ja")) ?? id;
  if (params) s = s.replace(/\{(\w+)\}/g, (m, k) => (params[k] != null ? String(params[k]) : m));
  return s;
}

/// The text of `id`, or `other` when no catalog has it (none could be loaded).
export function tOr(id, other, params) {
  const s = t(id, params);
  return s === id ? other : s;
}

/// Put the current language's texts into the static elements: data-i18n (the text),
/// data-i18n-title, data-i18n-label (aria-label), data-i18n-alt. The pages hold the Japanese texts
/// already (`tools/pages.mjs` keeps them the catalog's): what is right as it stands is not written
/// again, so a page in Japanese is not laid out anew. A text no catalog has (none could be loaded)
/// leaves what the page holds: the built-in text stays in place of a bare id.
export function localizeDom(root = document) {
  const put = (id, now, write) => { const s = t(id); if (s !== id && s !== now) write(s); };
  for (const el of root.querySelectorAll("[data-i18n]")) put(el.dataset.i18n, el.textContent, (s) => { el.textContent = s; });
  for (const el of root.querySelectorAll("[data-i18n-title]")) put(el.dataset.i18nTitle, el.title, (s) => { el.title = s; });
  for (const el of root.querySelectorAll("[data-i18n-label]")) put(el.dataset.i18nLabel, el.getAttribute("aria-label"), (s) => el.setAttribute("aria-label", s));
  for (const el of root.querySelectorAll("[data-i18n-alt]")) put(el.dataset.i18nAlt, el.alt, (s) => { el.alt = s; });
  const title = root.querySelector ? root.querySelector("title[data-i18n]") : null;
  if (title) document.title = title.textContent;
}
