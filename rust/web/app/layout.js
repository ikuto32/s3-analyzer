// The stream stage: a 1920x1080 canvas (scaled to whatever size the OBS browser source has) with the
// game and the data panels placed by the saved layout (edited in layout.html, or in the OBS page
// itself). In three parts, so that a page loads the ones it uses: the layout itself
// (`layout_model.js`), the stage on the screen (`stage.js`) and where the layout is kept
// (`layout_store.js`).
export * from "./layout_model.js";
export * from "./stage.js";
export * from "./layout_store.js";
