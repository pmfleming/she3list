/* The body of a drive.js script: random but repeatable steps. SEED and STEPS
   are set before it. */
const R = window.REC, G = window.GARDEN, el = () => P.el; let x = SEED >>> 0;
const rnd = n => { x = (x + 0x6D2B79F5) | 0; let t = Math.imul(x ^ x >>> 15, 1 | x); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) % n; }, of = a => a[rnd(a.length)];
/* only what the panel itself calls in its handlers is written down as an act */
for (const n of ['say', 'go']) { const f = P[n]; P[n] = (...a) => { if (G.handling) R.put('a', n, ...a); const h = G.handling; G.handling = false; try { return f(...a); } finally { G.handling = h; } }; }
const all = s => [...el().querySelectorAll(s)].filter(n => n.getClientRects().length), scrim = () => el().querySelector('.scrim'), inside = n => !scrim() || !!n.closest('.scrim');
/* the kit does not redraw its bar after every change; what is compared is what it would draw */
const see = () => { P.repaint(); R.see(P); }, done = () => { R.advance(0); see(); };
const box = () => { const a = document.activeElement; return a && el().contains(a) && a.matches('input,textarea') ? a : null; };
const typed = b => { R.put('i', 'text', b.closest('[data-search]') ? 'search' : 'field', b.value, b.selectionStart, b.selectionEnd); b.dispatchEvent(new Event('input', { bubbles: true })); done(); };
const caret = (b, s, e) => { b.setSelectionRange(s, e); R.put('i', 'caret', s, e); done(); };
function press(k, m = '') {
  const t = document.activeElement && el().contains(document.activeElement) ? document.activeElement : el();
  R.put('i', 'key', k, m); const free = t.dispatchEvent(new KeyboardEvent('keydown', { key: k, altKey: m.includes('A'), ctrlKey: m.includes('C'), shiftKey: m.includes('S'), metaKey: m.includes('M'), bubbles: true, cancelable: true }));
  R.put('u', free ? 0 : 1); done(); const b = box(); if (!free || !b || /[ACM]/.test(m)) return;
  if (k.length === 1 || k === 'Enter' && b.matches('textarea')) { b.setRangeText(k === 'Enter' ? '\n' : k, b.selectionStart, b.selectionEnd, 'end'); typed(b); }
  else if (k === 'Backspace' && (b.selectionEnd > 0)) { b.setRangeText('', b.selectionStart === b.selectionEnd ? b.selectionStart - 1 : b.selectionStart, b.selectionEnd, 'end'); typed(b); }
  else if (k === 'ArrowLeft') { const s = Math.max(0, b.selectionStart - 1); caret(b, s, s); } else if (k === 'Home') caret(b, 0, b.value.length ? 1 : 0);
}
const PE = (n, e, x, y, o = {}) => n.dispatchEvent(new PointerEvent(e, { bubbles: true, cancelable: true, clientX: x, clientY: y, pointerId: 1, ...o }));
const click = n => { if (n.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true })), true) done(); };
function clicks() {
  const n = of(['cmd', 'cmd', 'tab', 'row', 'row', 'field', 'field', 'field', 'opt', 'search']);
  if (n === 'cmd') { const c = of(all('[data-key]').filter(b => !R.isTab(b) && !b.disabled && !b.closest('.way') && !b.matches('.status>.cmd') && inside(b))); if (!c) return; R.put('i', 'press', 'cmd', R.cmdId(c, el())); click(c); }
  if (n === 'tab') { const c = of(all('[data-tab]').filter(inside)); if (!c) return; R.put('i', 'press', 'tab', c.dataset.tab); click(c); }
  if (n === 'row') { const c = of(all('.item[data-row]').filter(inside)); if (!c) return; R.put('i', 'press', 'row', c.dataset.row); click(c.querySelector('.name')); }
  if (n === 'search') { const i = el().querySelector('[data-search] input'); if (!i || i.disabled || scrim()) return; R.put('i', 'search'); i.focus(); if (P.S.focus !== 'search') i.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));/* a page in the background gets none */ done(); }
  if (n === 'field' || n === 'opt') { const f = of(all('[data-field]').filter(inside)); if (!f) return; const t = f.dataset.field, id = f.dataset.id;
    const spots = { seg: '[data-v]:not([disabled])', reel: '[data-v]', num: '.num>.sym', ip: '[data-p]' }[t], s = spots && rnd(4) && of([...f.querySelectorAll(spots)]);
    R.put('i', 'press', 'field', id, !s ? '' : t === 'num' ? (s.matches('.up') ? '+' : '-') : t === 'ip' ? 'p' + s.dataset.p : 'v' + s.dataset.v);
    if (t === 'custom' || t === 'slider' && f.closest('.off-limits')) { R.log.pop(); return; }
    (s || f.querySelector('.nm')).dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true })); const b = f.isConnected && f.querySelector('input,textarea'), here = b && document.activeElement === b; done(); if (here) { const p = rnd(b.value.length + 1); caret(b, p, p); } }
}
function drags() {
  const n = of(all('[data-field=slider] .rail,.f-ipbits,.f-rg,[data-field=custom] .pic').filter(inside)); if (!n) return; const f = n.closest('[data-field]'), id = f.dataset.id, own = f.dataset.field === 'custom';
  const line = n.matches('.rail') ? n.querySelector('.slide') : n.matches('.f-rg') ? n.querySelector('.bar0') : n, r = line.getBoundingClientRect(), W = Math.round(r.width); if (Math.abs(W - r.width) > .001) throw Error('not a whole width: ' + r.width);
  const grip = () => { const x = (rnd(W + 40) >> 1) * 2 - 20,/* even: on 200 px an odd one lies just between two values, and floating point decides */ away = rnd(4) === 0 ? 61 + rnd(30) : rnd(20); return [x, r.left + x, rnd(2) ? r.top - away : r.bottom + away, away]; };
  let [x, cx, cy, away] = grip(); R.put('i', 'dstart', id, x, W, away, own ? 1 : 0); PE(n, 'pointerdown', cx, cy, { buttons: 1 }); done();
  for (let k = rnd(4); k > 0; k--) { if (rnd(9) === 0) { press('Escape'); if (!n.isConnected) break; } [x, cx, cy, away] = grip(); R.put('i', 'dmove', x, W, away, own ? 1 : 0); PE(n, 'pointermove', cx, cy, { buttons: 1 }); done(); }
  R.put('i', 'dend'); (n.isConnected ? PE(n, 'pointerup', cx, cy) : PE(el(), 'pointerup', cx, cy)); done(); if (rnd(2) && n.isConnected) { R.put('i', 'press', 'field', id, ''); click(own ? f.querySelector('.nm') : line); }
}
let ptr = 0;
function points() { const n = of([...all('[data-key]').filter(b => !b.closest('.way') && !b.matches('.status>.cmd') && !R.isTab(b)), ...all('.tabs button'), ...all('[data-field] .nm'), el()]); const f = n.closest('[data-field]'), b = n.closest('button');
  R.put('i', 'point', ...(n === el() ? ['off'] : b && R.isTab(b) ? ['tab', b.dataset.tab ?? '\u0001' + b.dataset.tip] : b ? ['cmd', R.cmdId(b, el())] : ['field', f.dataset.id])); PE(n, 'pointerover', ++ptr, 1); done(); }
/* what the kit's own hold() does; panels cannot call it */
const hold = () => { const S = P.S, i = S.focus === 'search' ? el().querySelector('[data-search] input') : S.edit && S.field?.querySelector('input,textarea'), was = i && document.activeElement === i; (i || el()).focus(); if (S.focus === 'search' && i && !was) i.setSelectionRange(i.value.length, i.value.length); else if (i && S.focus !== 'search' && S.field.dataset.fresh && !i.matches('textarea')) { i.select(); delete S.field.dataset.fresh; } };
const refresh = () => { P.repaint(); hold(); };
function acts() { const s = P.cfg.states.map(s => s.id), has = id => !!el().querySelector('[data-field][data-id="' + id + '"]'), no = () => { };
  const a = of([['go', of(s)], ['go', of(s)], ['go', 'back'], ['show', of(s)], ['say', 'News', of(['ok', 'say', 'err', 'why'])], ['settle', of(['', 'All well'])], ['set', 'idle', String(rnd(70))], ['put', 'lvl', 5 * rnd(20)], ['edit', of(['idle', 'name', 'mode']), 1], ['edit', of(['idle', 'auto']), 0], ['fold', rnd(2)], ['keep', of(['fan', 'soil'])], ['again'], ['prefs'], ['quiet'], ['forget'], ['save']]);
  if ((a[0] === 'set' || a[0] === 'put' || a[0] === 'edit') && !has(a[1])) return; if (a[0] === 'quiet') a[0] = 'again'; if ((a[0] === 'prefs' || a[0] === 'edit') && scrim()) return; if (a[0] === 'edit' && !all('[data-field][data-id="' + a[1] + '"]').length) return; if (a[0] === 'show' && (scrim() || a[1] === 'prefs')) return;
  R.put('i', 'act', ...a); if (a[0] === 'fold') P.fold(!!a[1]); else if (a[0] === 'edit') { P.edit(a[1], !!a[2]); refresh(); } else { P[a[0]](...a.slice(1)); if (a[0] !== 'say') refresh(); } done(); }
const K = ['ArrowDown', 'ArrowDown', 'ArrowDown', 'ArrowUp', 'ArrowUp', 'ArrowUp', 'ArrowLeft', 'ArrowRight', 'ArrowRight', 'Tab', 'Tab', 'Tab', 'Tab', 'Enter', 'Enter', 'Enter', 'Escape', 'Escape', ' ', 'Backspace', 'Delete', 'Home', 'End', 'PageDown', 'F1', 'F2', 'F3', 'F4', 'F5', 'F7', '1', '2', '5', '9', '0', '.', '/', 'l', 'm', 'a', 'p', 'z'];
R.see(P);
/* The original can leave an edit open while the marker is in the search (ENGINE.md, question 18). The crate leaves it. The trace ends before that step. */
for (let n = 0; n < STEPS; n++) { const w = rnd(100), mark = R.log.length;
  if (rnd(70) === 0) { const s = of(P.cfg.states).id; R.put('i', 'reset', s); P.reset(); P.show(s, true); el().focus(); done(); }
  if (P.S.focus === 'search' && rnd(3) === 0) press(of(['Escape', 'Escape', 'Backspace', 'ArrowDown', 'ArrowDown', 'l', 'm', 'a']));
  else if (w < 58) press(of(K), rnd(10) === 0 ? 'S' : ''); else if (w < 70) press(of(['a', 'b', 'c', 'd', 'g', 'h', 'k', 'l', 'n', 'o', 'q', 'r', 't', 'v', 'w', 'x', 'y', 'z', 'Enter', 'Delete', 'F5', '7']), 'A'); else if (w < 73) press(of(['s', 'u', 'Tab', 'Tab', 'Enter']), rnd(3) ? 'C' : 'CS'); else if (w < 74) press('m', 'M');
  else if (w < 82) clicks(); else if (w < 86) drags(); else if (w < 90) points(); else if (w < 97) { const t = of([1, 30, 79, 200, 400, 450, 500, 1000, 1000, 2600, 5000]); R.put('i', 'tick', t); R.advance(t); see(); } else acts();
  if (P.S.edit && P.S.focus === 'search') { R.log.length = mark; break; } }
out.push(R.dump());
