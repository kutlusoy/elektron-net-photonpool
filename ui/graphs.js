window.Views = window.Views || {};
(() => {
'use strict';
const { get, kv, meter, paint, stamp } = window.Ex;
const RANGES = ['6h', '1d', '7d', '30d', 'all'];
const BLOCK_CAP = 4_000_000;

// ---------- line chart on a canvas, colors from the theme ----------
const Plot = (() => {
  const css = (n) => getComputedStyle(document.body).getPropertyValue(n).trim() || '#0ff';
  const clock = (t, span) => { const d = new Date(t * 1000).toISOString(); return span <= 2 * 86400 ? d.slice(11, 16) : d.slice(5, 10); };

  function mount(canvas, tip, opt) {
    let pts = [], hover = -1, geo = null;
    function draw() {
      const dpr = window.devicePixelRatio || 1, W = canvas.clientWidth, H = canvas.clientHeight;
      canvas.width = Math.max(1, Math.round(W * dpr));
      canvas.height = Math.max(1, Math.round(H * dpr));
      const g = canvas.getContext('2d');
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, W, H);
      const c1 = css('--c1'), c2 = css('--c2'), dim = css('--dim');
      const R = 10, T = 10, B = 20;
      geo = null;
      if (!pts.length) { g.fillStyle = dim; g.font = '12px monospace'; g.fillText(T_('no data yet'), 16, H / 2); return; }
      const vs = pts.map((p) => p.v);
      let hi = Math.max(...vs, opt.ref || 0), lo = opt.zero ? 0 : Math.min(...vs);
      if (hi === lo) { hi += Math.abs(hi) * .1 || 1; if (!opt.zero) lo -= Math.abs(lo) * .1; }
      hi += (hi - lo) * .08;
      g.font = '11px monospace';
      const L = Math.ceil(Math.max(...[0, 1, 2, 3, 4].map((i) => g.measureText(opt.fmt(lo + ((hi - lo) * i) / 4)).width))) + 14;
      const t0 = pts[0].t, t1 = pts[pts.length - 1].t, span = Math.max(1, t1 - t0);
      const X = (t) => (pts.length === 1 ? L + (W - L - R) / 2 : L + ((t - t0) / span) * (W - L - R));
      const Y = (v) => T + (1 - (v - lo) / (hi - lo)) * (H - T - B);
      geo = { X, Y };
      g.font = '11px monospace';
      g.lineWidth = 1;
      for (let i = 0; i <= 4; i++) {
        const v = lo + ((hi - lo) * i) / 4, y = Y(v);
        g.strokeStyle = 'rgba(255,255,255,.07)';
        g.beginPath(); g.moveTo(L, y); g.lineTo(W - R, y); g.stroke();
        g.fillStyle = dim; g.textAlign = 'right'; g.fillText(opt.fmt(v), L - 6, y + 4);
      }
      g.textAlign = 'center';
      for (let i = 0; i < 4; i++) { const t = t0 + (span * i) / 3; g.fillStyle = dim; g.fillText(clock(t, span), Math.min(W - 18, Math.max(L + 14, X(t))), H - 5); }
      if (opt.ref) { g.strokeStyle = c2; g.setLineDash([5, 4]); g.beginPath(); g.moveTo(L, Y(opt.ref)); g.lineTo(W - R, Y(opt.ref)); g.stroke(); g.setLineDash([]); }
      const grad = g.createLinearGradient(0, T, 0, H - B);
      grad.addColorStop(0, c1 + '55'); grad.addColorStop(1, c1 + '00');
      g.beginPath();
      pts.forEach((p, i) => (i ? g.lineTo(X(p.t), Y(p.v)) : g.moveTo(X(p.t), Y(p.v))));
      g.lineTo(X(t1), Y(lo)); g.lineTo(X(t0), Y(lo)); g.closePath();
      g.fillStyle = grad; g.fill();
      g.beginPath();
      pts.forEach((p, i) => (i ? g.lineTo(X(p.t), Y(p.v)) : g.moveTo(X(p.t), Y(p.v))));
      g.strokeStyle = c1; g.lineWidth = 2; g.shadowColor = c1; g.shadowBlur = 10; g.stroke(); g.shadowBlur = 0;
      if (pts.length <= 40) pts.forEach((p) => { g.fillStyle = c1; g.beginPath(); g.arc(X(p.t), Y(p.v), 2.5, 0, 7); g.fill(); });
      if (hover >= 0 && pts[hover]) {
        const p = pts[hover];
        g.strokeStyle = c2; g.lineWidth = 1; g.beginPath(); g.moveTo(X(p.t), T); g.lineTo(X(p.t), H - B); g.stroke();
        g.fillStyle = '#fff'; g.beginPath(); g.arc(X(p.t), Y(p.v), 4, 0, 7); g.fill();
      }
    }
    function at(e) {
      if (!geo || !pts.length) return -1;
      const x = e.clientX - canvas.getBoundingClientRect().left;
      let best = 0;
      pts.forEach((p, i) => { if (Math.abs(geo.X(p.t) - x) < Math.abs(geo.X(pts[best].t) - x)) best = i; });
      return best;
    }
    const show = (i) => { hover = i; tip.textContent = i >= 0 ? `${opt.fmt(pts[i].v)} | ${new Date(pts[i].t * 1000).toISOString().replace('T', ' ').slice(0, 16)} UTC` : ''; draw(); };
    canvas.addEventListener('pointermove', (e) => show(at(e)));
    canvas.addEventListener('pointerleave', () => show(-1));
    canvas.addEventListener('click', (e) => show(at(e)));
    return { set(p) { pts = p; hover = -1; tip.textContent = ''; draw(); }, redraw: draw };
  }
  return { mount };
})();
const T_ = (s, v) => window.T(s, v);

const unit = (v, units, base) => { let i = 0; while (v >= base && i < units.length - 1) { v /= base; i++; } return v.toFixed(v < 10 ? 2 : v < 100 ? 1 : 0) + ' ' + units[i]; };
const FMT = {
  hash: (v) => unit(v, ['H/s', 'kH/s', 'MH/s', 'GH/s', 'TH/s', 'PH/s', 'EH/s'], 1000),
  diff: (v) => (v < 1 ? v.toPrecision(2) : fmtDiff(v)),
  sec: (v) => (v >= 90 ? (v / 60).toFixed(1) + ' min' : v.toFixed(v < 10 ? 2 : 0) + ' s'),
  pct: (v) => v.toFixed(v < 1 ? 3 : v < 10 ? 1 : 0) + '%',
  elek: (v) => (v < 100000 ? Math.round(v) + ' lepton' : coins(Math.round(v)) + ' ELEK'),
  int: (v) => (v < 10 ? v.toFixed(1) : num(v)),
  bytes: (v) => unit(v, ['B', 'kB', 'MB', 'GB'], 1024),
};

// bucket of the blocks endpoint to a point of each series
const interval = (p) => (p.n > 1 && p.last > p.first ? (p.last - p.first) / (p.n - 1) : null);
const SERIES = [
  { id: 'hashrate', title: 'HASH RATE', fmt: FMT.hash, of: (p) => { const i = interval(p); return i ? (p.difficulty * 4294967296) / i : null; } },
  { id: 'difficulty', title: 'DIFFICULTY', fmt: FMT.diff, of: (p) => p.difficulty },
  { id: 'interval', title: 'BLOCK INTERVAL', fmt: FMT.sec, of: interval, ref: 60 },
  { id: 'fill', title: 'BLOCK FILL', fmt: FMT.pct, zero: true, of: (p) => (p.weight / BLOCK_CAP) * 100 },
  { id: 'fees', title: 'FEES PER BLOCK', fmt: FMT.elek, zero: true, of: (p) => p.fees },
  { id: 'txs', title: 'TRANSACTIONS PER BLOCK', fmt: FMT.int, zero: true, of: (p) => p.txs },
  { id: 'pq', title: 'POST-QUANTUM SPENDS', fmt: FMT.int, zero: true, of: (p) => p.pqSpends },
];
const MEMPOOL = [
  { id: 'mcount', title: 'PENDING TRANSACTIONS', fmt: FMT.int, zero: true, of: (p) => p.count },
  { id: 'msize', title: 'MEMPOOL SIZE', fmt: FMT.bytes, zero: true, of: (p) => p.vsize },
  { id: 'mfees', title: 'PENDING FEES', fmt: FMT.elek, zero: true, of: (p) => p.fees },
];

const tabs = (cur, list) => `<nav class="subtabs" role="group" aria-label="${esc(T('Range'))}">${list.map((r) => `<button type="button" data-range="${r}" class="${r === cur ? 'on' : ''}">${esc(r === 'all' ? T('ALL') : r.toUpperCase())}</button>`).join('')}</nav>`;
const card = (s) => `<section class="xb gcard" aria-label="${esc(T(s.title))}"><h2><span>${esc(T(s.title))}</span><em id="gv-${s.id}"></em></h2><div><div class="gwrap"><canvas id="gc-${s.id}" aria-label="${esc(T(s.title))}"></canvas></div><div class="tip" id="gt-${s.id}" role="status"></div><details><summary>${esc(T('data table'))}</summary><div id="gd-${s.id}" class="gdata"></div></details></div></section>`;

function chrome() {
  const i = Modules.info;
  if (i) $('#pool-name').textContent = i.name;
  $('#who').textContent = 'photon';
  const tag = $('#mode-tag');
  tag.textContent = 'LIVE';
  tag.className = 'tag live';
}

/* ---------- graphs ---------- */
Views.graphs = (() => {
  const timers = [];
  let range = '1d', plots = {}, ro = null;

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <div class="xhead"><h1 class="xh"><span>${esc(T('GRAPHS'))}</span></h1>${tabs(range, RANGES)}</div>
      <p class="warn" id="g-note" hidden></p>
      <div class="gg">${[...SERIES, ...MEMPOOL].map(card).join('')}</div>
    </main>`;

  function fill(list, points) {
    for (const s of list) {
      const pts = points.map((p) => ({ t: p.t, v: s.of(p) })).filter((p) => p.v != null && Number.isFinite(p.v));
      plots[s.id].set(pts);
      const last = pts[pts.length - 1];
      $('#gv-' + s.id).textContent = last ? s.fmt(last.v) : '';
      $('#gd-' + s.id).innerHTML = `<table class="xt"><thead><tr><th>${esc(T('time'))}</th><th>${esc(T('value'))}</th></tr></thead><tbody>${pts.slice().reverse().map((p) => `<tr><td>${esc(stamp(p.t))}</td><td>${esc(s.fmt(p.v))}</td></tr>`).join('')}</tbody></table>`;
    }
  }

  async function load() {
    const note = $('#g-note');
    try {
      const [g, m] = await Promise.all([get('/graphs?range=' + range), get('/graphs/mempool?range=' + range)]);
      note.hidden = true;
      fill(SERIES, g.points);
      fill(MEMPOOL, m.points);
      const i = Modules.info || {};
      $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc(i.network || '')}</b></span><span>${esc(T('range'))} <b>${esc(range)}</b></span><span>${esc(T('blocks'))} <b>${num(g.points.reduce((a, p) => a + p.n, 0))}</b></span>`;
    } catch (e) {
      note.hidden = false;
      note.textContent = T('the history store is not available') + ' (' + e.message + ')';
    }
  }

  function mount(root) {
    chrome();
    document.title = pageTitle(T('Graphs'));
    plots = {};
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    for (const s of [...SERIES, ...MEMPOOL]) plots[s.id] = Plot.mount($('#gc-' + s.id), $('#gt-' + s.id), { fmt: s.fmt, zero: s.zero, ref: s.ref });
    root.addEventListener('click', (e) => {
      const b = e.target.closest && e.target.closest('[data-range]');
      if (!b) return;
      range = b.dataset.range;
      root.querySelectorAll('[data-range]').forEach((x) => x.classList.toggle('on', x === b));
      load();
    });
    if (window.ResizeObserver) { ro = new ResizeObserver(() => Object.values(plots).forEach((p) => p.redraw())); ro.observe(root); }
    Modules.ready.then(load);
    timers.push(setInterval(load, 30000));
  }
  function unmount() { if (ro) { ro.disconnect(); ro = null; } timers.splice(0).forEach(clearInterval); }
  return { mount, unmount };
})();

/* ---------- mining ---------- */
Views.mining = (() => {
  const timers = [];
  let range = '1d', plot = null, ro = null;

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <div class="xhead"><h1 class="xh"><span>${esc(T('MINING'))}</span></h1>${tabs(range, ['1d', '7d', '30d', 'all'])}</div>
      <p class="warn" id="m-note" hidden></p>
      <div class="xg" id="m-boxes"></div>
      <section class="xb xw gcard" aria-label="${esc(T('HASH RATE'))}"><h2><span>${esc(T('HASH RATE'))}</span><em id="m-hv"></em></h2><div><div class="gwrap"><canvas id="m-gc" aria-label="${esc(T('HASH RATE'))}"></canvas></div><div class="tip" id="m-gt" role="status"></div></div></section>
      <section class="xb xw" aria-label="${esc(T('Miners'))}"><h2><span>${esc(T('MINERS'))}</span><em>${esc(T('by registered pool, else coinbase tag, else payout address'))}</em></h2><div id="m-miners"></div></section>
    </main>`;

  function boxes(d) {
    const t = d.total, n = t.blocks;
    const gap = n > 1 && t.last > t.first ? (t.last - t.first) / (n - 1) : null;
    const hash = gap ? (t.difficulty * 4294967296) / gap : null;
    $('#m-boxes').innerHTML = `<section class="xb"><h2><span>${esc(T('NETWORK'))}</span><em>${esc(range === 'all' ? T('whole history') : range)}</em></h2><div>${[
      kv(T('hash rate'), hash ? `<span class="hl">${FMT.hash(hash)}</span>` : '-'), kv(T('difficulty'), FMT.diff(t.difficulty)), kv(T('blocks'), num(n)), kv(T('block interval'), gap ? FMT.sec(gap) : '-'),
      kv(T('fees'), FMT.elek(t.fees)), kv(T('miners'), num(d.miners.length)),
    ].join('')}</div></section>`;
    const i = Modules.info || {};
    $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc(i.network || '')}</b></span><span>${esc(T('blocks'))} <b>${num(n)}</b></span><span>${esc(T('miners'))} <b>${num(d.miners.length)}</b></span>`;
  }

  function miners(d) {
    const n = d.total.blocks || 1;
    if (!d.miners.length) { $('#m-miners').innerHTML = `<p class="dim">${esc(T('no blocks in this range'))}</p>`; return; }
    const rows = d.miners.map((m, i) => {
      const name = m.kind === 'pool' ? `<span class="poolname">${esc(m.key)}</span> <em class="regtag">${esc(T('REGISTRY'))}</em>` : m.kind === 'unknown' ? span('dim', T('unknown')) : m.kind === 'address' ? `<a class="addr" href="/address/${esc(m.key)}">${esc(short(m.key, 10, 6))}</a>` : esc(m.key);
      const via = m.kind === 'tag' && m.address ? `<a class="addr dim" href="/address/${esc(m.address)}">${esc(short(m.address, 10, 6))}</a>` : '';
      return `<tr><td data-label="#">${i + 1}</td><td data-label="${esc(T('miner'))}">${name} ${via}</td><td data-label="${esc(T('blocks'))}">${num(m.blocks)}</td><td data-label="${esc(T('share'))}" class="share">${meter(m.blocks / n, 12)} ${pct(m.blocks / n)}</td><td data-label="${esc(T('fees'))}">${coins(m.fees)}</td><td data-label="${esc(T('last block'))}"><a href="/block/${esc(m.lastHeight)}">${num(m.lastHeight)}</a></td></tr>`;
    }).join('');
    $('#m-miners').innerHTML = `<table class="xt"><thead><tr><th>#</th><th>${esc(T('miner'))}</th><th>${esc(T('blocks'))}</th><th>${esc(T('share'))}</th><th>${esc(T('fees'))}</th><th>${esc(T('last block'))}</th></tr></thead><tbody>${rows}</tbody></table>`;
    paint($('#m-miners'));
  }

  async function load() {
    const note = $('#m-note');
    try {
      const [d, g] = await Promise.all([get('/mining?range=' + range), get('/graphs?range=' + range)]);
      note.hidden = true;
      boxes(d);
      miners(d);
      const pts = g.points.map((p) => ({ t: p.t, v: SERIES[0].of(p) })).filter((p) => p.v != null && Number.isFinite(p.v));
      plot.set(pts);
      $('#m-hv').textContent = pts.length ? FMT.hash(pts[pts.length - 1].v) : '';
    } catch (e) {
      note.hidden = false;
      note.textContent = T('the history store is not available') + ' (' + e.message + ')';
    }
  }

  function mount(root) {
    chrome();
    document.title = pageTitle(T('Mining'));
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    plot = Plot.mount($('#m-gc'), $('#m-gt'), { fmt: FMT.hash, zero: true });
    root.addEventListener('click', (e) => {
      const b = e.target.closest && e.target.closest('[data-range]');
      if (!b) return;
      range = b.dataset.range;
      root.querySelectorAll('[data-range]').forEach((x) => x.classList.toggle('on', x === b));
      load();
    });
    if (window.ResizeObserver) { ro = new ResizeObserver(() => plot.redraw()); ro.observe($('#m-gc').parentElement); }
    Modules.ready.then(load);
    timers.push(setInterval(load, 30000));
  }
  function unmount() { if (ro) { ro.disconnect(); ro = null; } timers.splice(0).forEach(clearInterval); }
  return { mount, unmount };
})();
})();
