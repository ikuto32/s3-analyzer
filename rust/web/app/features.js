// What the site has besides the analysis itself: the stage drawings (the map panel) and the
// position estimation. Both are switched off for now (`position::ENABLED` in rust/src/position):
// no site is built with them and the local hosts say they have neither. A built site's
// `data/manifest.json` names the groups it was built without ("without"); a local host (`s3 app`,
// `s3 live --http`) lists its data folder as it is (all of it) and says in its own answer
// (`api/host`) what its pages are to do without; a host that names nothing has everything (one
// built before the switch). The pages are made without what is not there (no map
// panel, no position work or notes, no credits for them), as if it had never been there; what
// they ship only for the positions (sw.js, pos_worker.js, vendor/ort) stays in the source.
// Works in pages and in workers.
import { manifest, host } from "./env.js";

/// `map`: the stage drawings (the map panel); `positions`: the networks that place the player on
/// the stage. Set by `loadFeatures` (startPage waits for it).
export const SITE = { map: true, positions: true };

let loading = null;
export function loadFeatures() {
  if (!loading) {
    loading = (async () => {
      // (`host()` asks nothing of a built site: its list says it is nothing but files)
      const [m, h] = await Promise.all([manifest(), host()]);
      const w = [...(m && Array.isArray(m.without) ? m.without : []), ...(h && Array.isArray(h.without) ? h.without : [])];
      SITE.map = !w.includes("stages");
      SITE.positions = !w.includes("positions");
      return SITE;
    })();
  }
  return loading;
}
