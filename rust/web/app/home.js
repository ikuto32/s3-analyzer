// The first page: the four things a player comes for, and where each one stands in this browser
// (the last live session, the saved stream layout, the recordings read, the analysis kept).
import { startPage, pageUrl, dateTime, dateOnly, storageText } from "./shell.js";
import { $ } from "./dom.js";
import { t, tOr } from "./i18n.js";
import { loadLayout } from "./layout_store.js";
import * as store from "./store.js";

async function main() {
  await startPage({});
  document.title = tOr("app.name", document.title);
  for (const a of document.querySelectorAll("main a[data-page]")) a.href = pageUrl(a.dataset.page);
  // what is kept here (a browser without storage shows nothing: the pages work all the same)
  try {
    const sessions = await store.sessions();
    const last = sessions.find((s) => s.battles > 0);
    if (last) $("st_live").textContent = t("home.live.state", { at: dateTime(last.started), n: last.battles, w: last.wins, l: last.losses });
    const recs = (await store.recordings()).filter((r) => r.analysed);
    if (recs.length) $("st_review").textContent = t("home.review.state", { n: recs.length, b: recs.reduce((a, r) => a + ((r.summary && r.summary.battles) || 0), 0) });
    const kept = await store.get("kv", "insights");
    if (kept && kept.file) $("st_insights").textContent = t("home.insights.state", { date: dateOnly(kept.made), n: kept.battles });
    $("st_usage").textContent = await storageText("ab.privacy.usage", 50000);
  } catch (e) { /* no storage */ }
  try {
    if (await loadLayout()) $("st_stream").textContent = t("home.stream.state");
  } catch (e) { /* none saved */ }
}
main();
