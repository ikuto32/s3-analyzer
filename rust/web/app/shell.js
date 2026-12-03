// What every page starts with: the display language, the top bar (the page a player is on marked,
// the language chooser), which pictures the site has. Small helpers the pages share.
import { setLang, t, tOr, localizeDom, currentLang, languages, textsMissing } from "./i18n.js";
import { loadIcons } from "./tags.js";
import { loadFeatures } from "./features.js";
import { appUrl } from "./env.js";
import { $, esc } from "./dom.js";

export const query = new URLSearchParams(location.search);

/// Small settings kept in this browser (`s3.<name>`); nothing is lost when storage is not allowed.
export const prefs = {
  get(k) { try { return localStorage.getItem("s3." + k); } catch (e) { return null; } },
  set(k, v) { try { localStorage.setItem("s3." + k, v); } catch (e) { /* private window */ } },
};

/// The language to show: the address's (`?lang=`, a link that fixes it), then `other` (the stream
/// layout's, for the pages that follow it), then the one chosen in this browser, then the browser's
/// own (Japanese for a Japanese browser, English otherwise).
function wantedLang(other) {
  return query.get("lang") || other || prefs.get("lang") || ((navigator.language || "ja").toLowerCase().startsWith("ja") ? "ja" : "en");
}

/// A page of the app by its file name, in the language this page was opened in.
export function pageUrl(rel) {
  const u = new URL(rel, appUrl("./"));
  if (query.get("lang")) u.searchParams.set("lang", query.get("lang"));
  return u.href;
}

/// The text sizes the top bar offers (the whole page grows, as with the browser's own zoom). The
/// first visit gets 115 %: 100 % was found too small.
const TEXT_SIZES = [{ v: 1, id: "s" }, { v: 1.15, id: "m" }, { v: 1.3, id: "l" }, { v: 1.5, id: "xl" }];
const DEFAULT_TEXT = 1.15;

/// The text size chosen in this browser (the pages' `--fs`).
export function textSize() {
  const v = parseFloat(prefs.get("textsize"));
  return TEXT_SIZES.some((x) => x.v === v) ? v : DEFAULT_TEXT;
}

/// Load the language and the site's list of pictures, fill the page's texts and the top bar.
/// Resolves to the language in use. `title`: the id of the page's name (the browser tab's title).
/// `onLang(code)`: the page changes its language itself (without loading again); `onTextSize(v)`:
/// the page redraws what measures itself (charts) after the text size changed.
export async function startPage({ lang, title, onLang, onTextSize } = {}) {
  // (the list of languages, for the top bar: asked for with the rest, not after it)
  languages();
  const [got, site] = await Promise.all([setLang(wantedLang(lang)), loadFeatures(), loadIcons()]);
  localizeDom();
  // (the texts could not be loaded: the page keeps the ones it holds, and its top bar says so in
  // both languages, with what to do: a line of its own, written into the page, `texts_failed`)
  const noTexts = document.getElementById("texts_failed");
  if (noTexts) noTexts.hidden = !textsMissing();
  // what the site was built without (the public site: no map, no positions) is not on the pages
  document.body.classList.toggle("no-map", !site.map);
  document.body.classList.toggle("no-positions", !site.positions);
  for (const el of document.querySelectorAll("[data-feature]")) el.hidden = !site[el.dataset.feature];
  pageTitle = title || null;
  nameTab();
  await topBar(onLang, onTextSize);
  return got;
}
let pageTitle = null;
/// The browser tab's name: the page's, after `first` when there is one (the recording on show).
/// The name the tab has stays when the texts could not be loaded.
export function nameTab(first) {
  if (pageTitle && t(pageTitle) !== pageTitle) document.title = `${first ? first + " - " : ""}${t(pageTitle)} - ${t("app.name")}`;
}

/// After a language change made in place: the page's own name and the top bar's choices again.
export function relabelShell() {
  nameTab();
  fillTextSizes();
}

function fillTextSizes() {
  const ts = $("textsize");
  if (!ts) return;
  const now = textSize();
  // (named 小 / 標準 / 大 / 特大; by their size when the texts could not be loaded)
  ts.innerHTML = TEXT_SIZES.map((x) => `<option value="${x.v}">${esc(tOr("nav.textsize." + x.id, Math.round(x.v * 100) + "%"))}</option>`).join("");
  ts.value = String(now);
}

async function topBar(onLang, onTextSize) {
  const bar = document.querySelector(".appbar");
  if (!bar) return;
  const here = document.body.dataset.page;
  for (const a of bar.querySelectorAll("a[data-page]")) {
    a.href = pageUrl(a.dataset.page);
    if (a.dataset.nav && a.dataset.nav === here) a.setAttribute("aria-current", "page");
  }
  // 「本文へ移動」, the Tab key's first stop: past the bar to the page's heading (the one on show:
  // the review page has one for its list and one for a recording), which takes the focus, so that
  // the next Tab goes on from there. A heading can take the focus for this only (a page without a
  // heading in sight: its main part). Without this script the link goes to `#main` by itself.
  const skip = bar.querySelector("a.skip");
  if (skip) skip.addEventListener("click", (ev) => {
    const main = document.querySelector("main");
    if (!main) return;
    const to = [...main.querySelectorAll("h1")].find((h) => h.getClientRects().length > 0) || main;
    ev.preventDefault();
    to.tabIndex = -1;
    to.addEventListener("blur", () => to.removeAttribute("tabindex"), { once: true });
    to.focus();
  });
  // The bar's height, for what stands or comes to rest under it (the layout editor's stage, a place
  // of the page jumped to: `--bar`). Measured whenever it changes: with the window's width, the
  // text size, and when its choices are filled in (a bar that then goes on to a second line was
  // measured too short before, and what stood under it stood behind it). In a narrow window the
  // bar goes up with the page (ui.css, under 720 px): it takes no room from what is jumped to, 0.
  const setBar = () => document.documentElement.style.setProperty("--bar", (getComputedStyle(bar).position === "sticky" ? Math.ceil(bar.getBoundingClientRect().height) : 0) + "px");
  setBar();
  if (typeof ResizeObserver === "undefined") window.addEventListener("resize", setBar);
  else new ResizeObserver(setBar).observe(bar);
  // (the window crossing that width may leave the bar as high as it was)
  if (window.matchMedia) window.matchMedia("(max-width: 720px)").addEventListener("change", setBar);
  // the text size: kept in this browser, applied at once (nothing is loaded again)
  const ts = $("textsize");
  if (ts) {
    fillTextSizes();
    ts.addEventListener("change", () => {
      const v = parseFloat(ts.value) || DEFAULT_TEXT;
      prefs.set("textsize", String(v));
      document.documentElement.style.setProperty("--fs", String(v));
      setBar();
      if (onTextSize) onTextSize(v);
    });
  }
  const sel = $("lang");
  if (!sel) return;
  sel.innerHTML = langOptions(await languages());
  sel.value = currentLang();
  sel.addEventListener("change", () => {
    prefs.set("lang", sel.value);
    const u = new URL(location.href);
    u.searchParams.delete("lang");
    // a page that keeps running (the live analysis) changes its texts in place
    if (onLang) { history.replaceState(null, "", u.href); onLang(sel.value); return; }
    location.replace(u.href);
  });
}

/// The languages offered (`locales/index.json`) as the options of a select.
export const langOptions = (list) => list.map((l) => `<option value="${esc(l.code)}">${esc(l.name)}</option>`).join("");

/// A date and time as the display language writes it.
export const dateTime = (ms) => (ms ? new Date(ms).toLocaleString(currentLang(), { dateStyle: "medium", timeStyle: "short" }) : "");
export const dateOnly = (ms) => (ms ? new Date(ms).toLocaleDateString(currentLang()) : "");

/// How much this site keeps in the browser, as the text `id` says it (`{mb}`), or "" when the browser
/// does not tell (or, with `min`, when it is that many bytes or less).
export async function storageText(id, min = null) {
  // (the pages that say it have the storage module already: the others do not load it)
  const u = await (await import("./store.js")).usage();
  return u && u.usage != null && (min == null || u.usage > min) ? t(id, { mb: (u.usage / 1e6).toFixed(1) }) : "";
}
