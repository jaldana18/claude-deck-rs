// Dibuja las pantallas del diseño sin conexión. No es código de la app: solo sirve para verlas y probarlas.
class DCLogic {
  constructor() { this.props = {}; this.state = {}; }
  setState(f) { this.state = { ...this.state, ...(typeof f === 'function' ? f(this.state) : f) }; pintar(); }
}
let comp, molde, caja, acciones = [];
const leer = (p, x) => p === 'true' ? true : p === 'false' ? false : p.split('.').reduce((a, k) => a == null ? a : a[k], x);
const seguro = (t) => String(t).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;');
function huecos(t, x) {
  t = t.replace(/\son([A-Z]\w+)="\{\{ ([\w.]+) \}\}"/g, (_, e, p) => ` data-al-${e.toLowerCase()}="${acciones.push(leer(p, x)) - 1}"`);
  return t.replace(/\{\{ ([\w.]+) \}\}/g, (_, p) => { const v = leer(p, x); return v == null ? '' : seguro(v); });
}
function armar(t, x) {
  let o = '';
  for (;;) {
    const m = t.match(/<sc-(for|if) [^>]*?"\{\{ ([\w.]+) \}\}"[^>]*>/);
    if (!m) return o + huecos(t, x);
    o += huecos(t.slice(0, m.index), x);
    const ini = m.index + m[0].length, re = new RegExp('<(/?)sc-' + m[1] + '[ >]', 'g');
    let n = 1, fin = ini, q; re.lastIndex = ini;
    while ((q = re.exec(t))) { n += q[1] ? -1 : 1; if (!n) { fin = q.index; break; } }
    const dentro = t.slice(ini, fin), v = leer(m[2], x);
    if (m[1] === 'if') { if (v) o += armar(dentro, x); }
    else { const como = m[0].match(/ as="(\w+)"/)[1]; for (const it of v) o += armar(dentro, { ...x, [como]: it }); }
    t = t.slice(fin + ('</sc-' + m[1] + '>').length);
  }
}
// Cambia solo lo distinto, para no reiniciar animaciones ni perder el foco.
function igualar(a, b) {
  if (a.nodeType !== b.nodeType || a.nodeName !== b.nodeName) return a.replaceWith(b.cloneNode(true));
  if (a.nodeType !== 1) { if (a.data !== b.data) a.data = b.data; return; }
  for (const t of [...a.attributes]) if (!b.hasAttribute(t.name)) a.removeAttribute(t.name);
  for (const t of b.attributes) if (a.getAttribute(t.name) !== t.value) a.setAttribute(t.name, t.value);
  const h = [...a.childNodes], k = [...b.childNodes];
  k.forEach((n, i) => h[i] ? igualar(h[i], n) : a.append(n.cloneNode(true)));
  h.slice(k.length).forEach((n) => n.remove());
}
function pintar() {
  acciones = [];
  const t = document.createElement('template');
  t.innerHTML = armar(molde, comp.renderVals());
  if (!caja.firstChild) caja.append(t.content);
  else { const n = document.createElement('div'); n.id = caja.id; n.append(t.content); igualar(caja, n); }
}
function iniciar(C) {
  molde = JSON.parse(document.getElementById('molde').textContent);
  caja = document.getElementById('pantalla');
  comp = new C();
  pintar();
  for (const e of ['click', 'pointerdown', 'keydown'])
    caja.addEventListener(e, (ev) => { const d = ev.target.closest(`[data-al-${e}]`); if (d) acciones[+d.getAttribute('data-al-' + e)]?.(ev); });
  comp.componentDidMount?.();
}
