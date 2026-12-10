window.Views = window.Views || {};
Views.mempool = (() => {
'use strict';
const timers = [], offs = [];
let source = null, ro = null;
const on = (t, ev, fn) => { t.addEventListener(ev, fn); offs.push(() => t.removeEventListener(ev, fn)); };
const narrow = () => matchMedia('(max-width: 899px)').matches;

const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
  <main class="ex cock" id="ex">
    ${Ex.searchHtml()}
    <section class="xs" aria-label="${esc(T('Blocks'))}"><div class="strip" id="strip" tabindex="0"></div></section>
    <nav class="xtabs" id="xtabs" aria-label="${esc(T('Views'))}">${[['mempool', 'MEMPOOL'], ['block', 'BLOCK'], ['info', 'INFO']].map(([k, n]) => `<button type="button" data-tab="${k}">${esc(T(n))}</button>`).join('')}</nav>
    <div class="deck">
      <section class="xb xp" data-pane="mempool" aria-label="${esc(T('Mempool'))}"><h2><span>${esc(T('MEMPOOL'))}</span><em>${esc(T('pending transactions'))}</em></h2><div class="pb" id="p-mempool"></div></section>
      <section class="xb xp" data-pane="block" aria-label="${esc(T('Projected block'))}"><h2><span id="p-btitle">${esc(T('BLOCK'))}</span><em id="p-bsub"></em></h2><div class="pb pbk" id="p-block">
        <div class="bctl"><button type="button" data-step="-1" aria-label="${esc(T('previous projected block'))}">&lt;</button><button type="button" data-step="1" aria-label="${esc(T('next projected block'))}">&gt;</button><span id="p-bstat"></span><a id="p-blink" href="/mempool-block/0">${esc(T('OPEN'))} &gt;</a></div>
        <div class="tmwrap"><canvas id="tm" aria-label="${esc(T('Transactions of the projected block, area is weight, color is fee rate'))}"></canvas></div>
        <div class="tip" id="p-tip" role="status"></div>
        <div class="legend" aria-hidden="true"><span>${esc(T('cheap'))}</span><i></i><span>${esc(T('expensive'))}</span><b>${esc(T('gold: 8k WU or more, the size of a PQ payment'))}</b></div>
      </div></section>
      <section class="xb xp" data-pane="info" aria-label="${esc(T('Network'))}"><h2><span>${esc(T('NETWORK'))}</span></h2><div class="pb"><nav class="subtabs" id="subtabs">${[['fees', 'FEES'], ['epoch', 'DIFFICULTY'], ['halving', 'HALVING'], ['hash', 'HASH RATE'], ['chain', 'CHAIN']].map(([k, n]) => `<button type="button" data-itab="${k}">${esc(T(n))}</button>`).join('')}</nav><div id="p-info"></div></div></section>
    </div>
  </main>`;

const view = { info: null, mem: null, fees: null, proj: null, blocks: [], diff: null, live: false, error: '', centered: false, sel: 0, tab: 'mempool', itab: 'fees', cells: null, cellsKey: '', cellsAt: 0, rects: [], pick: null };

async function get(path) {
  const r = await fetch('/explorer/v1' + path, { cache: 'no-store' });
  if (!r.ok) {
    let m = 'HTTP ' + r.status;
    try { m = (await r.json()).error || m; } catch (_) { /* no JSON body */ }
    const e = new Error(m);
    e.status = r.status;
    throw e;
  }
  return r.json();
}

// blocks with post-quantum activity, for the gold marks on the strip; asked again shortly after a new tip because the index may not have the block yet
function loadForks() {
  get('/chaintips').then((d) => {
    const set = new Set(d.stale.map((b) => b.height));
    for (const t of d.tips) for (let h = t.forkHeight + 1; h <= t.height; h++) set.add(h);
    view.forks = set;
    renderStrip();
  }).catch(() => { /* marks are optional */ });
}

function loadPq() {
  const h = view.info && view.info.tip.height;
  if (h == null) return;
  get('/pq/blocks?from=' + Math.max(0, h - 60)).then((m) => { view.pq = m; renderStrip(); }).catch(() => { /* marks are optional */ });
}

function apply(d) {
  if (d.info) {
    view.info = d.info;
    if (view.pqTip !== d.info.tip.height) { view.pqTip = d.info.tip.height; loadPq(); loadForks(); timers.push(setTimeout(loadPq, 4000)); }
  }
  if (d.mempool) view.mem = d.mempool;
  if (d.fees) view.fees = d.fees;
  if (d.projected) view.proj = d.projected;
  if (d.blocks) view.blocks = d.blocks;
  if (d.info && view.lastTip != null && d.info.tip.height > view.lastTip) view.found = { h: d.info.tip.height, at: Date.now() };
  if (d.info) view.lastTip = d.info.tip.height;
  if (d.difficulty) view.diff = d.difficulty;
  view.error = '';
  render();
}

const rate = (v) => (Number.isInteger(v) || v >= 100 ? String(Math.round(v)) : v.toFixed(v >= 10 ? 1 : 2));
const vbytes = (n) => (n >= 1e6 ? (n / 1e6).toFixed(2) + ' MvB' : n >= 1e3 ? (n / 1e3).toFixed(1) + ' kvB' : n + ' vB');
const wbytes = (n) => (n >= 1e6 ? (n / 1e6).toFixed(2) + ' MB' : n >= 1e3 ? (n / 1e3).toFixed(1) + ' kB' : n + ' B');
const dur = (s) => { s = Math.max(0, Math.round(s)); return s < 90 ? s + 's' : s < 5400 ? Math.round(s / 60) + ' min' : s < 172800 ? (s / 3600).toFixed(1) + ' h' : (s / 86400).toFixed(1) + ' d'; };
const stamp = (t) => (t ? fmtStamp(t) : '-');
const fillPct = (x) => Math.max(0, Math.min(100, x * 100));
// neon hue by fee rate: cheap is cyan, expensive runs through violet and magenta to red
const hueOf = (r) => Math.round(190 + Math.min(1, Math.log2(r + 1) / 9) * 170);
// the CSP forbids style attributes, custom properties are set through the CSSOM
const paint = (root) => root.querySelectorAll('[data-h],[data-f],[data-w],[data-p],[data-g],[data-d]').forEach((el) => {
  for (const k of ['h', 'f', 'w', 'p', 'g', 'd']) if (el.dataset[k] !== undefined) el.style.setProperty('--' + k, el.dataset[k]);
});
const kv = (k, v, cls) => `<div class="kv"><span class="k">${esc(k)}</span><span class="v ${cls || ''}">${v}</span></div>`;
const meter = (frac, cells) => {
  const on = Math.round(Math.max(0, Math.min(1, frac)) * cells);
  return `<div class="meter" role="img" aria-label="${Math.round(frac * 100)} percent">${Array.from({ length: cells }, (_, i) => `<i${i < on ? ' class="on"' : ''}></i>`).join('')}</div>`;
};

const searchHtml = () => `<form class="xsearch" role="search"><input type="search" name="q" placeholder="${esc(T('block height, hash, transaction id or address'))}" autocomplete="off" spellcheck="false" maxlength="100" aria-label="${esc(T('Search'))}"><button type="submit">${esc(T('GO'))}</button><span class="xmsg" role="status"></span></form>`;
function bindSearch(root) {
  const f = root.querySelector('.xsearch');
  if (!f) return;
  f.addEventListener('submit', async (e) => {
    e.preventDefault();
    const q = f.q.value.trim(), msg = f.querySelector('.xmsg');
    msg.textContent = '';
    if (!q) return;
    try {
      const r = await get('/search?q=' + encodeURIComponent(q));
      if (r.type === 'block') SPA.go('/block/' + r.id);
      else if (r.type === 'tx') SPA.go('/tx/' + r.id + (r.block ? '?block=' + r.block : ''));
      else if (r.type === 'address') SPA.go('/address/' + r.id);
      else msg.textContent = r.reason === 'above the tip' ? T('that height is above the chain tip') : T('nothing found (transactions of older blocks are pruned or not indexed, search a block or a recent transaction)');
    } catch (err) { msg.textContent = T('search failed') + ' (' + err.message + ')'; }
  });
}

function pqOf(b) {
  if (b.pq) return { outputs: b.pq.outputs, spends: b.pq.spends };
  const m = view.pq && view.pq[b.height];
  return m ? { outputs: m[0], spends: m[1] } : null;
}

// a block found a moment ago: the animation restarts with every re-render, so it is entered at the time already elapsed
const FOUND_MS = 1800;
const foundDelay = () => (view.found && Date.now() - view.found.at < FOUND_MS ? (-(Date.now() - view.found.at) / 1000).toFixed(2) + 's' : null);

function tile(kind, b, i) {
  const pq = kind === 'conf' ? pqOf(b) : null;
  const fresh = kind === 'conf' && view.found && b.height === view.found.h ? foundDelay() : null;
  const h = hueOf(b.medianFee || 0), f = fillPct(b.fill);
  const head = kind === 'proj' ? (i === 0 ? T('NEXT') : '+' + i) : '#' + num(b.height);
  const when = kind === 'proj' ? '~' + dur((i + 1) * 60) : T('{t} ago', { t: ago(b.time) });
  const range = b.feeRange ? `${rate(b.feeRange[0])} - ${rate(b.feeRange[1])}` : '-';
  const tag = kind === 'conf' ? 'a' : kind === 'proj' ? 'button' : 'article';
  const attrs = kind === 'conf' ? ` href="/block/${esc(b.hash)}"` : kind === 'proj' ? ` type="button" data-sel="${i}"` : '';
  return `<${tag} class="tile ${kind}${pq ? ' pq' : ''}${fresh ? ' arrive' : ''}${kind === 'proj' && i === view.sel ? ' sel' : ''}"${attrs} data-h="${h}" data-f="${f}%"${fresh ? ` data-d="${fresh}"` : ''} aria-label="${esc(kind === 'proj' ? T('projected block') + ' ' + (i + 1) : T('block') + ' ' + b.height)}">
    <header><b>${esc(head)}</b>${kind === 'conf' && view.forks && view.forks.has(b.height) ? `<i class="forkchip" title="${esc(T('a block at this height was replaced by a reorg'))}">FORK</i>` : ''}${pq ? `<i class="pqchip" title="${esc(T('post-quantum payments in this block'))}">PQ ${num(pq.spends || pq.outputs)}</i>` : ''}<span>${esc(when)}</span></header>
    <div class="tank" aria-hidden="true"><i></i><em>${f.toFixed(f < 10 ? 1 : 0)}%</em></div>
    <div class="med">~${rate(b.medianFee || 0)}<small> l/vB</small></div>
    <dl><dt>${esc(T('range'))}</dt><dd>${range}</dd><dt>${esc(T('txs'))}</dt><dd>${num(b.nTx)}</dd><dt>${esc(T('fees'))}</dt><dd>${amt(b.totalFees)}</dd>${kind === 'conf' ? `<dt>${esc(T('size'))}</dt><dd>${wbytes(b.size)}</dd><dt>${esc(T('pool'))}</dt><dd class="${b.pool ? 'poolname' : 'dim'}" title="${esc(b.pool || '')}">${esc(b.pool || T('Unknown'))}</dd>` : `<dt>${esc(T('weight'))}</dt><dd>${(b.weight / 1000).toFixed(0)}k</dd>`}</dl>
  </${tag}>`;
}

function renderStrip() {
  const i = view.info, p = view.proj;
  if (!i || !p) return;
  const shown = p.blocks.length ? p.blocks : [{ nTx: 0, weight: 0, fill: 0, medianFee: 0, feeRange: null, totalFees: 0 }];
  const proj = shown.map((b, n) => tile('proj', b, n)).reverse().join('');
  const rest = p.rest.nTx ? `<article class="tile rest"><header><b>${esc(T('BACKLOG'))}</b></header><div class="med">${num(p.rest.nTx)}<small> tx</small></div><dl><dt>${esc(T('weight'))}</dt><dd>${(p.rest.weight / 1e6).toFixed(2)}M</dd><dt>${esc(T('fees'))}</dt><dd>${amt(p.rest.totalFees)}</dd></dl></article>` : '';
  const age = Date.now() / 1000 - i.tip.time;
  const hit = foundDelay();
  const tipcol = `<div class="tipcol${hit ? ' hit' : ''}"${hit ? ` data-d="${hit}"` : ''} aria-label="${esc(T('chain tip'))}"><span class="tl">${esc(T('TIP'))}</span><b>${num(i.tip.height)}</b><div class="ring" data-p="${(Math.min(1, age / 60) * 100).toFixed(1)}%"><i>${hms(age).slice(3)}</i></div><span class="tl">${esc(T('since last block'))}</span><a class="tl" href="/blocks">${esc(T('ALL BLOCKS'))} &gt;</a></div>`;
  const low = view.blocks.length ? view.blocks[view.blocks.length - 1].height : 0;
  const conf = view.blocks.concat((view.older || []).filter((b) => b.height < low)).map((b) => tile('conf', b)).join('');
  const el = $('#strip');
  const keep = el.scrollLeft;
  const before = new Map([...el.querySelectorAll('.tile[href], .tile[data-sel], .tipcol')].map((n) => [n.getAttribute('href') || n.dataset.sel || 'tip', n.getBoundingClientRect().left - el.getBoundingClientRect().left + el.scrollLeft - el.clientLeft]));
  el.innerHTML = rest + proj + tipcol + conf;
  paint(el);
  if (!view.centered) {
    const t = el.querySelector('.tipcol');
    if (t) el.scrollLeft = Math.max(0, t.offsetLeft - el.clientWidth / 2 + t.offsetWidth / 2);
    view.centered = true;
  } else {
    el.scrollLeft = keep;
    if (before.size && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
      el.querySelectorAll('.tile[href], .tile[data-sel], .tipcol').forEach((n) => {
        const was = before.get(n.getAttribute('href') || n.dataset.sel || 'tip');
        const dx = was === undefined ? 0 : was - n.offsetLeft;
        if (Math.abs(dx) > 2 && n.animate) n.animate([{ transform: `translateX(${dx}px)` }, { transform: 'translateX(0)' }], { duration: 2200, easing: 'cubic-bezier(.45,0,.25,1)' });
      });
    }
  }
  tipBtn(el);
}

function tipBtn(el) {
  let b = el.parentNode.querySelector('.totip');
  if (!b) {
    b = document.createElement('button');
    b.type = 'button';
    b.className = 'totip';
    b.title = T('scroll back to the chain tip');
    b.addEventListener('click', () => { const t = el.querySelector('.tipcol'); if (t) el.scrollTo({ left: Math.max(0, t.offsetLeft - el.clientWidth / 2 + t.offsetWidth / 2), behavior: 'smooth' }); });
    el.parentNode.appendChild(b);
    el.addEventListener('scroll', () => tipBtn(el), { passive: true });
  }
  const t = el.querySelector('.tipcol');
  const off = t ? t.offsetLeft + t.offsetWidth < el.scrollLeft || t.offsetLeft > el.scrollLeft + el.clientWidth : false;
  b.hidden = !off;
  if (t) {
    const left = t.offsetLeft < el.scrollLeft;
    b.dataset.side = left ? 'l' : 'r';
    b.textContent = left ? '< ' + T('TIP') : T('TIP') + ' >';
  }
}

function stripDrag(el, more) {
  let down = null, moved = false, vel = 0, last = null, raf = 0;
  const stop = () => { cancelAnimationFrame(raf); raf = 0; el.classList.remove('glide'); };
  const glide = () => {
    vel *= 0.94;
    if (Math.abs(vel) < 0.05) { stop(); return; }
    const before = el.scrollLeft;
    el.scrollLeft += vel;
    if (el.scrollLeft === before) { stop(); return; }
    raf = requestAnimationFrame(glide);
  };
  el.addEventListener('pointerdown', (e) => {
    if (e.pointerType === 'touch' || e.button !== 0) return;
    stop();
    down = { x: e.clientX, left: el.scrollLeft };
    last = { x: e.clientX, t: performance.now() };
    vel = 0;
    moved = false;
  });
  window.addEventListener('pointermove', (e) => {
    if (!down) return;
    const dx = e.clientX - down.x;
    if (!moved && Math.abs(dx) < 5) return;
    moved = true;
    el.classList.add('drag');
    el.scrollLeft = down.left - dx;
    const now = performance.now(), dt = Math.max(1, now - last.t);
    vel = 0.6 * vel + 0.4 * (((last.x - e.clientX) / dt) * 16);
    last = { x: e.clientX, t: now };
  });
  const end = () => {
    if (!down) return;
    down = null;
    el.classList.remove('drag');
    if (moved && Math.abs(vel) > 0.5 && performance.now() - last.t < 80) {
      el.classList.add('glide');
      raf = requestAnimationFrame(glide);
    }
  };
  window.addEventListener('pointerup', end);
  window.addEventListener('pointercancel', end);
  el.addEventListener('wheel', stop, { passive: true });
  el.addEventListener('click', (e) => { if (moved) { e.preventDefault(); e.stopPropagation(); moved = false; } }, true);
  el.addEventListener('dragstart', (e) => e.preventDefault());
  el.addEventListener('scroll', () => { if (more && el.scrollWidth - el.scrollLeft - el.clientWidth < 400) more(); }, { passive: true });
}

let olderBusy = false;
async function loadOlder() {
  if (olderBusy) return;
  const all = view.blocks.concat(view.older || []);
  const last = all.length ? all[all.length - 1].height : 0;
  if (last <= 0) return;
  olderBusy = true;
  try {
    const more = await get('/blocks/' + (last - 1));
    if (more.length) { view.older = (view.older || []).concat(more.filter((b) => b.height < last)); renderStrip(); }
  } catch (_) { /* tried again on the next scroll */ }
  olderBusy = false;
}

function renderMempool() {
  const m = view.mem, p = view.proj;
  if (!m) return;
  const max = p ? p.maxWeight : 3992000;
  const deep = p ? (p.blocks.reduce((a, b) => a + b.weight, 0) + p.rest.weight) / max : 0;
  const segs = p ? p.blocks.map((b) => `<i data-h="${hueOf(b.medianFee)}" data-g="${(b.weight / max).toFixed(3)}"></i>`).join('') + (p.rest.nTx ? `<i class="rest" data-g="${Math.min(30, p.rest.weight / max).toFixed(3)}"></i>` : '') : '';
  const rows = m.histogram.filter((b) => b.count > 0).reverse();
  const top = rows.length ? Math.max(...rows.map((b) => b.vsize)) : 1;
  const hist = rows.length ? `<div class="hist">${rows.map((b) => `<div class="hr" data-h="${hueOf(b.fee)}" data-w="${fillPct(b.vsize / top).toFixed(1)}%"><span class="fr">&ge; ${rate(b.fee)}</span><span class="bar"><i></i></span><span class="sz">${vbytes(b.vsize)}</span><span class="tx">${num(b.count)} tx</span></div>`).join('')}</div>` : `<p class="dim">${esc(T('the mempool is empty'))}</p>`;
  const el = $('#p-mempool');
  el.innerHTML = `<div class="big">${[[T('pending'), num(m.count) + ' tx'], [T('size'), vbytes(m.vsize)], [T('depth'), deep.toFixed(1) + ' ' + T('blocks')], [T('total fees'), amt(m.totalFees)]].map(([k, v]) => `<div><span>${esc(k)}</span><b>${esc(v)}</b></div>`).join('')}</div>
    <div class="mdepth" role="img" aria-label="${esc(T('mempool depth in blocks'))}">${segs}</div>
    <h3>${esc(T('Fee histogram'))}<em>${esc(T('pending transactions by fee rate'))}</em></h3>${hist}`;
  paint(el);
}

function renderBlockPane() {
  const p = view.proj;
  if (!p || !p.blocks.length) {
    $('#p-bsub').textContent = T('no projected block');
    if (view.cells) { view.cells = null; view.cellsKey = ''; const c = $('#tm'); if (c) view.rects = Treemap.draw(c, []); }
    return;
  }
  view.sel = Math.max(0, Math.min(p.blocks.length - 1, view.sel));
  const b = p.blocks[view.sel];
  $('#p-btitle').textContent = T('PROJECTED') + ' ' + (view.sel === 0 ? T('NEXT') : '+' + view.sel);
  $('#p-bsub').textContent = `${num(b.nTx)} tx`;
  $('#p-bstat').textContent = `${fillPct(b.fill).toFixed(0)}% | ${rate(b.feeRange[0])} - ${rate(b.feeRange[1])} l/vB | ${amt(b.totalFees)} ${unitName()}`;
  $('#p-blink').setAttribute('href', '/mempool-block/' + view.sel);
  document.querySelectorAll('.tile.proj').forEach((t) => t.classList.toggle('sel', Number(t.dataset.sel) === view.sel));
  const key = `${view.sel}:${b.nTx}:${b.weight}:${view.info ? view.info.tip.height : 0}`;
  if (key !== view.cellsKey && Date.now() - view.cellsAt > 4000) loadCells(key);
}

async function loadCells(key) {
  view.cellsKey = key;
  view.cellsAt = Date.now();
  try {
    view.cells = await get('/mempool/blocks/' + view.sel);
    drawCells();
  } catch (_) { view.cells = null; }
}

// the map is drawn at 10 times the real scale (at least 0.3% of the area is used), so a small block stays small but is still visible
function mapCap(weight, max) {
  if (!weight || !max) return 0;
  return weight / Math.min(1, Math.max(0.003, (weight * 10) / max));
}

function drawCells() {
  const c = $('#tm');
  if (!c || !view.cells) return;
  view.rects = Treemap.draw(c, view.cells.cells, { cap: view.proj && view.proj.blocks[view.sel] ? mapCap(view.proj.blocks[view.sel].weight, view.proj.maxWeight) : 0 });
  $('#p-tip').textContent = view.cells.nTx > view.cells.cells.length ? T('the largest {n} of {m} transactions are drawn', { n: num(view.cells.cells.length), m: num(view.cells.nTx) }) : T('tap a transaction for its details');
}

function floatTip(wrap) {
  const t = document.createElement('div');
  t.className = 'maptip';
  t.hidden = true;
  wrap.appendChild(t);
  return {
    show(html, e) {
      t.innerHTML = html;
      t.hidden = false;
      const w = wrap.getBoundingClientRect(), x = e.clientX - w.left, y = e.clientY - w.top;
      const left = x + 16 + t.offsetWidth > w.width ? x - 16 - t.offsetWidth : x + 16;
      t.style.left = Math.max(4, Math.min(w.width - t.offsetWidth - 4, left)) + 'px';
      t.style.top = Math.max(4, Math.min(w.height - t.offsetHeight - 4, y + 14)) + 'px';
    },
    hide() { t.hidden = true; },
  };
}

function cellTip(r) {
  const it = r.it;
  return kv(T('Transaction'), esc(short(it.id, 8, 8))) + kv(T('fee rate'), `${rate(it.rate)} l/vB`) + kv(T('size'), `${num(Math.ceil(it.a / 4))} vB`) + kv(T('weight'), `${num(it.a)} WU`) + kv(T('fee'), `${amt(it.fee)} ${unitName()}`);
}

function tipFor(r) {
  const it = r.it, vsize = Math.ceil(it.a / 4);
  return `<a href="/tx/${esc(it.id)}">${esc(short(it.id, 10, 6))}</a> | ${rate(it.rate)} l/vB | ${num(vsize)} vB | ${amt(it.fee)} ${unitName()}${it.a >= Treemap.HEAVY ? ' | ' + esc(T('large')) : ''}`;
}

function bindCanvas() {
  const c = $('#tm');
  const at = (e) => { const b = c.getBoundingClientRect(); return Treemap.hit(view.rects, e.clientX - b.left, e.clientY - b.top); };
  const ft = floatTip(c.parentElement);
  on(c, 'pointermove', (e) => { const r = at(e); if (e.pointerType !== 'mouse') return; if (r) { $('#p-tip').innerHTML = tipFor(r); ft.show(cellTip(r), e); } else ft.hide(); });
  on(c, 'pointerleave', () => ft.hide());
  on(c, 'click', (e) => {
    const r = at(e);
    if (!r) return;
    if (view.pick === r.it.id) { SPA.go('/tx/' + r.it.id); return; }
    view.pick = r.it.id;
    $('#p-tip').innerHTML = tipFor(r);
  });
  if (window.ResizeObserver) { ro = new ResizeObserver(() => drawCells()); ro.observe(c.parentElement); }
}

async function loadDual() {
  try {
    const g = await get('/graphs?range=7d');
    if (view.dual) view.dual.set(window.DualChart.points(g.points));
  } catch (_) { /* the history store may be off */ }
}

function renderInfo() {
  const i = view.info, f = view.fees, d = view.diff;
  const el = $('#p-info');
  if (view.itab !== 'hash') view.dual = null;
  if (view.itab === 'fees' && f) {
    const rows = [[T('next block'), f.fastestFee], [T('30 minutes'), f.halfHourFee], [T('1 hour'), f.hourFee], [T('economy'), f.economyFee], [T('minimum'), f.minimumFee]];
    const top = Math.max(...rows.map((r) => r[1]), 1);
    el.innerHTML = `<div class="ladder">${rows.map(([k, v]) => `<div class="hr" data-h="${hueOf(v)}" data-w="${fillPct(v / top).toFixed(1)}%"><span class="fr">${esc(k)}</span><span class="bar"><i></i></span><span class="sz">${rate(v)} l/vB</span></div>`).join('')}</div>${f.estimated ? '' : `<p class="warn">${esc(T('the node has too little data for estimates, the minimum is shown'))}</p>`}`;
  } else if (view.itab === 'epoch' && d) {
    const e = d.epoch, testnet = i && i.minDifficultyRule;
    el.innerHTML = meter(e.progress, 24) + (testnet ? `<p class="warn">${esc(T('this network allows minimum difficulty blocks, the forecast is only a rough guide'))}</p>` : '') + [
      kv(T('progress'), `${num(e.blocksIn)} / ${num(e.blocksTotal)} (${pct(e.progress)})`), kv(T('expected change'), (e.changePct >= 0 ? '+' : '') + e.changePct.toFixed(2) + '%', e.changePct >= 0 ? 'ok' : 'warn'),
      kv(T('remaining'), `${num(e.remainingBlocks)} ${T('blocks')}, ${dur(e.estTime - Date.now() / 1000)}`), kv(T('adjustment'), stamp(e.estTime)), kv(T('difficulty'), fmtDiff(d.difficulty)),
    ].join('');
  } else if (view.itab === 'halving' && d) {
    const h = d.halving, total = 2102400, done = total - h.remainingBlocks;
    el.innerHTML = meter(done / total, 24) + [
      kv(T('subsidy now'), amt(h.subsidy) + ' ' + unitName(), 'hl'), kv(T('after halving'), amt(h.nextSubsidy) + ' ' + unitName()), kv(T('at block'), num(h.nextHeight)),
      kv(T('remaining'), `${num(h.remainingBlocks)} ${T('blocks')}, ${dur(h.estTime - Date.now() / 1000)}`), kv(T('date'), stamp(h.estTime)),
    ].join('');
  } else if (view.itab === 'hash') {
    if (!el.querySelector('#hd-gc') && window.DualChart) {
      el.innerHTML = '<div class="gwrap"><canvas id="hd-gc" aria-label="hash rate and difficulty"></canvas></div><div class="tip" id="hd-gt"></div>';
      view.dual = window.DualChart.mount($('#hd-gc'), $('#hd-gt'));
      loadDual();
    }
    return;
  } else if (view.itab === 'chain' && i) {
    const days = (i.tip.height - i.retentionFromHeight) / 1440;
    const state = !i.connected ? ['err', T('node unreachable')] : i.syncing ? ['warn', T('node is syncing')] : ['ok', T('connected')];
    const pq = i.pq ? (i.pq.active ? T('active') : i.pq.activationHeight >= 0 ? T('from block {h}', { h: num(i.pq.activationHeight + i.pq.confirmations) }) : T('not active yet')) : '-';
    el.innerHTML = [
      kv(T('network'), `${esc(i.network)} (${T('chain')} ${esc(i.chain || '?')})`), kv(T('tip'), `<span class="hash">${esc(i.tip.hash)}</span>`), kv(T('node'), esc(state[1]), state[0]),
      kv(T('history'), `${T('from block')} ${num(i.retentionFromHeight)}, ${days >= 2 ? Math.round(days) + ' ' + T('days') : Math.round(days * 24) + ' ' + T('hours')}`),
      `<p class="dim">${esc(T('older blocks are pruned (mandatory on Elektron Net, the last {n} blocks are kept)', { n: num(i.pruneDepth) }))}</p>`,
      kv(T('post-quantum'), esc(pq)), kv(T('release'), esc(i.release)),
      view.live ? '' : `<p class="warn">${esc(T('live feed reconnecting ...'))}</p>`,
    ].join('');
  }
  paint(el);
}

function renderTabs() {
  document.querySelectorAll('[data-tab]').forEach((b) => b.classList.toggle('on', b.dataset.tab === view.tab));
  document.querySelectorAll('.xp').forEach((p) => p.classList.toggle('on', p.dataset.pane === view.tab));
  document.querySelectorAll('[data-itab]').forEach((b) => b.classList.toggle('on', b.dataset.itab === view.itab));
}

function render() {
  const i = view.info;
  if (!i) {
    $('#strip').innerHTML = `<p class="${view.error ? 'err' : 'dim'}">${esc(view.error || T('connecting ...'))}</p>`;
    return;
  }
  $('#pool-name').textContent = i.name;
  document.title = pageTitle(T('Mempool'), i.name);
  const age = Date.now() / 1000 - i.tip.time;
  const state = !i.connected ? T('node unreachable') : i.syncing ? T('node is syncing') : T('connected');
  const m = view.mem, f = view.fees;
  $('#statusline').innerHTML = [
    `<span>${esc(T('net'))} <b>${esc(i.network)}</b></span>`, `<span>${esc(T('height'))} <b>${num(i.tip.height)}</b></span>`, `<span>${esc(T('tip age'))} <b>${hms(age)}</b></span>`,
    m ? `<span>${esc(T('mempool'))} <b>${num(m.count)} tx</b></span>` : '', f ? `<span>${esc(T('next block'))} <b>${rate(f.fastestFee)} l/vB</b></span>` : '',
    `<span class="${i.connected && !i.syncing ? 'ok' : 'warn'}">${esc(T('node'))} <b>${esc(state)}</b></span>`,
  ].join('');
  renderStrip();
  renderMempool();
  renderBlockPane();
  renderInfo();
  renderTabs();
}

// the clock ticks every second without redrawing the strip
function tick() {
  const i = view.info;
  if (!i) return;
  const age = Date.now() / 1000 - i.tip.time;
  const r = document.querySelector('.ring');
  if (r) { r.style.setProperty('--p', (Math.min(1, age / 60) * 100).toFixed(1) + '%'); r.firstChild.textContent = hms(age).slice(3); }
}

function openFeed() {
  if (!window.EventSource) return;
  source = new EventSource('/explorer/v1/events');
  source.addEventListener('snapshot', (e) => { view.live = true; try { apply(JSON.parse(e.data)); } catch (_) { /* keep the last data */ } });
  source.onerror = () => { view.live = false; renderInfo(); };
}

async function boot() {
  try {
    const [info, mempool, fees, projected, blocks, difficulty] = await Promise.all([get('/info'), get('/mempool'), get('/fees'), get('/mempool/blocks'), get('/blocks'), get('/difficulty')]);
    apply({ info, mempool, fees, projected, blocks, difficulty });
  } catch (e) {
    view.error = T('the explorer does not answer') + ' (' + e.message + ')';
    render();
  }
  const tag = $('#mode-tag');
  tag.textContent = 'LIVE';
  tag.className = 'tag live';
  $('#who').textContent = 'photon';
  stripDrag($('#strip'), loadOlder);
  openFeed();
  timers.push(setInterval(tick, 1000));
  timers.push(setInterval(() => { if (view.itab === 'hash' && view.dual) loadDual(); }, 60000));
  timers.push(setInterval(() => get('/blocks').then((b) => { view.blocks = b; renderStrip(); }).catch(() => {}), 30000));
}

function onClick(e) {
  const t = e.target.closest && e.target.closest('[data-tab],[data-itab],[data-sel],[data-step]');
  if (!t) return;
  if (t.dataset.tab) view.tab = t.dataset.tab;
  if (t.dataset.itab) { view.itab = t.dataset.itab; renderInfo(); }
  if (t.dataset.sel !== undefined) { view.sel = Number(t.dataset.sel); view.cellsAt = 0; if (narrow()) view.tab = 'block'; renderBlockPane(); }
  if (t.dataset.step) { view.sel += Number(t.dataset.step); view.cellsAt = 0; renderBlockPane(); }
  renderTabs();
}

// shared with the block, transaction and list views (blocks.js)
window.Ex = { get, rate, vbytes, wbytes, dur, stamp, fillPct, hueOf, paint, kv, meter, tile, mapCap, floatTip, cellTip, stripDrag, searchHtml, bindSearch };

function mount(root) {
  view.older = []; view.centered = false; view.cells = null; view.cellsKey = ''; view.cellsAt = 0; view.pick = null;
  root.innerHTML = TEMPLATE();
  Ex.bindSearch(root);
  on(root, 'click', onClick);
  bindCanvas();
  renderTabs();
  boot();
}
function unmount() {
  if (source) { source.close(); source = null; }
  if (ro) { ro.disconnect(); ro = null; }
  view.live = false;
  timers.splice(0).forEach(clearInterval);
  offs.splice(0).forEach((f) => f());
}
return { mount, unmount };
})();
