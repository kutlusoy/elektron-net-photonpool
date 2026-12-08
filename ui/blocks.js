window.Views = window.Views || {};
(() => {
'use strict';
const { get, rate, vbytes, wbytes, dur, stamp, fillPct, hueOf, paint, kv, meter, tile } = window.Ex;
const lnk = (href, text, cls) => `<a class="${cls || ''}" href="${esc(href)}">${esc(text)}</a>`;
const elek = (l) => (l == null ? '-' : coins(l) + ' ELEK');
const copyBtn = (text) => `<button type="button" class="cp" data-copy="${esc(text)}" aria-label="copy to clipboard">COPY</button>`;
const hashRow = (label, h, href) => `<div class="hrow"><span class="k">${esc(label)}</span><span class="hv">${href ? lnk(href, h) : esc(h)}</span>${copyBtn(h)}</div>`;

// the page chrome (title bar) when a block or transaction page is the first view
function chrome() {
  const i = Modules.info;
  if (i) $('#pool-name').textContent = i.name;
  $('#who').textContent = 'photon';
  const tag = $('#mode-tag');
  tag.textContent = 'LIVE';
  tag.className = 'tag live';
}

function copyHandler(root, offs) {
  const fn = async (e) => {
    const b = e.target.closest && e.target.closest('[data-copy]');
    if (!b) return;
    try {
      if (navigator.clipboard) await navigator.clipboard.writeText(b.dataset.copy);
      else {
        const ta = document.createElement('textarea');
        ta.value = b.dataset.copy;
        document.body.append(ta);
        ta.select();
        document.execCommand('copy');
        ta.remove();
      }
      b.textContent = 'COPIED';
    } catch (_) { b.textContent = 'FAILED'; }
    setTimeout(() => { b.textContent = 'COPY'; }, 1200);
  };
  root.addEventListener('click', fn);
  offs.push(() => root.removeEventListener('click', fn));
}

const who = (o) => (o.address ? `<span class="addr">${esc(o.address)}</span>` : span('dim', o.type === 'nulldata' ? 'OP_RETURN, no address' : o.type ? esc(o.type) : 'no address'));

// a list that shows the first entries and keeps the rest one tap away
function folded(items, max, label) {
  if (items.length <= max) return items.join('');
  return items.slice(0, max).join('') + `<li class="more"><details><summary>${items.length - max} more ${label}</summary><ul>${items.slice(max).join('')}</ul></details></li>`;
}

function inputLi(i) {
  if (i.coinbase) return '<li class="io cb"><span class="addr">COINBASE</span><span class="dim">newly generated coins</span></li>';
  const from = i.txid ? `<a class="from" href="/tx/${esc(i.txid)}">${esc(short(i.txid, 8, 4))}:${esc(i.vout)}</a>` : '';
  return `<li class="io">${who(i)}<span class="v">${i.value == null ? span('dim', 'unknown') : coins(i.value)}</span>${from}</li>`;
}
function outputLi(o) {
  const st = o.spent === true ? '<em class="st sp">SPENT</em>' : o.spent === false ? '<em class="st un">UNSPENT</em>' : '';
  return `<li class="io">${who(o)}<span class="v">${o.value == null ? '-' : coins(o.value)}</span>${st}</li>`;
}
const flow = (t, max) => `<div class="flow"><ul class="ins">${folded(t.inputs.map(inputLi), max, 'inputs')}</ul><div class="arrow" aria-hidden="true">&rarr;</div><ul class="outs">${folded(t.outputs.map(outputLi), max, 'outputs')}</ul></div>`;

function txCard(t, hint) {
  const href = `/tx/${t.txid}` + (hint ? `?block=${hint}` : '');
  const chip = t.feeRate == null ? '' : `<span class="chip" data-h="${hueOf(t.feeRate)}">${rate(t.feeRate)} l/vB</span>`;
  const meta = t.coinbase
    ? `<span>coinbase</span><span>${num(t.vsize)} vB</span><span>${coins(t.totalOut)} ELEK out</span>`
    : `<span>fee ${t.fee == null ? '-' : coins(t.fee)}</span><span>${num(t.vsize)} vB</span><span>${t.inputs.length} in, ${t.outputs.length} out</span><span>${coins(t.totalOut)} ELEK out</span>`;
  return `<article class="txc"><header>${lnk(href, t.txid, 'txid')}${chip}</header><div class="meta">${meta}</div>${flow(t, 8)}</article>`;
}

/* ---------- block ---------- */
Views.block = (() => {
  const offs = [], timers = [];
  let b = null, shown = 0, total = 0, loading = false, id = '';

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <div id="b-head"></div>
      <div class="xg" id="b-boxes"></div>
      <section class="xb xw" id="b-cb" hidden aria-label="Coinbase"><h2><span>COINBASE</span><em>who is paid for this block</em></h2><div id="b-cbbody"></div></section>
      <section class="xb xw" id="b-txsec" hidden aria-label="Transactions"><h2><span>TRANSACTIONS</span><em id="b-count"></em></h2><div id="b-txs"></div><div class="more"><button type="button" id="b-more" hidden>LOAD MORE</button></div></section>
    </main>`;

  function head() {
    const prev = b.height > 0 && b.prev ? lnk('/block/' + b.prev, '< PREV', 'nav') : '<span class="nav off">&lt; PREV</span>';
    const next = b.next ? lnk('/block/' + b.next, 'NEXT >', 'nav') : '<span class="nav off">NEXT &gt;</span>';
    $('#b-head').innerHTML = `<h1 class="xh"><span>BLOCK</span> <b>#${num(b.height)}</b><nav class="pn" aria-label="Neighbour blocks">${prev}${next}</nav></h1>${hashRow('hash', b.hash)}`;
  }

  function boxes() {
    if (b.pruned) {
      $('#b-boxes').innerHTML = `<section class="xb"><h2><span>PRUNED</span></h2><div><p class="warn">The node has pruned this block (Elektron Net keeps only the most recent blocks, mandatory). The header below is still known.</p></div></section>` + headerBox();
      return;
    }
    const age = Date.now() / 1000 - b.time;
    const tileData = { ...b, fill: b.fill || 0, medianFee: b.medianFee || 0, feeRange: b.feeRange || [0, 0] };
    const reward = b.subsidy == null ? null : b.subsidy + (b.totalFees || 0);
    $('#b-boxes').innerHTML = `<div class="xb tilebox" aria-label="Block fill">${tile('conf', tileData, 0)}</div>
      <section class="xb" aria-label="Summary"><h2><span>SUMMARY</span></h2><div>${[
        kv('mined', `${stamp(b.time)}`), kv('age', dur(age) + ' ago'), kv('median time', stamp(b.medianTime)), kv('confirmations', num(b.confirmations), b.confirmations >= 6 ? 'ok' : 'warn'),
        kv('transactions', num(b.nTx)), kv('size', b.size == null ? '-' : wbytes(b.size)), kv('weight', b.weight == null ? '-' : num(b.weight) + ' WU'),
      ].join('')}${meter(b.fill || 0, 24)}${kv('fill', b.fill == null ? '-' : pct(b.fill))}</div></section>
      <section class="xb" aria-label="Mining"><h2><span>MINING</span></h2><div>${[
        kv('subsidy', elek(b.subsidy)), kv('fees', elek(b.totalFees)), kv('reward', elek(reward), 'hl'), kv('median fee', b.medianFee == null ? '-' : rate(b.medianFee) + ' l/vB'),
        kv('fee range', b.feeRange ? `${rate(b.feeRange[0])} - ${rate(b.feeRange[1])} l/vB` : '-'), kv('average fee', b.avgFee == null ? '-' : rate(b.avgFee) + ' l/vB'),
        b.coinbase && b.coinbase.tag ? kv('miner tag', `<span class="hash">${esc(b.coinbase.tag)}</span>`) : '',
      ].join('')}</div></section>` + headerBox();
    paint($('#b-boxes'));
  }

  function headerBox() {
    return `<section class="xb" aria-label="Header"><h2><span>HEADER</span></h2><div>${[
      kv('difficulty', fmtDiff(b.difficulty)), kv('bits', esc(b.bits)), kv('nonce', num(b.nonce)), kv('version', esc(b.versionHex || b.version)),
      kv('merkle root', `<span class="hash">${esc(b.merkleRoot)}</span>`),
      kv('previous', b.prev && b.height > 0 ? `<span class="hash">${lnk('/block/' + b.prev, b.prev)}</span>` : '-'),
      kv('next', b.next ? `<span class="hash">${lnk('/block/' + b.next, b.next)}</span>` : span('dim', 'this is the tip')),
    ].join('')}</div></section>`;
  }

  function coinbase() {
    const c = b.coinbase;
    if (!c) return;
    $('#b-cb').hidden = false;
    const outs = c.outputs.map(outputLi).join('');
    $('#b-cbbody').innerHTML = `${c.tag ? `<p class="dim">tag <span class="hash">${esc(c.tag)}</span></p>` : ''}<ul class="outs cbo">${outs}</ul>`;
  }

  async function more() {
    if (loading || b.pruned) return;
    loading = true;
    const btn = $('#b-more');
    btn.disabled = true;
    try {
      const p = await get(`/block/${encodeURIComponent(id)}/txs?start=${shown}`);
      total = p.total;
      $('#b-txs').insertAdjacentHTML('beforeend', p.txs.map((t) => txCard(t, b.hash)).join(''));
      paint($('#b-txs'));
      shown += p.txs.length;
      $('#b-txsec').hidden = false;
      $('#b-count').textContent = `${num(shown)} of ${num(total)}`;
      btn.hidden = shown >= total;
      btn.textContent = `LOAD NEXT ${Math.min(p.page, total - shown)}`;
    } catch (e) {
      $('#b-txs').insertAdjacentHTML('beforeend', `<p class="${e.status === 410 ? 'warn' : 'err'}">${esc(e.status === 410 ? 'the node has pruned the transactions of this block' : 'could not load the transactions (' + e.message + ')')}</p>`);
    }
    btn.disabled = false;
    loading = false;
  }

  function statusline() {
    const i = Modules.info || {};
    $('#statusline').innerHTML = `<span>net <b>${esc(i.network || '')}</b></span><span>block <b>${num(b.height)}</b></span><span>txs <b>${num(b.nTx)}</b></span><span>confirmations <b>${num(b.confirmations)}</b></span>`;
  }

  async function load() {
    try {
      b = await get('/block/' + encodeURIComponent(id));
    } catch (e) {
      $('#b-head').innerHTML = `<h1 class="xh"><span>BLOCK</span></h1><p class="${e.status === 404 ? 'warn' : 'err'}">${esc(e.status === 404 ? 'this block does not exist (yet)' : 'the explorer does not answer (' + e.message + ')')}</p>`;
      return;
    }
    document.title = pageTitle('Block ' + num(b.height));
    head();
    boxes();
    coinbase();
    statusline();
    if (!b.pruned) more();
  }

  function mount(root) {
    chrome();
    id = decodeURIComponent(location.pathname.split('/')[2] || '');
    b = null; shown = 0; total = 0; loading = false;
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    copyHandler(root, offs);
    const btn = $('#b-more');
    btn.addEventListener('click', more);
    Modules.ready.then(load);
  }
  function unmount() { timers.splice(0).forEach(clearInterval); offs.splice(0).forEach((f) => f()); }
  return { mount, unmount };
})();

/* ---------- transaction ---------- */
Views.tx = (() => {
  const offs = [], timers = [];
  let t = null, proj = null, id = '', hint = '';

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <div id="t-head"></div>
      <section class="xb xw" id="t-flow" hidden aria-label="Inputs and outputs"><h2><span>INPUTS AND OUTPUTS</span><em id="t-io"></em></h2><div id="t-flowbody"></div></section>
      <div class="xg" id="t-boxes"></div>
      <section class="xb xw" id="t-raw" hidden aria-label="Scripts and raw data"><h2><span>SCRIPTS AND RAW DATA</span></h2><div id="t-rawbody"></div></section>
    </main>`;

  // the first projected block whose lowest fee rate this transaction reaches
  function eta() {
    if (!proj || t.feeRate == null) return '';
    const i = proj.blocks.findIndex((b) => t.feeRate >= b.feeRange[0]);
    if (i < 0) return `<p class="warn">The fee rate is below what the projected blocks hold, so the transaction waits in the backlog until blocks have room.</p>`;
    return `<p class="hl">Likely in projected block ${i === 0 ? 'NEXT' : '+' + i}, in about ${dur((i + 1) * 60)}.</p>`;
  }

  function head() {
    const s = t.status;
    const state = s.confirmed ? `<span class="state ok">CONFIRMED</span> <span class="dim">${num(s.confirmations)} confirmation${s.confirmations === 1 ? '' : 's'}</span>` : '<span class="state warn pulse">UNCONFIRMED</span> <span class="dim">in the mempool</span>';
    const where = s.confirmed ? `<p>in block ${lnk('/block/' + s.hash, '#' + num(s.height))} <span class="dim">${esc(stamp(s.time))}</span></p>` : '';
    $('#t-head').innerHTML = `<h1 class="xh"><span>TRANSACTION</span></h1>${hashRow('txid', t.txid)}<p class="stat">${state}</p>${where}${s.confirmed ? '' : eta()}`;
  }

  function flowBox() {
    $('#t-flow').hidden = false;
    $('#t-io').textContent = `${t.inputs.length} in, ${t.outputs.length} out`;
    const sumIn = t.coinbase ? null : t.inputs.reduce((a, i) => (a == null || i.value == null ? null : a + i.value), 0);
    $('#t-flowbody').innerHTML = flow(t, 50) + `<div class="totals">${[
      sumIn == null ? '' : kv('total in', elek(sumIn)), kv('total out', elek(t.totalOut)), t.fee == null ? '' : kv('fee', elek(t.fee), 'hl'),
    ].join('')}</div>`;
  }

  function boxes() {
    const m = t.mempool;
    const rel = (list) => (list && list.length ? list.map((x) => `<div>${lnk('/tx/' + x, x, 'hash')}</div>`).join('') : span('dim', 'none'));
    $('#t-boxes').innerHTML = `<section class="xb" aria-label="Details"><h2><span>DETAILS</span></h2><div>${[
      kv('size', `${num(t.size)} B`), kv('virtual size', `${num(t.vsize)} vB`), kv('weight', `${num(t.weight)} WU`),
      t.fee == null ? '' : kv('fee', `${elek(t.fee)} (${num(t.fee)} lepton)`, 'hl'),
      t.feeRate == null ? '' : kv('fee rate', `<span class="chip" data-h="${hueOf(t.feeRate)}">${rate(t.feeRate)} l/vB</span>`),
      kv('version', esc(t.version)), kv('locktime', num(t.locktime)), kv('witness id', `<span class="hash">${esc(t.wtxid)}</span>`),
    ].join('')}</div></section>` + (m ? `<section class="xb" aria-label="Mempool"><h2><span>MEMPOOL</span></h2><div>${[
      kv('first seen', stamp(m.firstSeen) + ' (' + dur(Date.now() / 1000 - m.firstSeen) + ' ago)'), kv('replaceable (RBF)', m.replaceable ? 'yes' : 'no', m.replaceable ? 'warn' : ''),
      kv('ancestors', `${num(m.ancestors.count)} (${num(m.ancestors.size)} vB)`), kv('descendants', `${num(m.descendants.count)} (${num(m.descendants.size)} vB)`),
    ].join('')}<p class="dim">depends on</p>${rel(m.depends)}<p class="dim">spent by</p>${rel(m.spentBy)}</div></section>` : '');
    paint($('#t-boxes'));
    paint($('#t-head'));
  }

  function raw() {
    $('#t-raw').hidden = false;
    const ins = t.inputs.map((i, n) => `<div class="kv"><span class="k">input ${n}</span><span class="v hash">${i.coinbase ? 'coinbase ' + esc(i.script) : `${esc(i.script || '(empty)')} , ${i.witness} witness item${i.witness === 1 ? '' : 's'}`}</span></div>`).join('');
    const outs = t.outputs.map((o) => `<div class="kv"><span class="k">output ${o.n}</span><span class="v hash">${esc(o.type || '')} ${esc(o.script || '')}</span></div>`).join('');
    $('#t-rawbody').innerHTML = `${ins}${outs}<details><summary>raw transaction hex</summary><p class="hash raw">${esc(t.hex || '')}</p>${t.hex ? copyBtn(t.hex) : ''}</details>`;
  }

  function render() {
    document.title = pageTitle('Transaction ' + short(t.txid, 8, 4));
    head();
    flowBox();
    boxes();
    raw();
    const i = Modules.info || {};
    $('#statusline').innerHTML = `<span>net <b>${esc(i.network || '')}</b></span><span class="${t.status.confirmed ? 'ok' : 'warn'}">status <b>${t.status.confirmed ? 'confirmed' : 'unconfirmed'}</b></span>${t.fee == null ? '' : `<span>fee <b>${num(t.fee)} lepton</b></span>`}`;
    paint($('#t-flow'));
  }

  async function load(first) {
    try {
      const q = hint ? '?block=' + encodeURIComponent(hint) : '';
      t = await get('/tx/' + encodeURIComponent(id) + q);
      if (!t.status.confirmed) { try { proj = await get('/mempool/blocks'); } catch (_) { proj = null; } }
      render();
    } catch (e) {
      if (first) {
        $('#t-head').innerHTML = `<h1 class="xh"><span>TRANSACTION</span></h1>${hashRow('txid', id)}<p class="${e.status === 404 ? 'warn' : 'err'}">${esc(e.status === 404 ? 'not found: the transaction is not in the mempool, and the explorer only reads the newest blocks without an index (older blocks are pruned by the node). Open it from its block page.' : e.status === 400 ? e.message : 'the explorer does not answer (' + e.message + ')')}</p>`;
      }
    }
  }

  function mount(root) {
    chrome();
    id = decodeURIComponent(location.pathname.split('/')[2] || '');
    hint = new URLSearchParams(location.search).get('block') || '';
    t = null; proj = null;
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    copyHandler(root, offs);
    Modules.ready.then(() => load(true));
    // an unconfirmed or young transaction follows the chain
    timers.push(setInterval(() => { if (t && (!t.status.confirmed || t.status.confirmations < 6)) load(false); }, 10000));
  }
  function unmount() { timers.splice(0).forEach(clearInterval); offs.splice(0).forEach((f) => f()); }
  return { mount, unmount };
})();
})();
