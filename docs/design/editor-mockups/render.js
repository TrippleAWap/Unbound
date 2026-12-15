// Minimal static renderer for the mockup pages: runs each page's
// `renderVals()` once and expands {{holes}}, <sc-for> and <sc-if>.
class DCLogic {
  constructor() { this.props = {}; this.state = {}; }
  setState(s) { Object.assign(this.state, s); }
}

document.addEventListener('DOMContentLoaded', () => {
  const src = document.querySelector('script[data-dc-script]').textContent;
  const Component = new Function('DCLogic', src + '\nreturn Component;')(DCLogic);
  const vals = new Component().renderVals() || {};

  const root = document.querySelector('x-dc');
  root.style.display = 'contents';
  const helmet = root.querySelector('helmet');
  if (helmet) { [...helmet.children].forEach((c) => document.head.appendChild(c)); helmet.remove(); }

  const HOLE = /\{\{\s*([^}]+?)\s*\}\}/g;
  const lookup = (path, scope) => {
    if (path === 'true') return true;
    if (path === 'false') return false;
    return path.split('.').reduce((v, k) => (v == null ? v : v[k]), scope);
  };
  const fill = (text, scope) => text.replace(HOLE, (_, p) => { const v = lookup(p, scope); return v == null ? '' : String(v); });
  const raw = (text, scope) => { const m = /^\{\{\s*([^}]+?)\s*\}\}$/.exec(text.trim()); return m ? lookup(m[1], scope) : text; };

  const walk = (node, scope) => {
    for (const child of [...node.childNodes]) {
      if (child.nodeType === Node.TEXT_NODE) { if (child.textContent.includes('{{')) child.textContent = fill(child.textContent, scope); continue; }
      if (child.nodeType !== Node.ELEMENT_NODE) continue;
      const tag = child.tagName.toLowerCase();
      if (tag === 'sc-for') {
        const list = raw(child.getAttribute('list'), scope) || [];
        const as = child.getAttribute('as');
        const frag = document.createDocumentFragment();
        list.forEach((item, i) => {
          const holder = document.createElement('div');
          holder.innerHTML = child.innerHTML;
          walk(holder, { ...scope, [as]: item, $index: i });
          frag.append(...holder.childNodes);
        });
        child.replaceWith(frag);
        continue;
      }
      if (tag === 'sc-if') {
        if (raw(child.getAttribute('value'), scope)) { walk(child, scope); child.replaceWith(...child.childNodes); } else child.remove();
        continue;
      }
      for (const a of [...child.attributes]) if (a.value.includes('{{')) a.value = fill(a.value, scope);
      walk(child, scope);
    }
  };
  walk(root, vals);
  document.body.dataset.rendered = '1';
});
