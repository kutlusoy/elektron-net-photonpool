window.Views = window.Views || {};
Views.mempool = (() => {
'use strict';
const timers = [], offs = [];
let source = null;
const on = (t, ev, fn) => { t.addEventListener(ev, fn); offs.push(() => t.removeEventListener(ev, fn)); };
const TEMPLATE = `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
  <main class="grid mem">
    <section class="pane p-chain" aria-label="Chain"><h2><span>CHAIN</span></h2><pre id="pane-chain"></pre></section>
    <section class="pane p-mempool" aria-label="Mempool"><h2><span>MEMPOOL</span></h2><pre id="pane-mempool"></pre></section>
    <section class="pane p-fees" aria-label="Fees"><h2><span>FEES</span><em>lepton per vbyte</em></h2><pre id="pane-fees"></pre></section>
    <section class="pane p-feehist" aria-label="Fee histogram"><h2><span>FEE HISTOGRAM</span><em>pending transactions by fee rate</em></h2><pre id="pane-feehist"></pre></section>
  </main>`;

const view = { info: null, mem: null, fees: null, live: false, error: '' };
const PRUNE_DAYS = (blocks) => blocks / 1440;

async function get(path) {
  const r = await fetch('/explorer/v1' + path, { cache: 'no-store' });
  if (!r.ok) throw new Error('HTTP ' + r.status);
  return r.json();
}

function apply(d) {
  if (d.info) view.info = d.info;
  if (d.mempool) view.mem = d.mempool;
  if (d.fees) view.fees = d.fees;
  view.error = '';
  render();
}

const rate = (v) => (Number.isInteger(v) || v >= 100 ? String(Math.round(v)) : v.toFixed(v >= 10 ? 1 : 2));
const vbytes = (n) => (n >= 1e6 ? (n / 1e6).toFixed(2) + ' MvB' : n >= 1e3 ? (n / 1e3).toFixed(1) + ' kvB' : n + ' vB');

function render() {
  const i = view.info;
  if (!i) {
    $('#pane-chain').innerHTML = span(view.error ? 'err' : 'dim', view.error || 'connecting ...');
    return;
  }
  $('#pool-name').textContent = i.name;
  document.title = pageTitle('Mempool', i.name);
  const age = Date.now() / 1000 - i.tip.time;
  const state = !i.connected ? ['err', 'node unreachable'] : i.syncing ? ['warn', 'node is syncing'] : ['ok', 'connected'];
  const m = view.mem, f = view.fees;
  $('#statusline').innerHTML = [
    `<span>net <b>${esc(i.network)}</b></span>`,
    `<span>height <b>${num(i.tip.height)}</b></span>`,
    `<span>tip age <b>${hms(age)}</b></span>`,
    m ? `<span>mempool <b>${num(m.count)} tx</b></span>` : '',
    f ? `<span>next block <b>${rate(f.fastestFee)} l/vB</b></span>` : '',
    `<span class="${state[0] === 'ok' ? 'ok' : 'warn'}">node <b>${state[1]}</b></span>`,
  ].join('');
  const days = PRUNE_DAYS(i.tip.height - i.retentionFromHeight);
  $('#pane-chain').innerHTML = [
    `${span('dim', 'network   ')}${esc(i.network)} (chain ${esc(i.chain || '?')})`,
    `${span('dim', 'height    ')}${span('hl', num(i.tip.height))}`,
    `${span('dim', 'tip       ')}${esc(wide('chain') ? i.tip.hash : short(i.tip.hash))}`,
    `${span('dim', 'tip age   ')}${hms(age)}`,
    `${span('dim', 'node      ')}${span(state[0], state[1])}`,
    `${span('dim', 'history   ')}from block ${num(i.retentionFromHeight)} (about ${Math.round(days)} days)`,
    `${span('dim', '          ')}older blocks are pruned`,
    `${span('dim', 'release   ')}${esc(i.release)}`,
    view.live ? '' : span('warn', 'live feed reconnecting ...'),
  ].filter(Boolean).join('\n');
  if (m) {
    $('#pane-mempool').innerHTML = [
      `${span('dim', 'pending   ')}${span('hl', num(m.count))} transactions`,
      `${span('dim', 'size      ')}${vbytes(m.vsize)}`,
      `${span('dim', 'fees      ')}${coins(m.totalFees)} ELEK`,
      `${span('dim', 'min rate  ')}${rate(m.minFee)} lepton/vB (the node refuses less)`,
      `${span('dim', 'updated   ')}${m.histogramAt ? ago(m.histogramAt) + ' ago' : '-'}`,
    ].join('\n');
  }
  if (f) {
    $('#pane-fees').innerHTML = [
      `${span('dim', 'next block  ')}${span('hl', lpad(rate(f.fastestFee), 7))}`,
      `${span('dim', '30 minutes  ')}${lpad(rate(f.halfHourFee), 7)}`,
      `${span('dim', '1 hour      ')}${lpad(rate(f.hourFee), 7)}`,
      `${span('dim', 'economy     ')}${lpad(rate(f.economyFee), 7)}`,
      `${span('dim', 'minimum     ')}${lpad(rate(f.minimumFee), 7)}`,
      f.estimated ? '' : span('warn', 'the node has too little data for estimates, the minimum is shown'),
    ].filter(Boolean).join('\n');
  }
  renderHistogram();
}

function renderHistogram() {
  const m = view.mem;
  if (!m) return;
  const rows = m.histogram.filter((b) => b.count > 0).reverse();
  if (!rows.length) {
    $('#pane-feehist').innerHTML = span('dim', 'the mempool is empty');
    return;
  }
  const max = Math.max(...rows.map((b) => b.vsize)), full = wide('feehist');
  const w = full ? 50 : matchMedia('(max-width: 720px)').matches ? 8 : 28;
  const head = span('dim', pad('fee rate', 10) + pad('', w + 2) + lpad('size', 10) + lpad('tx', 6));
  $('#pane-feehist').innerHTML = [head, ...rows.map((b) => `${pad('>= ' + rate(b.fee), 10)}${bar(b.vsize / max, w, 'c1')}  ${lpad(vbytes(b.vsize), 10)}${lpad(num(b.count), 6)}`)].join('\n');
}

function openFeed() {
  if (!window.EventSource) return;
  source = new EventSource('/explorer/v1/events');
  source.addEventListener('snapshot', (e) => { view.live = true; try { apply(JSON.parse(e.data)); } catch (_) { /* keep the last data */ } });
  source.onerror = () => { view.live = false; render(); };
}

async function boot() {
  try {
    const [info, mempool, fees] = await Promise.all([get('/info'), get('/mempool'), get('/fees')]);
    apply({ info, mempool, fees });
  } catch (e) {
    view.error = 'the explorer does not answer (' + e.message + ')';
    render();
  }
  const tag = $('#mode-tag');
  tag.textContent = 'LIVE';
  tag.className = 'tag live';
  $('#who').textContent = 'photon';
  openFeed();
  timers.push(setInterval(render, 1000));
}

function mount(root) {
  root.innerHTML = TEMPLATE;
  on(document, 'depthchange', () => { try { render(); } catch (_) { /* no data yet */ } });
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
