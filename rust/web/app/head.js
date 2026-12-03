// What every page does first, before anything is drawn. `tools/pages.mjs` writes this file into
// the head of each page (a script of the page itself runs while the page is still being read: a
// file of its own would have to be fetched first).
(function () {
  var q = new URLSearchParams(location.search);
  // the stream page and its editor had their place on the first page once: an OBS source that
  // still holds that address goes on working
  var old = q.get("layout");
  if ((old === "stream" || old === "edit") && /(^|\/)(index\.html)?$/.test(location.pathname)) {
    q.delete("layout");
    var rest = q.toString();
    location.replace((old === "stream" ? "./stream.html" : "./layout.html") + (rest ? "?" + rest : ""));
    return;
  }
  // the text size chosen in this browser (shell.js `textSize`)
  var lang = "";
  try {
    var z = +localStorage.getItem("s3.textsize");
    if (z > 0) document.documentElement.style.setProperty("--fs", String(z));
    lang = localStorage.getItem("s3.lang") || "";
  } catch (e) { /* no storage: the default size */ }
  // What the page's modules ask for as soon as they run is asked for now, while they are on their
  // way: the texts, the languages there are, the site's list of data files. `env.js` `early` hands
  // each answer to the module that asks (by address, once).
  var pre = self.__s3pre = {};
  var ask = function (rel) {
    try {
      var url = new URL(rel, location.href).href;
      pre[url] = fetch(url, { cache: "no-cache" });
      pre[url].catch(function () { /* the module asks again */ });
    } catch (e) { /* the module asks itself */ }
  };
  ask("./locales/ja.json");
  ask("./locales/en.json");
  ask("./locales/index.json");
  ask("./data/manifest.json");
  // (a language beyond the two built in: named in the address, or chosen here before)
  lang = (q.get("lang") || lang).toLowerCase();
  if (lang && lang !== "ja" && lang !== "en" && /^[a-z0-9-]{2,12}$/.test(lang)) ask("./locales/" + lang + ".json");
  // A page that will be in English gets its English texts while it is being read. The page holds
  // its own (`#texts-en`, written by `tools/pages.mjs` from the catalog), so the built-in Japanese
  // is never shown first and nothing moves when the catalogs come; the modules then find every
  // text as it should be. (The language is chosen as shell.js `wantedLang` chooses it. A page
  // without `#texts-en`, the stream page, follows its layout's language and is left alone.)
  var box = document.getElementById("texts-en");
  if (box && (lang || ((navigator.language || "ja").toLowerCase().indexOf("ja") === 0 ? "ja" : "en")) === "en") {
    try {
      var en = JSON.parse(box.textContent);
      var ATTRS = [["data-i18n-label", "aria-label"], ["data-i18n-title", "title"], ["data-i18n-alt", "alt"]];
      var put = function (el) {
        var id = el.getAttribute("data-i18n");
        if (id && typeof en[id] === "string" && el.textContent !== en[id]) el.textContent = en[id];
        for (var i = 0; i < ATTRS.length; i++) {
          id = el.getAttribute(ATTRS[i][0]);
          if (id && typeof en[id] === "string" && el.getAttribute(ATTRS[i][1]) !== en[id]) el.setAttribute(ATTRS[i][1], en[id]);
        }
      };
      // (an element is met before the text inside it has been read, and a text that comes in two
      // pieces is added to in place: the text is met too, each time)
      var met = function (node) {
        if (node.nodeType === 3) { if (node.parentNode && node.parentNode.nodeType === 1) put(node.parentNode); return; }
        if (node.nodeType !== 1) return;
        put(node);
        var inner = node.querySelectorAll("[data-i18n],[data-i18n-label],[data-i18n-title],[data-i18n-alt]");
        for (var i = 0; i < inner.length; i++) put(inner[i]);
      };
      document.documentElement.lang = "en";
      if (typeof en.title === "string") document.title = en.title;
      var reading = new MutationObserver(function (list) {
        for (var i = 0; i < list.length; i++) {
          if (list[i].type === "characterData") met(list[i].target);
          else for (var k = 0; k < list[i].addedNodes.length; k++) met(list[i].addedNodes[k]);
        }
      });
      reading.observe(document.documentElement, { childList: true, subtree: true, characterData: true });
      document.addEventListener("DOMContentLoaded", function () { reading.disconnect(); });
    } catch (e) { /* the modules put the texts in when the catalog is there */ }
  }
})();
