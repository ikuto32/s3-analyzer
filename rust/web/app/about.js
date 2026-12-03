// The about page: how the data is handled, the credits (those of what this site has), how much the
// site keeps in this browser.
import { startPage, storageText } from "./shell.js";
import { $ } from "./dom.js";
import { iconsShown } from "./tags.js";

await startPage({ title: "ab.title" });
// the game's icons and the table that names them (Lean's data) are credited on a site that has
// them; one built without them says so
$("c_lean").hidden = !iconsShown();
$("noicons").hidden = iconsShown();
try {
  $("usage").textContent = await storageText("ab.privacy.usage");
} catch (e) { /* no storage here */ }
