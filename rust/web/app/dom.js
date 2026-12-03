// Writing the pages: an element by its id, text made safe to put in HTML, writes that touch the page
// only when what they write is new (the live pages draw several times a second: an element written
// again with the same contents would be laid out again for nothing), a file handed to the player.

/// An element by its id.
export const $ = (id) => document.getElementById(id);

const ENTITY = { "&": "&amp;", "<": "&lt;", ">": "&gt;", "\"": "&quot;", "'": "&#39;" };
/// Text (or a number) as HTML: in an element or in an attribute's quotes.
export const esc = (x) => String(x == null ? "" : x).replace(/[&<>"']/g, (c) => ENTITY[c]);

// what each element was last given through `setHtml`
const written = new WeakMap();
/// Put `html` into `el` unless it holds that already (from this function). Returns whether it wrote.
/// An element whose contents change otherwise (rows taken out, a line added) is told so by `forget`.
export function setHtml(el, html) {
  if (!el || written.get(el) === html) return false;
  el.innerHTML = html;
  written.set(el, html);
  return true;
}
/// `el`'s contents were changed by other means: the next `setHtml` writes.
export const forget = (el) => { if (el) written.delete(el); };

/// The text of `el` unless it is that already.
export function setText(el, text) {
  const s = String(text);
  if (!el || el.textContent === s) return false;
  el.textContent = s;
  return true;
}

// the inline style values last set through `setStyle`
const styled = new WeakMap();
/// An inline style property (`name`: "width", "--p", ...) unless it was given that value already.
export function setStyle(el, name, value) {
  if (!el) return false;
  const v = String(value);
  let m = styled.get(el);
  if (!m) { m = new Map(); styled.set(el, m); }
  if (m.get(name) === v) return false;
  m.set(name, v);
  el.style.setProperty(name, v);
  return true;
}

/// An attribute unless it has that value already.
export function setAttr(el, name, value) {
  if (!el || el.getAttribute(name) === value) return false;
  el.setAttribute(name, value);
  return true;
}

/// The element's whole class list unless it is that already.
export function setClass(el, cls) {
  if (!el || el.className === cls) return false;
  el.className = cls;
  return true;
}

/// Shown or hidden (the `hidden` attribute) unless it is so already.
export function setHidden(el, hidden) {
  if (!el || el.hidden === !!hidden) return false;
  el.hidden = !!hidden;
  return true;
}

/// Give the player a file to keep (a Blob or a File, saved by the browser under `name`).
export function saveAs(blob, name) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  // (a large recording may take a while to be written)
  setTimeout(() => URL.revokeObjectURL(a.href), 60000);
}
