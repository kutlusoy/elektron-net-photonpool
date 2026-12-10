window.Views = window.Views || {};
(() => {
'use strict';
const { get, kv, meter, paint, stamp, dur } = window.Ex;
const Ex = window.Ex;
const RANGES = ['6h', '1d', '7d', '30d', 'all'];
const BLOCK_CAP = 4_000_000;

// ---------- line chart on a canvas, colors from the theme ----------
const Plot = (() => {
  const css = (n) => getComputedStyle(document.body).getPropertyValue(n).trim() || '#0ff';
  const clock = (t, span) => { const d = dparts(t); return span <= 2 * 86400 ? `${d[3]}:${d[4]}` : `${d[1]}-${d[2]}`; };

  function mount(canvas, tip, opt) {
    let pts = [], hover = -1, geo = null;
    const ft = window.Ex.floatTip(canvas.parentElement);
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
    const show = (i, e) => {
      hover = i;
      tip.textContent = i >= 0 ? `${opt.fmt(pts[i].v)} | ${fmtStamp(pts[i].t)}` : '';
      if (i >= 0 && e) ft.show(`<b>${esc(fmtStamp(pts[i].t))}</b><div class="kv"><span class="k">${esc(opt.label || T_('value'))}</span><span class="v">${esc(opt.fmt(pts[i].v))}</span></div>`, e);
      else ft.hide();
      draw();
    };
    canvas.addEventListener('pointermove', (e) => show(at(e), e));
    canvas.addEventListener('pointerleave', () => show(-1));
    canvas.addEventListener('click', (e) => show(at(e), e));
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
  elek: (v) => (v < 100000 ? Math.round(v) + ' lepton' : amt(Math.round(v)) + ' ' + unitName()),
  int: (v) => (v < 10 ? v.toFixed(1) : num(v)),
  bytes: (v) => unit(v, ['B', 'kB', 'MB', 'GB'], 1024),
};

// hash rate, its moving average and the difficulty in one chart (hash rate on the left axis, difficulty on the right)
const Dual = (() => {
  const css = (n) => getComputedStyle(document.body).getPropertyValue(n).trim() || '#0ff';
  const clock = (t, span) => { const d = dparts(t); return span <= 2 * 86400 ? `${d[3]}:${d[4]}` : `${d[1]}-${d[2]}`; };
  const PINK = '#ff2d75', RAW = 'rgba(255, 210, 63, .6)', AVG = '#ff8a1f';
  function mount(canvas, tip) {
    let pts = [], hover = -1, geo = null;
    const ft = Ex.floatTip(canvas.parentElement);
    function draw() {
      const dpr = window.devicePixelRatio || 1, W = canvas.clientWidth, H = canvas.clientHeight;
      canvas.width = Math.max(1, Math.round(W * dpr));
      canvas.height = Math.max(1, Math.round(H * dpr));
      const g = canvas.getContext('2d');
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, W, H);
      const dim = css('--dim'), top = 10, bot = 20;
      geo = null;
      if (!pts.length) { g.fillStyle = dim; g.font = '12px monospace'; g.fillText(T_('no data yet'), 16, H / 2); return; }
      const hHi = Math.max(...pts.map((p) => p.h || 0)) * 1.08 || 1, dHi = Math.max(...pts.map((p) => p.d || 0)) * 1.08 || 1;
      g.font = '11px monospace';
      const ticks = [0, 1, 2, 3, 4];
      const L = Math.ceil(Math.max(...ticks.map((i) => g.measureText(FMT.hash((hHi * i) / 4)).width))) + 14;
      const R = Math.ceil(Math.max(...ticks.map((i) => g.measureText(FMT.diff((dHi * i) / 4)).width))) + 14;
      const t0 = pts[0].t, t1 = pts[pts.length - 1].t, span = Math.max(1, t1 - t0);
      const X = (t) => (pts.length === 1 ? L + (W - L - R) / 2 : L + ((t - t0) / span) * (W - L - R));
      const YH = (v) => top + (1 - v / hHi) * (H - top - bot), YD = (v) => top + (1 - v / dHi) * (H - top - bot);
      geo = { X };
      g.lineWidth = 1;
      for (const i of ticks) {
        const y = top + (1 - i / 4) * (H - top - bot);
        g.strokeStyle = 'rgba(255,255,255,.07)'; g.setLineDash([2, 4]);
        g.beginPath(); g.moveTo(L, y); g.lineTo(W - R, y); g.stroke(); g.setLineDash([]);
        g.fillStyle = dim; g.textAlign = 'right'; g.fillText(FMT.hash((hHi * i) / 4), L - 6, y + 4);
        g.textAlign = 'left'; g.fillText(FMT.diff((dHi * i) / 4), W - R + 6, y + 4);
      }
      g.textAlign = 'center';
      for (let i = 0; i < 4; i++) { const t = t0 + (span * i) / 3; g.fillStyle = dim; g.fillText(clock(t, span), Math.min(W - R - 8, Math.max(L + 14, X(t))), H - 5); }
      const line = (key, Y, color, w, glow, step) => {
        g.beginPath();
        let started = false, prev = 0;
        for (const p of pts) {
          if (p[key] == null) continue;
          if (!started) { g.moveTo(X(p.t), Y(p[key])); started = true; } else { if (step) g.lineTo(X(p.t), prev); g.lineTo(X(p.t), Y(p[key])); }
          prev = Y(p[key]);
        }
        g.strokeStyle = color; g.lineWidth = w; g.lineJoin = 'round';
        if (glow) { g.shadowColor = color; g.shadowBlur = glow; }
        g.stroke(); g.shadowBlur = 0;
      };
      line('h', YH, RAW, 1, 0, false);
      line('d', YD, PINK, 2, 8, true);
      line('ma', YH, AVG, 3, 10, false);
      if (hover >= 0 && pts[hover]) {
        const p = pts[hover];
        g.strokeStyle = 'rgba(255,255,255,.55)'; g.lineWidth = 1; g.setLineDash([4, 3]);
        g.beginPath(); g.moveTo(X(p.t), top); g.lineTo(X(p.t), H - bot); g.stroke(); g.setLineDash([]);
        for (const [k, Y, c] of [['d', YD, PINK], ['h', YH, RAW], ['ma', YH, AVG]]) if (p[k] != null) { g.fillStyle = c; g.beginPath(); g.arc(X(p.t), Y(p[k]), 4, 0, 7); g.fill(); }
      }
    }
    function at(e) {
      if (!geo || !pts.length) return -1;
      const x = e.clientX - canvas.getBoundingClientRect().left;
      let best = 0;
      pts.forEach((p, i) => { if (Math.abs(geo.X(p.t) - x) < Math.abs(geo.X(pts[best].t) - x)) best = i; });
      return best;
    }
    const row = (c, k, v) => `<div class="kv"><span class="k"><span style="color:${c}">&#9679;</span> ${esc(k)}</span><span class="v">${esc(v)}</span></div>`;
    const show = (i, e) => {
      hover = i;
      const p = pts[i];
      if (p && e) ft.show(`<b>${esc(fmtStamp(p.t))}</b>` + row(PINK, T_('Difficulty'), p.d != null ? FMT.diff(p.d) : '-') + row(RAW, T_('Hashrate'), p.h != null ? FMT.hash(p.h) : '-') + row(AVG, T_('Hashrate (MA)'), p.ma != null ? FMT.hash(p.ma) : '-'), e);
      else ft.hide();
      draw();
    };
    canvas.addEventListener('pointermove', (e) => show(at(e), e));
    canvas.addEventListener('pointerleave', () => show(-1));
    canvas.addEventListener('click', (e) => show(at(e), e));
    return { set(p) { pts = p; hover = -1; tip.textContent = ''; draw(); }, redraw: draw };
  }
  const points = (list) => {
    const n = list.length, win = Math.max(3, Math.min(24, Math.round(n / 10)));
    const base = list.map((p) => { const i = interval(p); return { t: p.t, h: i ? (p.difficulty * 4294967296) / i : null, d: p.difficulty }; });
    base.forEach((p, i) => {
      const w = base.slice(Math.max(0, i - win + 1), i + 1).map((x) => x.h).filter((v) => v != null);
      p.ma = w.length ? w.reduce((a, b) => a + b, 0) / w.length : null;
    });
    return base;
  };
  return { mount, points };
})();
window.DualChart = Dual;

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
const DUAL = ['hashrate', 'difficulty'];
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
  let range = '1d', plots = {}, ro = null, dual = null;

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <div class="xhead"><h1 class="xh"><span>${esc(T('GRAPHS'))}</span></h1>${tabs(range, RANGES)}<a class="csv" data-csv="graphs" href="/explorer/v1/export/graphs.csv?range=${range}" download>CSV</a></div>
      <p class="warn" id="g-note" hidden></p>
      <section class="xb xw gcard" aria-label="${esc(T('HASH RATE AND DIFFICULTY'))}"><h2><span>${esc(T('HASH RATE AND DIFFICULTY'))}</span><em id="gv-dual"></em></h2><div><div class="gwrap gtall"><canvas id="gc-dual" aria-label="${esc(T('HASH RATE AND DIFFICULTY'))}"></canvas></div><div class="tip" id="gt-dual"></div></div></section>
      <div class="gg">${[...SERIES.filter((s) => !DUAL.includes(s.id)), ...MEMPOOL].map(card).join('')}</div>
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

  function dualFill(points) {
    const base = Dual.points(points);
    dual.set(base);
    const last = base[base.length - 1];
    $('#gv-dual').textContent = last ? `${last.h != null ? FMT.hash(last.h) : '-'} | ${last.d != null ? FMT.diff(last.d) : ''}` : '';
  }

  async function load() {
    const note = $('#g-note');
    try {
      const [g, m] = await Promise.all([get('/graphs?range=' + range), get('/graphs/mempool?range=' + range)]);
      note.hidden = true;
      fill(SERIES.filter((s) => !DUAL.includes(s.id)), g.points);
      dualFill(g.points);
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
    dual = Dual.mount($('#gc-dual'), $('#gt-dual'));
    for (const s of [...SERIES.filter((x) => !DUAL.includes(x.id)), ...MEMPOOL]) plots[s.id] = Plot.mount($('#gc-' + s.id), $('#gt-' + s.id), { fmt: s.fmt, zero: s.zero, ref: s.ref, label: T(s.title) });
    root.addEventListener('click', (e) => {
      const b = e.target.closest && e.target.closest('[data-range]');
      if (!b) return;
      range = b.dataset.range;
      root.querySelectorAll('[data-range]').forEach((x) => x.classList.toggle('on', x === b));
      root.querySelectorAll('[data-csv]').forEach((a) => { a.href = '/explorer/v1/export/' + a.dataset.csv + '.csv?range=' + range; });
      load();
    });
    if (window.ResizeObserver) { ro = new ResizeObserver(() => { Object.values(plots).forEach((p) => p.redraw()); if (dual) dual.redraw(); }); ro.observe(root); }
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
      <div class="xhead"><h1 class="xh"><span>${esc(T('MINING'))}</span></h1>${tabs(range, ['1d', '7d', '30d', 'all'])}<a class="csv" data-csv="mining" href="/explorer/v1/export/mining.csv?range=${range}" download>CSV</a></div>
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
      return `<tr><td data-label="#">${i + 1}</td><td data-label="${esc(T('miner'))}">${name} ${via}</td><td data-label="${esc(T('blocks'))}">${num(m.blocks)}</td><td data-label="${esc(T('share'))}" class="share">${meter(m.blocks / n, 12)} ${pct(m.blocks / n)}</td><td data-label="${esc(T('fees'))}">${amt(m.fees)}</td><td data-label="${esc(T('last block'))}"><a href="/block/${esc(m.lastHeight)}">${num(m.lastHeight)}</a></td></tr>`;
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
    plot = Plot.mount($('#m-gc'), $('#m-gt'), { fmt: FMT.hash, zero: true, label: T('HASH RATE') });
    root.addEventListener('click', (e) => {
      const b = e.target.closest && e.target.closest('[data-range]');
      if (!b) return;
      range = b.dataset.range;
      root.querySelectorAll('[data-range]').forEach((x) => x.classList.toggle('on', x === b));
      root.querySelectorAll('[data-csv]').forEach((a) => { a.href = '/explorer/v1/export/' + a.dataset.csv + '.csv?range=' + range; });
      load();
    });
    if (window.ResizeObserver) { ro = new ResizeObserver(() => plot.redraw()); ro.observe($('#m-gc').parentElement); }
    Modules.ready.then(load);
    timers.push(setInterval(load, 30000));
  }
  function unmount() { if (ro) { ro.disconnect(); ro = null; } timers.splice(0).forEach(clearInterval); }
  return { mount, unmount };
})();
/* ---------- difficulty and halving ---------- */
Views.difficulty = (() => {
  const timers = [];
  let plot = null, ro = null, dchart = null, sched = [], schedShown = 6;

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <div class="xhead"><h1 class="xh"><span>${esc(T('DIFFICULTY AND HALVING'))}</span></h1></div>
      <div class="xg x3" id="d-boxes"></div>
      <section class="xb xw gcard" aria-label="${esc(T('HASH RATE AND DIFFICULTY'))}"><h2><span>${esc(T('HASH RATE AND DIFFICULTY'))}</span><em>30d</em></h2><div><div class="gwrap gtall"><canvas id="d-dc" aria-label="${esc(T('HASH RATE AND DIFFICULTY'))}"></canvas></div><div class="tip" id="d-dt"></div></div></section>
      <section class="xb xw gcard" aria-label="${esc(T('DIFFICULTY'))}"><h2><span>${esc(T('DIFFICULTY'))}</span><em id="d-gv">${esc(T('at each adjustment'))}</em></h2><div><div class="gwrap"><canvas id="d-gc" aria-label="${esc(T('DIFFICULTY'))}"></canvas></div><div class="tip" id="d-gt" role="status"></div></div></section>
      <section class="xb xw" aria-label="${esc(T('Adjustments'))}"><h2><span>${esc(T('ADJUSTMENTS'))}</span><em>${esc(T('first block of each epoch, newest first'))}</em></h2><div id="d-hist"></div></section>
      <section class="xb xw" aria-label="${esc(T('Halving schedule'))}"><h2><span>${esc(T('HALVING SCHEDULE'))}</span><em>${esc(T('estimated at the target block time'))}</em></h2><div id="d-sched"></div></section>
    </main>`;

  const sign = (v) => (v > 0 ? '+' : '') + v.toFixed(2) + '%';
  const eta = (t) => `${dur(t - Date.now() / 1000)} | ${stamp(t)}`;
  const sz = (v) => { if (v == null) return '-'; const u = ['B', 'KB', 'MB', 'GB', 'TB']; let i = 0; v = Math.max(0, v); while (v >= 1000 && i < u.length - 1) { v /= 1000; i++; } return (i ? v.toFixed(v < 10 ? 2 : 1) : Math.round(v)) + ' ' + u[i]; };

  function storageBoxes(s) {
    const lim = (s && s.limits) || {};
    if (!s) return '';
    const sn = s.snapshot, st = s.storage;
    const snap = `<section class="xb" aria-label="${esc(T('Snapshot'))}"><h2><span>${esc(T('SNAPSHOT'))}</span><em>${esc(T('every {n} blocks', { n: num(sn.interval) }))}</em></h2><div>${meter((sn.interval - sn.remainingBlocks) / sn.interval, 24)}${[
      kv(T('block height'), num(sn.height), 'hl'), kv(T('last snapshot'), sn.lastCheckpoint > 0 ? `${esc(T('block'))} ${num(sn.lastCheckpoint)}` : '-'), kv(T('next snapshot'), `${esc(T('block'))} ${num(sn.nextCheckpoint)}`),
      kv(T('remaining'), `${num(sn.remainingBlocks)} ${T('blocks')}`), kv(T('date'), eta(sn.estTime)), kv(T('snapshot size'), sz(sn.size)),
    ].join('')}</div></section>`;
    if (!st) return snap + `<section class="xb xw" aria-label="${esc(T('Storage'))}"><h2><span>${esc(T('STORAGE'))}</span></h2><div><p class="dim">${esc(T('collecting storage data'))}</p></div></section>`;
    const f = st.files, n = st.node || {}, u = st.utxo;
    const cs = f ? (f.chainstate || (u && u.diskSize) || 0) : 0;
    const parts = f
      ? [['block files', f.blocks, lim.blocks], ['undo files', f.undo, lim.undo], ['block index and headers', f.blockIndex, lim.headers], ['UTXO set', cs], ['snapshots', f.snapshots], ['indexes', f.indexes], ['other', f.other], ['explorer index', st.explorerDb]]
      : [['blocks and undo', n.sizeOnDisk, (lim.blocks || 0) + (lim.undo || 0)], ['UTXO set', u && u.diskSize], ['explorer index', st.explorerDb]];
    const total = parts.reduce((a, [, v]) => a + (v || 0), 0);
    const max = (lim.headers || 0) + (lim.blocks || 0) + (lim.undo || 0);
    const rows = parts.map(([k, v, m]) => kv(T(k), m ? `${sz(v)} <span class="dim">/ ${sz(m)}</span>` : sz(v)) + (m ? meter(Math.min(1, (v || 0) / m), 24) : '')).join('');
    const net = f ? f.total - f.chainstate + cs + (st.explorerDb || 0) : total;
    const bd = `<section class="xb" aria-label="${esc(T('Storage'))}"><h2><span>${esc(T('STORAGE'))}</span><em>${esc(T(f ? 'used / possible maximum' : 'as reported by the node'))}</em></h2><div>${rows}</div></section>`;
    const per = u && u.txouts ? u.diskSize / u.txouts : null;
    const utxo = `<section class="xb" aria-label="${esc(T('Chain state'))}"><h2><span>${esc(T('CHAIN STATE'))}</span><em>${esc(T('pruned node'))}</em></h2><div>${meter(max ? Math.min(1, net / max) : 0, 24)}${[
      kv(T('total on disk'), `<span class="hl">${sz(net)}</span>`), kv(T('possible maximum'), sz(max)), kv(T('headers'), num(n.headers)), kv(T('pruned'), n.pruned ? T('yes') : T('no')),
      kv(T('UTXO count'), u ? num(u.txouts) : '-'), kv(T('transactions with UTXOs'), u ? num(u.transactions) : '-'), kv(T('bytes per UTXO'), per == null ? '-' : Math.round(per) + ' B'), kv(T('UTXO set on disk'), sz(u ? u.diskSize : null)),
    ].join('')}</div></section>`;
    const when = st.updated ? `<p class="dim">${esc(T('updated'))} ${stamp(st.updated)} | ${esc(T('refreshed every 10 minutes, figures of this node'))}</p>` : '';
    return snap + bd + utxo + `<div style="grid-column:1/-1">${when}</div>`;
  }

  function boxes(d, sto) {
    const e = d.epoch, h = d.halving, i = Modules.info || {};
    const slow = e.blockTime != null && e.blockTime > e.targetBlockTime;
    const testnet = i.minDifficultyRule ? `<p class="warn">${esc(T('this network allows minimum difficulty blocks, the forecast is only a rough guide'))}</p>` : '';
    const era = h.era;
    $('#d-boxes').innerHTML = `<section class="xb" aria-label="${esc(T('Difficulty adjustment'))}"><h2><span>${esc(T('ADJUSTMENT'))}</span><em>${esc(T('every {n} blocks', { n: num(e.blocksTotal) }))}</em></h2><div>${meter(e.progress, 24)}${testnet}${[
      kv(T('progress'), `${num(e.blocksIn)} / ${num(e.blocksTotal)} (${pct(e.progress)})`), kv(T('expected change'), `<span class="${e.changePct >= 0 ? 'ok' : 'warn'}">${sign(e.changePct)}</span>`),
      kv(T('block time this epoch'), e.blockTime == null ? '-' : `<span class="${slow ? 'warn' : 'ok'}">${FMT.sec(e.blockTime)}</span> <span class="dim">(${esc(T('target'))} ${FMT.sec(e.targetBlockTime)})</span>`),
      kv(T('remaining'), `${num(e.remainingBlocks)} ${T('blocks')}`), kv(T('adjustment'), eta(e.estTime)), kv(T('difficulty'), FMT.diff(d.difficulty), 'hl'), kv(T('epoch started'), `${esc(T('block'))} ${num(e.startHeight)}`),
    ].join('')}</div></section>
    <section class="xb" aria-label="${esc(T('Halving'))}"><h2><span>${esc(T('HALVING'))}</span><em>${esc(T('era'))} ${num(era)}</em></h2><div>${meter((h.interval - h.remainingBlocks) / h.interval, 24)}${[
      kv(T('subsidy now'), amt(h.subsidy) + ' ' + unitName(), 'hl'), kv(T('after halving'), amt(h.nextSubsidy) + ' ' + unitName()), kv(T('at block'), num(h.nextHeight)),
      kv(T('remaining'), `${num(h.remainingBlocks)} ${T('blocks')}`), kv(T('date'), eta(h.estTime)),
    ].join('')}</div></section>
    <section class="xb" aria-label="${esc(T('Supply'))}"><h2><span>${esc(T('SUPPLY'))}</span><em>${esc(T('from the subsidy schedule'))}</em></h2><div>${meter(h.issued / h.maxSupply, 24)}${[
      kv(T('issued'), `<span class="hl">${amt(h.issued)} ${unitName()}</span>`), kv(T('share of the maximum'), FMT.pct((h.issued / h.maxSupply) * 100)), kv(T('maximum'), amt(h.maxSupply) + ' ' + unitName()), kv(T('still to come'), amt(h.maxSupply - h.issued) + ' ' + unitName()),
    ].join('')}<p class="dim">${esc(T('Fees, lost coins and unspendable outputs are not counted.'))}</p></div></section>${storageBoxes(sto)}`;
    $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc(i.network || '')}</b></span><span>${esc(T('difficulty'))} <b>${FMT.diff(d.difficulty)}</b></span><span>${esc(T('adjustment'))} <b>${sign(e.changePct)}</b></span>`;
    sched = h.schedule;
    schedule();
  }

  function schedule() {
    const list = sched.slice(0, schedShown);
    $('#d-sched').innerHTML = `<table class="xt"><thead><tr>${['era', 'at block', 'subsidy', 'issued before', 'date'].map((c) => `<th>${esc(T(c))}</th>`).join('')}</tr></thead><tbody>${list.map((x) => `<tr><td data-label="${esc(T('era'))}">${num(x.era)}</td><td data-label="${esc(T('at block'))}">${num(x.height)}</td><td data-label="${esc(T('subsidy'))}">${x.subsidy ? amt(x.subsidy) + ' ' + unitName() : esc(T('no new coins'))}</td><td data-label="${esc(T('issued before'))}">${amt(x.issued)} ${unitName()}</td><td data-label="${esc(T('date'))}">${esc(stamp(x.estTime))}</td></tr>`).join('')}</tbody></table>`
      + (sched.length > schedShown ? `<div class="more"><button type="button" id="d-schedmore">${esc(T('LOAD MORE'))} (${num(sched.length - schedShown)})</button></div>` : '');
    const b = $('#d-schedmore');
    if (b) b.addEventListener('click', () => { schedShown += 12; schedule(); });
  }

  function history(list) {
    plot.set(list.slice().reverse().map((a) => ({ t: a.time, v: a.difficulty })));
    $('#d-hist').innerHTML = list.length
      ? `<table class="xt"><thead><tr>${['at block', 'time', 'difficulty', 'change', 'epoch took'].map((c) => `<th>${esc(T(c))}</th>`).join('')}</tr></thead><tbody>${list.map((a) => `<tr><td data-label="${esc(T('at block'))}"><a href="/block/${esc(a.height)}">${num(a.height)}</a></td><td data-label="${esc(T('time'))}">${esc(stamp(a.time))}</td><td data-label="${esc(T('difficulty'))}">${FMT.diff(a.difficulty)}</td><td data-label="${esc(T('change'))}">${a.changePct == null ? '-' : `<span class="${a.changePct >= 0 ? 'ok' : 'warn'}">${sign(a.changePct)}</span>`}</td><td data-label="${esc(T('epoch took'))}">${a.epochSecs == null ? '-' : esc(dur(a.epochSecs))}</td></tr>`).join('')}</tbody></table>`
      : `<p class="dim">${esc(T('no completed epoch in the history yet'))}</p>`;
  }

  async function load() {
    try {
      const [d, h, gr, sto] = await Promise.all([get('/difficulty'), get('/difficulty/history'), get('/graphs?range=30d').catch(() => null), get('/storage').catch(() => null)]);
      if (gr && dchart) dchart.set(Dual.points(gr.points));
      boxes(d, sto);
      paint($('#d-boxes'));
      history(h);
    } catch (e) { $('#d-boxes').innerHTML = `<p class="err">${esc(e.message)}</p>`; }
  }

  function mount(root) {
    chrome();
    document.title = pageTitle(T('Difficulty and halving'));
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    dchart = Dual.mount($('#d-dc'), $('#d-dt'));
    schedShown = 6;
    plot = Plot.mount($('#d-gc'), $('#d-gt'), { fmt: FMT.diff, label: T('DIFFICULTY') });
    if (window.ResizeObserver) { ro = new ResizeObserver(() => { plot.redraw(); dchart.redraw(); }); ro.observe(root); }
    Modules.ready.then(load);
    timers.push(setInterval(load, 30000));
  }
  function unmount() { if (ro) { ro.disconnect(); ro = null; } timers.splice(0).forEach(clearInterval); }
  return { mount, unmount };
})();
})();
