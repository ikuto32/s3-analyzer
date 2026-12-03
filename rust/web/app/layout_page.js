// The stream layout editor's page: the stream stage scaled into the window with handles, and the
// editor's side (editor.js). The panels show what the capturing page (the OBS page, the live page)
// analyses right now, or a sample battle until one runs.
import { loadFeatures } from "./features.js";
import { startPage } from "./shell.js";
import { $ } from "./dom.js";
import { currentLang } from "./i18n.js";
import { render, rerender } from "./dashboard.js";
import { mountPanels, ALL } from "./panels.js";
import { normalize, presetLayout } from "./layout_model.js";
import { fitStage, fitText, mountStage } from "./stage.js";
import { loadLayout } from "./layout_store.js";
import { Subscriber } from "./link.js";
import { appUrl } from "./env.js";
import * as ed from "./editor.js";

async function main() {
  // (what the site has decides the presets and the panels: no map on the public site)
  await loadFeatures();
  const saved = await loadLayout({ address: true });
  const L = saved ? normalize(saved) : presetLayout("big");
  // (a new text size makes the side wider: the stage is fitted again)
  await startPage({ title: "nav.stream", onTextSize: () => { fitStage(); rerender(); } });
  const stage = $("stage");
  mountStage(L);
  const sub = new Subscriber();
  // (the language of the panels follows the layout's, which the editor sets: its page is drawn
  // again in it by `relabel`)
  await ed.startEditor(L, { remount: () => { const snap = $("snap").getAttribute("src"); mountPanels(stage, ALL); if (snap) $("snap").src = snap; } });
  fitStage();

  // the sample battle in the display language (sample/state_<lang>.json), else the Japanese one
  const samples = new Map();
  const getSample = async () => {
    const lang = currentLang();
    if (!samples.has(lang)) {
      let s = null;
      for (const f of lang === "ja" ? ["state.json"] : [`state_${lang}.json`, "state.json"]) {
        try { const r = await fetch(appUrl(`sample/${f}`)); if (r.ok) { s = await r.json(); break; } } catch (e) { /* next */ }
      }
      samples.set(lang, s || {});
    }
    return samples.get(lang);
  };
  // (a state already on show, the sample's or the capturing page's, is not drawn again: the editor
  // draws the stage again itself when it changes the layout)
  let drawn = null;
  const draw = (s) => { if (s === drawn) return; drawn = s; render(s); fitText(); };
  let lastAge = null;
  const loop = async () => {
    const { age, s } = await sub.latest();
    lastAge = age;
    if (s && s.timeline && age < 6000) {
      draw(s);
      ed.showLive(age, s.input, s.input_ok, false);
    } else {
      const smp = await getSample();
      if (smp && smp.timeline) draw(smp);
      ed.showLive(age, s && s.input, s && s.input_ok, true);
    }
    ed.checkFit();
    setTimeout(loop, 500);
  };
  loop();
  const sampleFrame = appUrl("sample/frame.jpg");
  let snapUrl = null;
  const frames = async () => {
    const blob = lastAge != null && lastAge < 6000 ? await sub.frame() : null;
    const img = $("snap");
    if (blob) {
      const u = URL.createObjectURL(blob);
      img.src = u;
      if (snapUrl) URL.revokeObjectURL(snapUrl);
      snapUrl = u;
    } else if (img.getAttribute("src") !== sampleFrame) {
      img.src = sampleFrame;
    }
    setTimeout(frames, 1000);
  };
  frames();
}
main();
