window.Views = window.Views || {};
Views.mempool = (() => {
'use strict';
const timers = [], offs = [];
let source = null;
const on = (t, ev, fn) => { t.addEventListener(ev, fn); offs.push(() => t.removeEventListener(ev, fn)); };
const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
  <main class="ex" id="ex">
    ${Ex.searchHtml()}
    <section class="xs" aria-label="Blocks"><div class="strip" id="strip" tabindex="0"></div></section>
    <div class="xg">
      <section class="xb" aria-label="Fees"><h2><span>FEES</span><em>lepton per vbyte</em></h2><div id="x-fees"></div></section>
      <section class="xb" aria-label="Difficulty adjustment"><h2><span>DIFFICULTY</span><em>epoch of 2016 blocks</em></h2><div id="x-epoch"></div></section>
      <section class="xb" aria-label="Halving"><h2><span>HALVING</span><em>block subsidy</em></h2><div id="x-halving"></div></section>
      <section class="xb" aria-label="Mempool"><h2><span>MEMPOOL</span><em>pending transactions</em></h2><div id="x-mempool"></div></section>
      <section class="xb" aria-label="Chain"><h2><span>CHAIN</span></h2><div id="x-chain"></div></section>
    </div>
    <section class="xb xw" aria-label="Fee histogram"><h2><span>FEE HISTOGRAM</span><em>pending transactions by fee rate</em></h2><div id="x-hist"></div></section>
    <section class="xb xw" aria-label="Latest blocks"><h2><span>LATEST BLOCKS</span></h2><div id="x-blocks"></div></section>
  </main>`;

const view = { info: null, mem: null, fees: null, proj: null, blocks: [], diff: null, live: false, error: '', centered: false };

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

function apply(d) {
  if (d.info) view.info = d.info;
  if (d.mempool) view.mem = d.mempool;
  if (d.fees) view.fees = d.fees;
  if (d.projected) view.proj = d.projected;
  if (d.blocks) view.blocks = d.blocks;
  if (d.difficulty) view.diff = d.difficulty;
  view.error = '';
  render();
}

const rate = (v) => (Number.isInteger(v) || v >= 100 ? String(Math.round(v)) : v.toFixed(v >= 10 ? 1 : 2));
const vbytes = (n) => (n >= 1e6 ? (n / 1e6).toFixed(2) + ' MvB' : n >= 1e3 ? (n / 1e3).toFixed(1) + ' kvB' : n + ' vB');
const wbytes = (n) => (n >= 1e6 ? (n / 1e6).toFixed(2) + ' MB' : n >= 1e3 ? (n / 1e3).toFixed(1) + ' kB' : n + ' B');
const dur = (s) => { s = Math.max(0, Math.round(s)); return s < 90 ? s + 's' : s < 5400 ? Math.round(s / 60) + ' min' : s < 172800 ? (s / 3600).toFixed(1) + ' h' : (s / 86400).toFixed(1) + ' d'; };
const stamp = (t) => (t ? new Date(t * 1000).toISOString().replace('T', ' ').slice(0, 16) + ' UTC' : '-');
const fillPct = (x) => Math.max(0, Math.min(100, x * 100));
// neon hue by fee rate: cheap is cyan, expensive runs through violet and magenta to red
const hueOf = (r) => Math.round(190 + Math.min(1, Math.log2(r + 1) / 9) * 170);
// the CSP forbids style attributes, custom properties are set through the CSSOM
const paint = (root) => root.querySelectorAll('[data-h],[data-f],[data-w],[data-p]').forEach((el) => {
  for (const k of ['h', 'f', 'w', 'p']) if (el.dataset[k] !== undefined) el.style.setProperty('--' + k, el.dataset[k]);
});
const kv = (k, v, cls) => `<div class="kv"><span class="k">${esc(k)}</span><span class="v ${cls || ''}">${v}</span></div>`;
const meter = (frac, cells) => {
  const on = Math.round(Math.max(0, Math.min(1, frac)) * cells);
  return `<div class="meter" role="img" aria-label="${Math.round(frac * 100)} percent">${Array.from({ length: cells }, (_, i) => `<i${i < on ? ' class="on"' : ''}></i>`).join('')}</div>`;
};

const searchHtml = () => '<form class="xsearch" role="search"><input type="search" name="q" placeholder="block height, block hash or transaction id" autocomplete="off" spellcheck="false" maxlength="100" aria-label="Search"><button type="submit">GO</button><span class="xmsg" role="status"></span></form>';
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
      else if (r.type === 'address') msg.textContent = 'address pages need the address index, which is not built yet';
      else msg.textContent = r.reason === 'above the tip' ? 'that height is above the chain tip' : 'nothing found (transactions of older blocks are pruned or not indexed, search a block or a recent transaction)';
    } catch (err) { msg.textContent = 'search failed (' + err.message + ')'; }
  });
}

function tile(kind, b, i) {
  const h = hueOf(b.medianFee || 0), f = fillPct(b.fill);
  const head = kind === 'proj' ? (i === 0 ? 'NEXT' : '+' + i) : '#' + num(b.height);
  const when = kind === 'proj' ? 'in ~' + dur((i + 1) * 60) : ago(b.time) + ' ago';
  const range = b.feeRange ? `${rate(b.feeRange[0])} - ${rate(b.feeRange[1])}` : '-';
  const href = kind === 'conf' ? ` href="/block/${esc(b.hash)}"` : '';
  return `<${kind === 'conf' ? 'a' : 'article'} class="tile ${kind}"${href} data-h="${h}" data-f="${f}%" aria-label="${kind === 'proj' ? 'projected block ' + (i + 1) : 'block ' + b.height}">
    <header><b>${esc(head)}</b><span>${esc(when)}</span></header>
    <div class="tank" aria-hidden="true"><i></i><em>${f.toFixed(f < 10 ? 1 : 0)}%</em></div>
    <div class="med">~${rate(b.medianFee || 0)}<small> l/vB</small></div>
    <dl><dt>range</dt><dd>${range}</dd><dt>txs</dt><dd>${num(b.nTx)}</dd><dt>fees</dt><dd>${coins(b.totalFees)}</dd>${kind === 'conf' ? `<dt>size</dt><dd>${wbytes(b.size)}</dd>` : `<dt>weight</dt><dd>${(b.weight / 1000).toFixed(0)}k</dd>`}</dl>
  </${kind === 'conf' ? 'a' : 'article'}>`;
}

function renderStrip() {
  const i = view.info, p = view.proj;
  if (!i || !p) return;
  const proj = p.blocks.map((b, n) => tile('proj', b, n)).reverse().join('');
  const rest = p.rest.nTx ? `<article class="tile rest"><header><b>BACKLOG</b></header><div class="med">${num(p.rest.nTx)}<small> tx</small></div><dl><dt>weight</dt><dd>${(p.rest.weight / 1e6).toFixed(2)}M</dd><dt>fees</dt><dd>${coins(p.rest.totalFees)}</dd></dl></article>` : '';
  const age = Date.now() / 1000 - i.tip.time;
  const ring = Math.min(1, age / 60);
  const tipcol = `<div class="tipcol" aria-label="chain tip"><span class="tl">TIP</span><b>${num(i.tip.height)}</b><div class="ring" data-p="${(ring * 100).toFixed(1)}%"><i>${hms(age).slice(3)}</i></div><span class="tl">since last block</span></div>`;
  const conf = view.blocks.map((b) => tile('conf', b)).join('');
  const el = $('#strip');
  const keep = el.scrollLeft, atEnd = !view.centered;
  el.innerHTML = rest + proj + tipcol + conf;
  paint(el);
  if (atEnd) {
    const t = el.querySelector('.tipcol');
    if (t) el.scrollLeft = Math.max(0, t.offsetLeft - el.clientWidth / 2 + t.offsetWidth / 2);
    view.centered = true;
  } else el.scrollLeft = keep;
}

function renderBoxes() {
  const i = view.info, m = view.mem, f = view.fees, d = view.diff;
  if (f) {
    $('#x-fees').innerHTML = [
      kv('next block', rate(f.fastestFee), 'hl'), kv('30 minutes', rate(f.halfHourFee)), kv('1 hour', rate(f.hourFee)),
      kv('economy', rate(f.economyFee)), kv('minimum', rate(f.minimumFee)),
      f.estimated ? '' : '<p class="warn">the node has too little data for estimates, the minimum is shown</p>',
    ].join('');
  }
  if (d) {
    const e = d.epoch;
    const dir = e.changePct >= 0 ? 'ok' : 'warn';
    const testnet = view.info && view.info.minDifficultyRule;
    $('#x-epoch').innerHTML = meter(e.progress, 24) + (testnet ? '<p class="warn">this network allows minimum difficulty blocks, the forecast is only a rough guide</p>' : '') + [
      kv('progress', `${num(e.blocksIn)} / ${num(e.blocksTotal)} (${pct(e.progress)})`),
      kv('expected change', (e.changePct >= 0 ? '+' : '') + e.changePct.toFixed(2) + '%', dir),
      kv('remaining', `${num(e.remainingBlocks)} blocks, ${dur(e.estTime - Date.now() / 1000)}`),
      kv('adjustment', stamp(e.estTime)),
      kv('difficulty', fmtDiff(d.difficulty)),
    ].join('');
    const h = d.halving, subsidy = (l) => coins(l) + ' ELEK';
    const total = 2102400, done = total - h.remainingBlocks;
    $('#x-halving').innerHTML = meter(done / total, 24) + [
      kv('subsidy now', subsidy(h.subsidy), 'hl'), kv('after halving', subsidy(h.nextSubsidy)),
      kv('at block', num(h.nextHeight)), kv('remaining', `${num(h.remainingBlocks)} blocks, ${dur(h.estTime - Date.now() / 1000)}`),
      kv('date', stamp(h.estTime)),
    ].join('');
  }
  if (m) {
    $('#x-mempool').innerHTML = [
      kv('pending', num(m.count) + ' tx', 'hl'), kv('size', vbytes(m.vsize)), kv('total fees', coins(m.totalFees) + ' ELEK'),
      kv('min rate', rate(m.minFee) + ' lepton/vB'), kv('updated', m.histogramAt ? ago(m.histogramAt) + ' ago' : '-'),
    ].join('');
  }
  if (i) {
    const days = (i.tip.height - i.retentionFromHeight) / 1440, kept = i.pruneDepth;
    const state = !i.connected ? ['err', 'node unreachable'] : i.syncing ? ['warn', 'node is syncing'] : ['ok', 'connected'];
    $('#x-chain').innerHTML = [
      kv('network', `${esc(i.network)} (chain ${esc(i.chain || '?')})`), kv('tip', `<span class="hash">${esc(i.tip.hash)}</span>`),
      kv('node', esc(state[1]), state[0]), kv('history', `from block ${num(i.retentionFromHeight)}, about ${days >= 2 ? Math.round(days) + ' days' : Math.round(days * 24) + ' hours'}`),
      `<p class="dim">older blocks are pruned (mandatory on Elektron Net, the last ${num(kept)} blocks are kept)</p>`, kv('release', esc(i.release)),
      view.live ? '' : '<p class="warn">live feed reconnecting ...</p>',
    ].join('');
  }
}

function renderHistogram() {
  const m = view.mem;
  if (!m) return;
  const rows = m.histogram.filter((b) => b.count > 0).reverse();
  if (!rows.length) { $('#x-hist').innerHTML = '<p class="dim">the mempool is empty</p>'; return; }
  const max = Math.max(...rows.map((b) => b.vsize));
  const hist = $('#x-hist');
  hist.innerHTML = `<div class="hist">${rows.map((b) => `<div class="hr" data-h="${hueOf(b.fee)}" data-w="${fillPct(b.vsize / max).toFixed(1)}%"><span class="fr">&ge; ${rate(b.fee)}</span><span class="bar"><i></i></span><span class="sz">${vbytes(b.vsize)}</span><span class="tx">${num(b.count)} tx</span></div>`).join('')}</div>`;
  paint(hist);
}

function renderBlocks() {
  const bl = view.blocks;
  if (!bl.length) { $('#x-blocks').innerHTML = '<p class="dim">no blocks yet</p>'; return; }
  const cols = ['height', 'age', 'time', 'txs', 'size', 'fill', 'fees', 'median', 'range', 'reward'];
  $('#x-blocks').innerHTML = `<table class="xt"><thead><tr>${cols.map((c) => `<th>${c}</th>`).join('')}</tr></thead><tbody>${bl.map((b) => {
    const cells = [num(b.height), ago(b.time) + ' ago', stamp(b.time), num(b.nTx), wbytes(b.size), pct(b.fill), coins(b.totalFees), rate(b.medianFee) + ' l/vB', `${rate(b.feeRange[0])} - ${rate(b.feeRange[1])}`, coins(b.subsidy + b.totalFees)];
    return `<tr>${cells.map((c, n) => `<td data-label="${cols[n]}">${n === 0 ? `<a href="/block/${esc(b.hash)}">${esc(c)}</a>` : esc(c)}</td>`).join('')}</tr>`;
  }).join('')}</tbody></table>`;
}

function render() {
  const i = view.info;
  if (!i) {
    $('#strip').innerHTML = `<p class="${view.error ? 'err' : 'dim'}">${esc(view.error || 'connecting ...')}</p>`;
    return;
  }
  $('#pool-name').textContent = i.name;
  document.title = pageTitle('Mempool', i.name);
  const age = Date.now() / 1000 - i.tip.time;
  const state = !i.connected ? 'node unreachable' : i.syncing ? 'node is syncing' : 'connected';
  const m = view.mem, f = view.fees;
  $('#statusline').innerHTML = [
    `<span>net <b>${esc(i.network)}</b></span>`, `<span>height <b>${num(i.tip.height)}</b></span>`, `<span>tip age <b>${hms(age)}</b></span>`,
    m ? `<span>mempool <b>${num(m.count)} tx</b></span>` : '', f ? `<span>next block <b>${rate(f.fastestFee)} l/vB</b></span>` : '',
    `<span class="${i.connected && !i.syncing ? 'ok' : 'warn'}">node <b>${state}</b></span>`,
  ].join('');
  renderStrip();
  renderBoxes();
  renderHistogram();
  renderBlocks();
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
  source.onerror = () => { view.live = false; renderBoxes(); };
}

async function boot() {
  try {
    const [info, mempool, fees, projected, blocks, difficulty] = await Promise.all([get('/info'), get('/mempool'), get('/fees'), get('/mempool/blocks'), get('/blocks'), get('/difficulty')]);
    apply({ info, mempool, fees, projected, blocks, difficulty });
  } catch (e) {
    view.error = 'the explorer does not answer (' + e.message + ')';
    render();
  }
  const tag = $('#mode-tag');
  tag.textContent = 'LIVE';
  tag.className = 'tag live';
  $('#who').textContent = 'photon';
  openFeed();
  timers.push(setInterval(tick, 1000));
}

// shared with the block and transaction views (blocks.js)
window.Ex = { get, rate, vbytes, wbytes, dur, stamp, fillPct, hueOf, paint, kv, meter, tile, searchHtml, bindSearch };

function mount(root) {
  root.innerHTML = TEMPLATE();
  Ex.bindSearch(root);
  view.centered = false;
  boot();
}
function unmount() {
  if (source) { source.close(); source = null; }
  view.live = false;
  timers.splice(0).forEach(clearInterval);
  offs.splice(0).forEach((f) => f());
}
return { mount, unmount };
})();
