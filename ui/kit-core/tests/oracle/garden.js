/* A made-up panel, "Garden", for comparing the Rust engine with the original
   kit.js. Nothing in it is real. VARIANT is set before this script. */
(() => {
const { sym, cmd, prim, frame, actions, lhead, item, cut, status, count, list, left, dhead, tabs, toggle, seg, text, area, slider, choice, reel, num, range, ip, F, dlg, cancel, ring } = Mat;
const V = window.VARIANT || 'plain', solo = V === 'solo', ranked = V === 'ranked';
const T = { lamp: ['Lamp', 'light', 'bulb warm'], pump: ['Long pump', 'water', 'motor'], fan: ['Fan', 'air light', 'motor'], mist: ['Mist lamp', 'water', 'spray'], soil: ['Soil', 'air', 'ground'], add: ['Add a lamp', '', 'new'] };
const G = window.GARDEN = { cur: 'lamp', hide: false, handling: false, plan: null };
const LIST = (o = {}) => left(lhead({ q: o.q || '', hint: 'Search', dead: o.dead, end: o.end, sw: { key: 'W', on: true, label: 'Turn all off' }, prefs: { label: 'Garden settings' } }),
  list(cut('', 3, 'Near') + ['lamp', 'pump', 'fan'].map(r).join('') + cut('', 2, 'Far') + ['mist', 'soil', 'add'].map(r).join('')));
const r = id => { const [n, k, w] = T[id]; return item(id, { name: n, sub: 'sub ' + id, kind: k, words: w, sel: id === G.cur && !G.nosel, goto: id === 'add' ? '' : 'main', quiet: id === 'soil', extra: id === 'add', enter: id === 'soil' ? 'del' : '', acts: id === 'pump' ? cmd('bell', 'K', 'flat', 'Ring it', { done: 'It rings' }) : id === 'mist' ? cmd('bell', 'K', 'flat', 'Ring mist', { goto: 'ask' }) : '' }); };
const word = t => 'about ' + t;
const PAGE = (on = 'one') => {
  const f = G.cur === 'fan', p = G.cur === 'pump';
  return dhead({ title: T[G.cur][0], sub: 'thing', end: prim('plug', 'C', 'Connect it', p ? { goto: 'ask' } : f ? { disabled: 1, why: 'Fan is alone' } : { done: 'Connected' }) })
    + actions(cmd('restart', 'R', '', 'Restart it', { done: 'It restarts' }) + cmd('bell', 'N', '', 'Name call', f ? { done: 'It calls' } : { disabled: 1, why: 'It makes no sound' }) + cmd('trash', 'D', 'bad', 'Forget it', { goto: 'del' })
      + cmd('pen', 'A', '', 'Ask form', { goto: 'ask' }) + cmd('eye', 'H', '', 'Hold it', { hold: 'Let it go', on: p, done: 'Held|Let go' }) + cmd('share', 'X', '', 'Open elsewhere', { done: 'Opened', attrs: 'data-direct' })
      + cmd('trash', 'Del', '', 'Remove it', { goto: 'del' }) + cmd('check', 'Ctrl+s', '', 'Store it', { done: 'Stored' }) + cmd('play', 'O', '', 'Count down', { goto: 'count' }) + cmd('left', 'B', '', 'Go away', { goto: 'back', done: 'Went away' }))
    + '<div class="body" data-page="one"' + (on === 'one' ? '' : ' hidden') + '><div class="tile">'
    + toggle('auto', 'loop', 'Auto', true, { help: word('auto') })
    + slider('lvl', 'vol', 'Level', 40, { unit: '%', step: 5, live: 1, zero: 'Never', help: word('level') })
    + slider('bend', 'vol', 'Bend', 10, { min: 0, max: 100, step: 10, stops: '0:0,20:50,100:100', attrs: 'data-big="3"' })
    + seg('mode', 'gauge', 'Mode', [['a', 'Auto', 'Auto'], ['b', 'Fast', 'Fast'], ['c', 'Calm', 'Calm', f], ['d', 'Deep', 'Deep']], 'a', { help: word('mode'), state: p ? 'fail' : '', want: 'b' })
    + choice('grid', 'eye', 'Grid', [['1', '', 'One'], ['2', '', 'Two'], ['3', '', 'Three', f ? 'No three' : ''], ['4', '', 'Four'], ['5', '', 'Five']], '2', { words: 2 })
    + '</div><div class="tile">'
    + num('idle', 'clock', 'Sleep', 15, { unit: 'min', min: 5, max: 60, step: 5, help: word('sleep'), rule: 'Takes 5 to 60 minutes' })
    + num('slow', 'clock', 'Slow', 3, { max: 9, attrs: 'data-wait="The service is busy"' })
    + num('goes', 'clock', 'Goes', 3, { max: 9, attrs: 'data-goto="any"' })
    + num('some', 'clock', 'Some', 7, { max: 9, state: f ? 'mix' : '' })
    + num('does', 'clock', 'Does', 2, { max: 9, attrs: 'data-acts data-does="send"' })
    + slider('look', 'eye', 'Zoom', 50, { attrs: 'data-view' })
    + num('gone', 'clock', 'Gone', 1, { state: 'na', why: 'It is not here' })
    + num('dull', 'clock', 'Dull', 1, { state: 'na' })
    + '</div></div><div class="body" data-page="two"' + (on === 'two' ? '' : ' hidden') + '><div class="tile">'
    + text('name', 'pen', 'Name', T[G.cur][0], { help: word('name') })
    + text('pass', 'lock', 'Pass', 'abc', { pw: 1 })
    + area('note', 'pen', 'Note', 'one two')
    + '</div><div class="tile">'
    + range('span', 'vol', 'Span', 30, 80, { gap: 10, min: 0, max: 100, fmt: 'pct' })
    + ip('addr', 'globe', 'Address', '10.1.0.7/24', { rule: 'Each part takes 0 to 255, the last 0 to 32' })
    + F('custom', 'own', 'eye', 'Own', '<div class="field pic" style="height:40px"></div>', { attrs: 'data-value="v0" data-keys="lr" data-said="as drawn"' })
    + reel('reel', 'list', 'Reel', [['p', 'Pear', ''], ['q', 'Quince', ''], ['r', 'Rose', ''], ['s', 'Sage', ''], ['t', 'Thyme', '']], 'q', { rows: 2 })
    + '</div></div>'
    + tabs([['one', 'gauge', 'First', '', '', '', 'F2'], ['two', 'pen', 'Second', '', '', '', 'F3'], ['three', 'eye', 'Third', G.cur === 'lamp' ? '' : 'no', G.cur === 'lamp' ? 'any' : '', 'No third here', 'F4']], on);
};
const REST = () => '<span class="name" data-rest>' + T[G.cur][0] + ' rests</span>';
const BAR = (o = {}) => status(REST(), o);
const Pg = (o = {}) => frame({ list: LIST(o.l), detail: PAGE(o.on), status: BAR(o.b), ...o });
const PREFS = () => frame({ list: LIST(), detail: dhead({ title: 'Garden', sub: 'Settings' }) + '<div class="body" data-page="general"><div class="tile">'
  + choice('only', 'lines', 'Show', [['', '', 'Everything'], ['light', '', 'Light'], ['water', '', 'Water'], ['none', '', 'Nothing']], '', { words: 2 })
  + toggle('hide', 'eye', 'Hide soil', false) + num('days', 'clock', 'Days', 7, { max: 30 }) + '</div></div><div class="body" data-page="log" hidden><div class="tile">'
  + num('keep', 'clock', 'Keep', 9, { max: 99 }) + '</div></div>' + tabs([['general', 'gear', 'General'], ['log', 'history', 'Log']], 'general'), status: BAR() });
const ASK = () => dlg({ esc: 'back', label: 'Ask', say: 'Fill this in', body: num('often', 'clock', 'Often', 3, { max: 9, attrs: 'data-first', help: word('often') }) + toggle('sure', 'check', 'Sure', false) + text('why', 'pen', 'Why', 'so') + ip('to', 'globe', 'To', '1.2.3.4/8') + choice('kind', 'eye', 'Kind', [['x', '', 'Ex'], ['y', '', 'Why']], 'x', { words: 2 }) + area('more', 'pen', 'More', ''),
  acts: cancel('back') + prim('check', 'G', 'Send it', { goto: 'main', done: 'Sent' }) });
const DEL = () => dlg({ esc: 'main', label: 'Forget', say: 'It forgets all', body: '', acts: cancel('main') + cmd('clock', 'L', 'flat', 'Later', { done: 'Later then' }) + prim('trash', 'Y', 'Forget it', { goto: 'main', done: 'Forgotten', kill: 1 }) });
const COUNT = () => dlg({ esc: 'main', label: 'Counting', say: 'It ends by itself', body: ring(4, 9), acts: cancel('main') + prim('check', 'Q', 'Keep it', { goto: 'back', done: 'Kept' }) });
const solopage = () => frame({ cls: 'solo', body: '<div class="body"><div class="tile">' + toggle('auto', 'loop', 'Auto', true) + num('idle', 'clock', 'Sleep', 15, { unit: 'min', min: 5, max: 60, step: 5, rule: 'Takes 5 to 60 minutes' }) + text('name', 'pen', 'Name', 'Alone') + seg('mode', 'gauge', 'Mode', [['a', 'A', 'Ay'], ['b', 'B', 'Bee']], 'a') + '</div>' + actions(cmd('trash', 'D', '', 'Forget', { goto: 'del' }) + prim('check', 'C', 'Do it', { done: 'Done' })) + '</div>', status: status('<span class="name">Alone here</span>') });
const states = solo ? [
  { id: 'main', label: 'Main', html: solopage },
  { id: 'del', label: 'Forget', html: () => solopage().replace('<div class="status', () => DEL() + '<div class="status') },
  { id: 'log', label: 'Log', html: () => frame({ cls: 'solo', body: '<div class="body"><div class="tile">' + num('keep', 'clock', 'Keep', 9, { max: 99 }) + '</div></div>', status: status('<span class="name">Messages</span>') }) },
] : [
  { id: 'main', label: 'Main', html: () => Pg() },
  { id: 'shut', label: 'Narrow', html: () => Pg({ cls: 'shut' }) },
  { id: 'prefs', label: 'Settings', prefs: 1, stay: 1, html: PREFS },
  { id: 'none', label: 'Nothing', html: () => frame({ list: left(lhead({ hint: 'Search', end: cmd('cross', 'Esc', 'flat in', 'Clear'), prefs: 1 }), list(cut('', 0, 'Near'), 'nosel')), detail: '<div class="body"></div>', status: status('<span class="name">Nothing found</span>') }) },
  { id: 'ask', label: 'Ask', html: () => Pg({ over: ASK() }) },
  { id: 'del', label: 'Forget', html: () => Pg({ over: DEL() }) },
  { id: 'count', label: 'Counting', html: () => Pg({ over: COUNT() }) },
  { id: 'soon', label: 'Soon', html: () => frame({ list: LIST(), detail: PAGE(), status: status('<span class="name" data-told>Back in <b data-count="5">5</b> s</span>', { cls: 'warn' }) }) },
  { id: 'any', label: 'Any', any: 1, html: () => Pg({ on: 'two' }) },
  { id: 'old', label: 'Old', service: 1, html: () => frame({ list: LIST(), detail: PAGE(), status: status('<span class="name">Old data</span>', { cls: 'warn', refresh: 'fresh' }) }) },
  { id: 'fresh', label: 'Looking', service: 1, bar: () => status('<span class="name">Looking around</span>', { cls: 'busy' }), html: () => frame({ list: LIST(), detail: PAGE(), status: status('<span class="name">Looking around</span>', { cls: 'busy' }) }) },
  { id: 'off', label: 'Off', alone: 1, stay: 1, html: () => frame({ list: LIST({ dead: 1 }), detail: PAGE(), status: status('<span class="name">All is off</span>', { cls: 'err holds', norefresh: 'It is off' }) }) },
  { id: 'runs', label: 'Runs', html: () => frame({ list: LIST(), detail: PAGE(), status: status('<span class="name">Water runs</span>', { cls: 'busy holds runs' }) }) },
  { id: 'edit', label: 'Editing', startOn: 'idle', mount: Mat.field('idle'), html: () => Pg() },
];
/* the panel's own work: only where the original waits for it */
const hear = (el, api) => { const on = (e, f) => el.addEventListener('mat:' + e, ev => { G.handling = true; try { f(ev.detail, api); } finally { G.handling = false; } });
  on('row', d => { G.cur = d.id; });
  on('save', (d, a) => { if (d.id === 'hide') G.hide = d.value; if (d.id === 'does') a.say('Sent off', 'ok'); if (d.id === 'days' && d.value === '0') a.go('del'); });
  on('command', (d, a) => { if (d.key === 'R' && G.cur === 'mist') a.go('soon'); if (d.key === 'X') a.say('It is open', 'say', 1000); });
  on('key', () => {}); };
const cfg = { id: 'garden', title: 'Garden', kinds: [['', '', 'Everything'], ['light', '', 'Light'], ['water', '', 'Water'], ['none', '', 'Nothing']], reset() { G.cur = 'lamp'; }, mount: hear, states };
if (!solo) { cfg.nomatch = { state: 'none', home: 'main' }; if (V !== 'plain') cfg.shows = x => !(G.hide && x.dataset.row === 'soil'); }
if (ranked) { cfg.ranked = 1; }
if (V === 'stays') { cfg.stays = 1; cfg.single = 1; cfg.refresh = 'fresh'; }
if (V === 'single') { cfg.single = 1; cfg.retry = 'T'; cfg.refresh = 'fresh'; }
G.cfg = cfg;
if (window.RECORD) window.RECORD(cfg);
window.GARDEN.api = Mat.panel(cfg);
})();
