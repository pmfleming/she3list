/* Runs before garden.js. Replaces the clock by one that only moves when told,
   and writes down what the panel draws, what the original engine does and
   what can be seen after every step. */
(() => {
const R = window.REC = { log: [], views: new Map(), last: {}, on: false };
/* ---- the clock ---- */
let now = 0, seq = 0; const timers = new Map();
const add = (f, ms, every) => { const id = ++seq; timers.set(id, { at: now + Math.max(0, ms || 0), f, every, id }); return id; };
window.setTimeout = (f, ms) => add(f, ms); window.setInterval = (f, ms) => add(f, ms, ms);
window.clearTimeout = window.clearInterval = id => { timers.delete(id); };
Date.now = () => now;
R.advance = ms => { const end = now + ms; for (;;) { let t = null; for (const x of timers.values()) if (x.at <= end && (!t || x.at < t.at || x.at === t.at && x.id < t.id)) t = x; if (!t) break; now = Math.max(now, t.at); if (t.every) t.at += t.every; else timers.delete(t.id); t.f(); } now = end; };
/* ---- writing ---- */
const q = s => String(s ?? '').replace(/\\/g, '\\\\').replace(/\|/g, '\\p').replace(/\n/g, '\\n').replace(/~/g, '\\t');
const row = (...a) => a.map(q).join('|');
const put = R.put = (...a) => R.log.push(row(...a));
const flags = o => Object.entries(o).filter(([, v]) => v).map(([k]) => k).join('');
const tipOf = n => n.getAttribute('title') || n.dataset.tip || '';
/* ---- a drawing as data, read from the panel's own markup before the engine touches it ---- */
const placeOf = R.placeOf = (b, el) => { if (b.closest('.scrim')) return 'Q'; if (b.closest('.status')) return 'B'; const i = b.closest('.item[data-row]'); if (i) return 'R:' + i.dataset.row; const p = b.closest('[data-page]'); if (p && el.querySelector('[data-tab="' + p.dataset.page + '"]')) return 'T:' + p.dataset.page; return b.closest('.lp') ? 'U' : 'P'; };
const cmdId = R.cmdId = (b, el) => b.dataset.key + '@' + placeOf(b, el);
const isTab = R.isTab = b => !!b.closest('.tabs');
const textOf = n => { const c = n.cloneNode(true); c.querySelectorAll('[data-count]').forEach(x => x.textContent = '\u0002'); const t = c.querySelector('[data-total]'); if (t) return '\u0003' + t.dataset.total + ' ' + t.dataset.noun; return c.textContent; };
const nameOf = f => f.querySelector('.nm')?.textContent || tipOf(f) || f.dataset.id;
function fieldLine(f, el) {
  const t = f.dataset.field, d = f.dataset, one = s => f.querySelector(s); let data = [];
  if (t === 'toggle') data = [one('.toggle').matches('.off') ? 0 : 1];
  else if (t === 'seg' || t === 'reel') { const ch = one('.ch'); data = [t === 'reel' ? 'R' : ch ? 'G' + ch.dataset.cols : 'L', one('[data-v].on')?.dataset.v ?? '\u0001', [...f.querySelectorAll('[data-v]')].map(o => o.dataset.v + ':' + (tipOf(o) || o.textContent).trim() + ':' + (o.disabled ? 1 : 0)).join(',')]; }
  else if (t === 'slider') data = [d.value, d.min, d.max, d.step, d.big || 0, d.stops || ''];
  else if (t === 'num') data = [d.value, d.min, d.max, d.step];
  else if (t === 'range') { const [a, b] = d.value.split('-'); data = [a, b, d.min, d.max, d.gap, d.act, d.stops]; }
  else if (t === 'ip') data = [d.value, d.act];
  else if (t === 'text') { const a = one('textarea'); data = [a ? a.defaultValue : one('input').defaultValue, a ? 1 : 0]; }
  else data = [d.value || '', /ud/.test(d.keys) ? 1 : 0, /lr/.test(d.keys) ? 1 : 0, d.said || '', d.act || 0];
  const own = t !== 'num' && t !== 'ip';
  return row('field', d.id, nameOf(f), { Q: 'Q' }[placeOf(f, el)] || placeOf(f, el), t, data.map(q).join('~'), t === 'num' ? one('.num .muted')?.textContent : d.unit, d.zero, d.fmt === 'plain' ? '' : d.fmt, d.help, d.rule,
    flags({ o: f.matches('.off-limits'), a: 'acts' in d, v: 'view' in d, s: 'secret' in d, f: 'first' in d, t: 'tells' in d, l: 'look' in d, b: own && f.matches('.bad'), m: f.matches('.mix'), g: f.matches('.saving') }),
    d.why, d.wait, f.matches('.fail') ? [1, d.fail, one('.want')?.dataset.v, d.theirs].map(q).join('~') : '', d.goto, d.does);
}
function viewOf(html, cfg, st) {
  const box = document.createElement('div'); box.innerHTML = html.trim(); const el = box.firstElementChild, all = s => [...el.querySelectorAll(s)], one = s => el.querySelector(s), out = [];
  const s = one('[data-search] input'), scrim = one('.scrim'), count = one('[data-count]'), b = one('.status'), f5 = b.querySelector('[data-key=F5]'), base = b.querySelector('.base');
  const nm = cfg.nomatch ? (typeof cfg.nomatch.home === 'function' ? cfg.nomatch.home() : cfg.nomatch.home) || cfg.states[0].id : '';
  out.push(row('view', el.matches('.solo') ? 'A' : el.matches('.wide') ? 'W' : el.matches('.shut') ? 'N' : 'O', one('.detail') ? 1 : 0, s ? [s.disabled ? 1 : 0, s.defaultValue].map(q).join('~') : '', one('.item.sel')?.dataset.row, one('.nosel') ? 1 : 0, one('[data-tab].on')?.dataset.tab,
    scrim ? [scrim.querySelector('[data-say]')?.dataset.say, scrim.dataset.esc || 'back', scrim.querySelector('[data-firm]')?.dataset.firm].map(q).join('~') : '', count ? [count.dataset.count, count.closest('.status') ? 1 : 0].join('~') : '', cfg.home ? cfg.home() : '', nm, st.startOn));
  let cuts = 0;
  for (const n of all('.cut,.item[data-row]')) { if (n.matches('.cut')) { cuts++; out.push(row('head', n.querySelector('[data-n]').dataset.n)); continue; } const d = n.dataset;
    out.push(row('row', d.row, n.querySelector('.t>.name:first-child').textContent.toLowerCase(), d.text ?? n.textContent.toLowerCase(), d.words, d.kind, flags({ q: n.matches('.quiet'), h: 'extra' in d, a: !cfg.shows || cfg.shows(n) }), d.gotoRow, d.enter, cuts)); }
  for (const f of all('[data-field]')) out.push(fieldLine(f, el));
  for (const c of all('[data-key]')) { if (isTab(c) || c.matches('.status>.cmd') || c.closest('.way')) continue; const d = c.dataset, F = c.closest('[data-field]'), hold = 'hold' in d, eye = d.key === 'V' && F?.querySelector('input'), t = c.querySelector('.toggle'), done = hold ? (d.done || '').split('|') : [d.done || '', ''];
    out.push(row('cmd', cmdId(c, el), d.key, tipOf(c), placeOf(c, el), 'f5' in d ? 'look' : 'gear' in d ? 'settings' : d.key === 'Esc' && !c.closest('.scrim') ? 'clear' : eye ? 'reveal:' + F.dataset.id : 'copy' in d ? 'copy' : '',
      flags({ a: c.disabled, p: 'primary' in d, d: 'direct' in d, E: 'onesc' in d, S: 'onspace' in d, h: hold || eye, o: hold && (d.flip ? d.held === '1' : t ? !t.matches('.off') : c.matches('.on')) || eye && F.querySelector('input').type !== 'password' }), d.why, done[0], done[1], d.goto, eye ? tipOf(c).replace('Show', 'Hide') : d.alt)); }
  for (const t of all('.tabs button')) { const d = t.dataset; out.push(row('tab', d.tab ?? '\u0001' + tipOf(t), tipOf(t), d.key, d.tab === undefined ? d.why : '', 'mark' in d ? 1 : 0, d.goto)); }
  out.push(row('bar', textOf(base), base.querySelector('[data-total],[data-rest]') ? 1 : 0, ['err', 'warn', 'busy'].find(c => b.classList.contains(c)) || '', flags({ h: b.matches('.holds'), r: b.matches('.runs'), t: !!b.querySelector('[data-told]'), o: 'own' in b.querySelector('.way').dataset, a: f5?.disabled }), f5?.dataset.why, f5?.dataset.goto));
  const key = out.join('\n'); let n = R.views.get(key); if (!n) { n = R.views.size + 1; R.views.set(key, n); }
  return n;
}
window.RECORD = cfg => {
  const id = s => s ? s.id : '';
  put('panel', cfg.nomatch?.state, cfg.refresh, cfg.states.some(s => s.id === 'log') ? 'log' : '', cfg.states.some(s => s.prefs) ? 'log' : '', cfg.states.some(s => s.prefs) ? 'only' : '', flags({ r: cfg.ranked, s: cfg.single, t: cfg.stays, h: cfg.shows }), cfg.retry || 'R', cfg.title);
  for (const s of cfg.states) {
    let over = ''; if (s.bar) { const d = document.createElement('div'); d.innerHTML = s.bar(); const b = d.firstElementChild; over = [b.querySelector('.base').textContent, ['busy', 'warn'].find(c => b.classList.contains(c)) || 'err', b.querySelector('[data-key=F5]')?.dataset.goto].map(q).join('~'); }
    put('state', s.id, flags({ p: s.prefs, s: s.service, a: s.alone, y: s.stay, n: s.any, i: s.search }), over);
    const html = s.html; s.html = () => { const h = html(); put('s', s.id, viewOf(h, cfg, s)); return h; };
  }
};
/* ---- what the original tells its panel ---- */
for (const e of ['row', 'tab', 'save', 'command', 'cancel', 'discard', 'invalid', 'refused', 'dropped', 'theirs', 'timeout', 'sift', 'drag', 'check', 'state', 'start', 'edit', 'key']) document.addEventListener('mat:' + e, ev => { const d = ev.detail;
  if (e === 'refused' && (d.button.closest('.tabs') || d.button.closest('.status'))) return;
  const say = { row: () => d.id, tab: () => d.id, save: () => d.id + '=' + d.value, command: () => d.key + (d.button && 'hold' in d.button.dataset ? ':' + (R.held(d.button) ? 1 : 0) : ''), refused: () => d.button.dataset.key, sift: () => d.n, drag: () => d.id + ':' + (d.first ? 1 : 0), state: () => d.id + '<' + (d.was ?? d.id), key: () => d.id + ':' + d.key }[e] || (() => d.id || '');
  const l = row('e', e === 'edit' ? 'start' : e, say()); if (e === 'discard' && R.log[R.log.length - 1] === l) return; R.log.push(l); }, true);
R.held = b => { const t = b.querySelector('.toggle'); return t ? !t.matches('.off') : b.matches('.on'); };
/* ---- what can be seen ---- */
const whole = n => { if (n.nodeType === 3) return n.nodeValue; if (n.fittedWhole !== undefined && n.textContent === n.fittedPart) return n.fittedWhole; return [...n.childNodes].map(whole).join(''); };
const val = f => { const t = f.dataset.field; return t === 'toggle' ? !f.querySelector('.toggle').classList.contains('off') : t === 'seg' || t === 'reel' ? f.querySelector('[data-v].on')?.dataset.v ?? '\u0001' : t === 'text' ? f.querySelector('input,textarea').value : f.dataset.value; };
R.look = P => { const el = P.el, S = P.S, o = {}, one = s => el.querySelector(s), i = one('[data-search] input'), b = one('.status'), nowEl = b.querySelector('.now'), base = b.querySelector('.base'), f5 = b.querySelector('[data-key=F5]');
  o.st = S.state; o.at = S.focus[0] + (S.focus === 'field' ? (S.field ? S.field.dataset.id : '-') + (S.edit ? '*' : '') : ''); o.shut = el.matches('.shut') ? 1 : 0; o.sel = one('.item.sel')?.dataset.row ?? '-';
  o.rows = [...el.querySelectorAll('.item[data-row]')].filter(r => !r.hidden).map(r => r.dataset.row).join(); o.tab = one('[data-tab].on')?.dataset.tab ?? '-'; o.q = i ? i.value : '-';
  const box = S.focus === 'search' ? i : S.focus === 'field' && S.edit ? S.field?.querySelector('input,textarea') : null; o.caret = box && document.activeElement === box ? box.selectionStart + '-' + box.selectionEnd : '-';
  for (const f of el.querySelectorAll('[data-field]')) o['v.' + f.dataset.id + (f.closest('.scrim') ? '?' : '')] = val(f) + '/' + flags({ b: f.matches('.bad'), x: f.matches('.fail'), g: f.matches('.saving'), m: f.matches('.mix') });
  const rest = !base.hidden; o.bar = whole(rest ? base : nowEl); o.tone = rest ? (b.matches('.svc') ? 'svc' : ['err', 'warn', 'busy'].find(c => b.classList.contains(c)) || '') : nowEl.className.replace('msg now', '').trim().replace('say', '');
  o.keys = [...b.querySelectorAll('.hints .k')].map(k => k.querySelector('kbd').textContent + ' ' + (k.querySelector('span')?.textContent || '')).join(',').replace(/ (?=,|$)/g, ''); o.way = [...b.querySelectorAll('.way .k span')].map(x => x.textContent).join();
  o.f5 = f5 ? (f5.disabled ? 'off' : 'on') + ' ' + (f5.dataset.goto || '') : '-'; o.lit = el.matches('.alt') ? 1 : 0; o.marks = [...el.querySelectorAll('[data-tab]')].filter(t => t.querySelector('em.er')).map(t => t.dataset.tab).join();
  o.held = [...el.querySelectorAll('[data-hold]')].map(c => c.dataset.key + (R.held(c) ? 1 : 0)).join(); o.heads = [...el.querySelectorAll('.lp .cut')].map(c => c.hidden ? '-' : c.querySelector('[data-n]').textContent).join();
  o.left = one('[data-count]')?.textContent ?? '-';
  return o; };
R.see = P => { const o = R.look(P), a = []; for (const k in o) if (String(o[k]) !== R.last[k]) { a.push(k + '=' + q(o[k])); } for (const k in R.last) if (!(k in o)) a.push('-' + k); R.last = Object.fromEntries(Object.entries(o).map(([k, v]) => [k, String(v)])); R.log.push('o|' + a.map(x => x).join('|')); };
R.dump = () => { const v = [...R.views].map(([k, n]) => 'V|' + n + '\n' + k + '\nend').join('\n'); return v + '\n' + R.log.join('\n'); };
})();
