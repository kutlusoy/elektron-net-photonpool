window.Views = window.Views || {};
(() => {
'use strict';
const { get, rate, vbytes, wbytes, dur, stamp, fillPct, hueOf, paint, kv, meter, tile } = window.Ex;
const lnk = (href, text, cls) => `<a class="${cls || ''}" href="${esc(href)}">${esc(text)}</a>`;
const elek = (l) => (l == null ? '-' : amt(l) + ' ' + unitName());
const copyBtn = (text) => `<button type="button" class="cp" data-copy="${esc(text)}" aria-label="${esc(T('copy to clipboard'))}">${esc(T('COPY'))}</button>`;
// Polling re-renders the page; details the reader opened stay open (matched by their position).
const keepOpen = async (fn) => {
  const open = [...document.querySelectorAll('main details')].map((d) => d.open);
  try { await fn(); } finally { document.querySelectorAll('main details').forEach((d, i) => { if (open[i]) d.open = true; }); }
};
const hashRow = (label, h, href) => `<div class="hrow"><span class="k">${esc(label)}</span><span class="hv">${href ? lnk(href, h) : esc(h)}</span>${copyBtn(h)}</div>`;
const h2 = (title, sub, id) => `<h2><span>${esc(T(title))}</span>${sub ? `<em${id ? ` id="${id}"` : ''}>${esc(T(sub))}</em>` : id ? `<em id="${id}"></em>` : ''}</h2>`;

// the page chrome (title bar) when one of these pages is the first view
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
      b.textContent = T('COPIED');
    } catch (_) { b.textContent = T('FAILED'); }
    setTimeout(() => { b.textContent = T('COPY'); }, 1200);
  };
  root.addEventListener('click', fn);
  offs.push(() => root.removeEventListener('click', fn));
}

const pqTag = () => `<em class="pqtag" title="${esc(T('post-quantum output (witness version 2, SLH-DSA)'))}">PQ</em>`;
// the text an OP_RETURN carries: its pushes joined and read as UTF-8, or '' when they are not plain text
function opText(o) {
  const h = o.script || '';
  if (h.slice(0, 2) !== '6a') return '';
  const b = (h.slice(2).match(/../g) || []).map((x) => parseInt(x, 16)), out = [];
  for (let i = 0; i < b.length;) {
    const c = b[i++];
    let n;
    if (c >= 1 && c <= 75) n = c;
    else if (c === 0x4c) { n = b[i]; i += 1; } else if (c === 0x4d) { n = b[i] + b[i + 1] * 256; i += 2; } else return '';
    if (n == null || i + n > b.length) return '';
    out.push(...b.slice(i, i + n));
    i += n;
  }
  try {
    const t = new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array(out));
    return t && !/[\u0000-\u0008\u000b-\u001f\u007f]/.test(t) ? t : '';
  } catch (_) { return ''; }
}
const opTxt = (o) => { const t = opText(o); return t ? `<em class="optxt" title="${esc(t)}">${esc(t.length > 48 ? t.slice(0, 47) + '...' : t)}</em>` : ''; };
const who = (o) => (o.address ? `<span class="who"><a class="addr" href="/address/${esc(o.address)}">${esc(o.address)}</a>${o.pq ? pqTag() : ''}</span>` : o.type === 'nulldata' ? `<span class="who">${span('dim', 'OP_RETURN')}${o.tag ? `<em class="optag">${esc(o.tag === 'witness commitment' ? 'Witness Commitment' : 'UTXO Attestation')}</em>` : opTxt(o)}</span>` : span('dim', o.type ? o.type : T('no address')));

// a list that shows the first entries and keeps the rest one tap away
function folded(items, max, label) {
  if (items.length <= max) return items.join('');
  return items.slice(0, max).join('') + `<li class="more"><details><summary>${esc(T('{n} more {what}', { n: items.length - max, what: label }))}</summary><ul>${items.slice(max).join('')}</ul></details></li>`;
}

function inputLi(i) {
  if (i.coinbase) return `<li class="io cb"><span class="addr">COINBASE</span><span class="dim">${esc(T('newly generated coins'))}</span></li>`;
  const from = i.txid ? `<a class="from" href="/tx/${esc(i.txid)}">${esc(short(i.txid, 8, 4))}:${esc(i.vout)}</a>` : '';
  const wit = i.pq && i.witnessSizes ? `<span class="wit">${esc(T('witness'))} ${i.witnessSizes.map((n) => num(n) + ' B').join(' + ')}</span><span class="dim">${esc(i.pqBy === 'script' ? T('PQ by output script') : T('PQ by signature shape'))}</span>` : '';
  return `<li class="io">${who(i)}<span class="v">${i.value == null ? span('dim', T('unknown')) : amt(i.value)}</span>${from}${wit}</li>`;
}
// what an OP_RETURN output carries: the commitment of a witness commitment, height and UTXO set hash of an attestation, always the raw script
function dataRows(o) {
  const h = o.script || '', rows = [];
  if (o.tag === 'witness commitment') rows.push(['commitment', h.slice(12, 76)]);
  else if (o.tag === 'utxo attestation') {
    const b = parseInt(h.slice(2, 4), 16), n = b >= 1 && b <= 4 ? b : 0, hs = n ? h.slice(4, 4 + n * 2).match(/../g).reverse().join('') : '';
    const height = n ? parseInt(hs, 16) : b >= 0x51 ? b - 0x50 : 0, at = 4 + n * 2 + 2;
    rows.push(['height', num(height)], ['UTXO set hash', h.slice(at, at + 64)]);
    if (h.length > at + 64) rows.push(['extra bytes', h.slice(at + 64)]);
  }
  const txt = opText(o);
  if (txt) rows.unshift([T('text'), txt]);
  if (o.asm) rows.push(['ASM', o.asm]);
  if (h) rows.push(['HEX', h]);
  return rows.map(([k, v]) => `<div class="odr"><span class="dim">${esc(k)}</span> <span class="hash">${esc(v)}</span></div>`).join('');
}
function outputLi(o) {
  const st = o.spent === true ? `<em class="st sp">${esc(T('SPENT'))}</em>` : o.spent === false ? `<em class="st un">${esc(T('UNSPENT'))}</em>` : '';
  const data = o.type === 'nulldata' && o.script ? `<details class="od"><summary>${esc(T('Details'))}</summary>${dataRows(o)}</details>` : '';
  return `<li class="io">${who(o)}<span class="v">${o.value == null ? '-' : amt(o.value)}</span>${st}${data}</li>`;
}
const flow = (t, max) => `<div class="flow"><ul class="ins">${folded(t.inputs.map(inputLi), max, T('inputs'))}</ul><div class="arrow" aria-hidden="true">&rarr;</div><ul class="outs">${folded(t.outputs.map(outputLi), max, T('outputs'))}</ul></div>`;

const SK = { w: 1000, h: 300, bar: 10, gap: 5, min: 4, max: 24 };
function skBands(list, space) {
  const sum = list.reduce((a, b) => a + b.v, 0) || 1;
  const room = space - SK.gap * (list.length - 1);
  let k = room / sum;
  for (let i = 0; i < 12; i++) {
    const used = list.reduce((a, b) => a + Math.max(SK.min, b.v * k), 0);
    if (used <= room + .5) break;
    k *= room / used;
  }
  let y = 0;
  return list.map((b) => { const h = Math.max(SK.min, b.v * k); const r = { ...b, y0: y, y1: y + h }; y += h + SK.gap; return r; });
}
function skRibbon(xa, a0, a1, xb, b0, b1) {
  const m = (xa + xb) / 2;
  return `M${xa} ${a0}C${m} ${a0} ${m} ${b0} ${xb} ${b0}L${xb} ${b1}C${m} ${b1} ${m} ${a1} ${xa} ${a1}Z`;
}
function sankey(t) {
  const cap = (items, mk) => {
    const sorted = items.map((x, n) => mk(x, n));
    if (sorted.length <= SK.max) return sorted;
    const head = sorted.slice().sort((a, b) => b.v - a.v).slice(0, SK.max - 1);
    const rest = sorted.filter((x) => !head.includes(x));
    return head.concat([{ v: rest.reduce((a, b) => a + b.v, 0), label: T('{n} more {what}', { n: rest.length, what: '' }).trim(), cls: 'oth', tag: T('{n} more {what}', { n: rest.length, what: '' }).trim() }]);
  };
  const ins = cap(t.inputs, (i, n) => ({ tag: T('Input') + ' #' + n, v: i.coinbase ? t.totalOut : (i.value || 0), label: i.coinbase ? 'COINBASE' : (i.address || ''), href: i.address ? '/address/' + i.address : i.txid ? '/tx/' + i.txid : '', cls: 'in' }));
  const outs = cap(t.outputs, (o, n) => ({ tag: T('Output') + ' #' + n, v: o.value || 0, label: o.address || o.type || '', href: o.address ? '/address/' + o.address : '', cls: o.pq ? 'out pq' : 'out' }));
  if (t.fee > 0) outs.push({ v: t.fee, label: '', tag: T('fee'), cls: 'fee' });
  const tin = ins.reduce((a, b) => a + b.v, 0), tout = outs.reduce((a, b) => a + b.v, 0);
  if (!(tin > 0) || !(tout > 0)) return '';
  const rows = Math.max(ins.length, outs.length);
  const H = Math.max(SK.h, Math.min(420, rows * 16));
  const slim = rows <= 3 ? 0.3 : rows <= 8 ? 0.55 : 1;
  const side = (list) => skBands(list, (H - 40) * slim);
  const L = side(ins), R = side(outs);
  const lh = L[L.length - 1].y1, rh = R[R.length - 1].y1;
  const off = (h) => (H - h) / 2;
  const wh = Math.min(lh, rh) * 0.5, wy = (H - wh) / 2;
  const stack = (list, base, hh) => { const tot = list.reduce((a, b) => a + b.v, 0); let y = base; return list.map((b) => { const h = hh * (b.v / tot); const r = { y0: y, y1: y + h }; y += h; return r; }); };
  const wi = stack(ins, wy, wh), wo = stack(outs, wy, wh);
  const mid = SK.w / 2, xl = SK.bar, xr = SK.w - SK.bar;
  const part = (b, ribbon) => {
    const tip = `<b>${esc(b.tag || '')}</b><span>${esc(amt(b.v))} ${esc(unitName())}</span>${b.label ? `<em>${esc(b.label.length > 40 ? short(b.label, 18, 10) : b.label)}</em>` : ''}`;
    const inner = `<path class="${b.cls}" d="${ribbon}" data-tip="${esc(tip)}"/>`;
    return b.href ? `<a href="${esc(b.href)}">${inner}</a>` : inner;
  };
  const ol = off(lh), or = off(rh);
  const left = L.map((b, i) => part(b, skRibbon(xl, ol + b.y0, ol + b.y1, mid, wi[i].y0, wi[i].y1))).join('');
  const right = R.map((b, i) => part(b, skRibbon(xr, or + b.y0, or + b.y1, mid, wo[i].y0, wo[i].y1))).join('');
  const bars = L.map((b) => `<rect class="bar ${b.cls}" x="0" y="${ol + b.y0}" width="${SK.bar}" height="${b.y1 - b.y0}"/>`).join('')
    + R.map((b) => `<rect class="bar ${b.cls}" x="${SK.w - SK.bar}" y="${or + b.y0}" width="${SK.bar}" height="${b.y1 - b.y0}"/>`).join('');
  return `<svg class="sk" viewBox="0 0 ${SK.w} ${H}" role="img" aria-label="${esc(T('Transaction flow diagram'))}" preserveAspectRatio="xMidYMid meet"><defs><linearGradient id="skg-in" x1="0" x2="1"><stop offset="0" class="s2"/><stop offset="1" class="s1"/></linearGradient><linearGradient id="skg-out" x1="0" x2="1"><stop offset="0" class="s1"/><stop offset="1" class="s2"/></linearGradient></defs>${left}${right}${bars}</svg>`;
}

const dkv = (k, v) => `<div class="kv"><span class="k">${esc(k)}</span><span class="v hash">${v}</span></div>`;
function ioDetails(t) {
  const ins = t.inputs.map((i) => i.coinbase
    ? `<li class="dtio">${dkv('COINBASE', esc(i.script || ''))}${dkv('nSequence', '0x' + Number(i.sequence >>> 0).toString(16))}</li>`
    : `<li class="dtio"><div class="dth">${who(i)}<span class="v">${amt(i.value)} ${unitName()}</span></div>${i.witnessHex && i.witnessHex.length ? dkv(T('witness'), i.witnessHex.map((w, n) => esc(w) + (w.length >= 192 && i.witnessSizes && i.witnessSizes[n] * 2 > w.length ? '...' : '')).join('<br>')) : ''}${i.script ? dkv('scriptSig', esc(i.script)) : ''}${dkv('nSequence', '0x' + Number(i.sequence >>> 0).toString(16))}${dkv(T('previous output script'), esc(i.prevAsm || i.prevScript || ''))}${dkv(T('previous output type'), esc(i.type || ''))}</li>`).join('');
  const outs = t.outputs.map((o) => `<li class="dtio"><div class="dth">${who(o)}<span class="v">${o.value == null ? '-' : amt(o.value)} ${unitName()}</span></div>${dkv('ScriptPubKey (ASM)', esc(o.asm || ''))}${dkv('ScriptPubKey (HEX)', esc(o.script || ''))}${dkv(T('type'), esc(o.type || ''))}</li>`).join('');
  return `<div class="flow"><ul class="ins">${ins}</ul><div class="arrow" aria-hidden="true">&rarr;</div><ul class="outs">${outs}</ul></div>`;
}

function txCard(t, hint) {
  const href = `/tx/${t.txid}` + (hint ? `?block=${hint}` : '');
  const chip = t.feeRate == null ? '' : `<span class="chip" data-h="${hueOf(t.feeRate)}">${rate(t.feeRate)} l/vB</span>`;
  const pq = t.pq ? pqTag() : '';
  const meta = t.coinbase
    ? `<span>coinbase</span><span>${num(t.vsize)} vB</span><span>${amt(t.totalOut)} ${unitName()} ${esc(T('out'))}</span>`
    : `<span>${esc(T('fee'))} ${t.fee == null ? '-' : amt(t.fee)}</span><span>${num(t.vsize)} vB</span><span>${t.inputs.length} ${esc(T('in'))}, ${t.outputs.length} ${esc(T('out'))}</span><span>${amt(t.totalOut)} ${unitName()} ${esc(T('out'))}</span>${t.pq && t.pq.witnessBytes ? `<span class="pqm">${esc(T('PQ witness'))} ${wbytes(t.pq.witnessBytes)}</span>` : ''}`;
  return `<article class="txc"><header>${lnk(href, t.txid, 'txid')}${pq}${chip}</header><div class="meta">${meta}</div>${flow(t, 8)}</article>`;
}

const pqBox = (pq, flags) => `<section class="xb" aria-label="${esc(T('Post-quantum'))}"><h2><span>${esc(T('POST-QUANTUM'))}</span><em>EIP-2</em></h2><div>${[
  kv(T('PQ outputs created'), num(pq.outputs)), kv(T('PQ outputs spent'), num(pq.spends)), pq.witnessBytes ? kv(T('PQ witness data'), wbytes(pq.witnessBytes)) : '',
].join('')}${(flags || []).includes('pq-spend-before-activation') ? `<p class="warn">${esc(T('This transaction spends a post-quantum output before the activation. The node treats such a spend as nonstandard, so it is not relayed; a miner can still include it.'))}</p>` : ''}</div></section>`;

/* ---------- block ---------- */
Views.block = (() => {
  const offs = [], timers = [];
  let b = null, shown = 0, total = 0, loading = false, id = '';

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <section class="xs" id="b-stripsec" aria-label="${esc(T('Blocks'))}" hidden><div class="strip" id="b-strip" tabindex="0"></div></section>
      <div id="b-head"></div>
      <div class="xg" id="b-boxes"></div>
      <section class="xb xw" id="b-map" hidden aria-label="${esc(T('Transaction map'))}">${h2('TRANSACTION MAP', 'area is weight, color is fee rate', 'b-mapn')}<div class="mapbar"><button type="button" class="csv" id="b-fbtn" aria-expanded="false">${esc(T('FILTER'))}</button></div><div id="b-filter" class="mfilter" hidden></div><div class="pbk"><div class="tmwrap mapbig"><canvas id="b-tm" aria-label="${esc(T('Transactions of this block, area is weight, color is fee rate'))}"></canvas><div class="maptip" id="b-mtip" hidden></div></div>
        <div class="legend" aria-hidden="true"><span>${esc(T('cheap'))}</span><i></i><span>${esc(T('expensive'))}</span><b>${esc(T('gold: 8k WU or more, the size of a PQ payment'))}</b></div></div></section>
      <section class="xb xw" id="b-cb" hidden aria-label="Coinbase">${h2('COINBASE', 'who is paid for this block')}<div id="b-cbbody"></div></section>
      <section class="xb xw" id="b-txsec" hidden aria-label="${esc(T('Transactions'))}">${h2('TRANSACTIONS', '', 'b-count')}<div id="b-txs"></div><div class="more"><button type="button" id="b-more" hidden>${esc(T('LOAD MORE'))}</button></div></section>
    </main>`;

  function head() {
    const prev = b.height > 0 && b.prev ? lnk('/block/' + b.prev, '< ' + T('PREV'), 'nav') : `<span class="nav off">&lt; ${esc(T('PREV'))}</span>`;
    const next = b.next ? lnk('/block/' + b.next, T('NEXT') + ' >', 'nav') : `<span class="nav off">${esc(T('NEXT'))} &gt;</span>`;
    $('#b-head').innerHTML = `<h1 class="xh"><span>${esc(T('BLOCK'))}</span> <b>#${num(b.height)}</b>${b.pq ? pqTag() : ''}<nav class="pn" aria-label="${esc(T('Neighbour blocks'))}">${prev}${next}</nav></h1>${hashRow(T('hash'), b.hash)}`;
  }

  function headerBox() {
    return `<section class="xb" aria-label="${esc(T('Header'))}">${h2('HEADER')}<div>${[
      kv(T('difficulty'), fmtDiff(b.difficulty)), kv('bits', esc(b.bits)), kv('nonce', num(b.nonce)), kv(T('version'), esc(b.versionHex || b.version)),
      kv(T('merkle root'), `<span class="hash">${esc(b.merkleRoot)}</span>`),
      kv(T('previous'), b.prev && b.height > 0 ? `<span class="hash">${lnk('/block/' + b.prev, b.prev)}</span>` : '-'),
      kv(T('next'), b.next ? `<span class="hash">${lnk('/block/' + b.next, b.next)}</span>` : span('dim', T('this is the tip'))),
    ].join('')}</div></section>`;
  }

  const staleBox = () => (b.stale ? `<section class="xb xw stale">${h2('REPLACED BLOCK')}<div><p class="warn">${esc(T('This block is not part of the best chain any more: another block at this height won. Its transactions return to the mempool unless the winning chain contains them too.'))}</p><p><a href="/block/${esc(b.height)}">${esc(T('block of the best chain at this height'))} &gt;</a></p></div></section>` : '');

  function boxes() {
    if (b.pruned && !b.fromHistory) {
      $('#b-boxes').innerHTML = staleBox() + `<section class="xb">${h2('PRUNED')}<div><p class="warn">${esc(T('The node has pruned this block (Elektron Net keeps only the most recent blocks, mandatory). The header below is still known.'))}</p></div></section>` + headerBox();
      return;
    }
    const note = staleBox() + (b.fromHistory ? `<section class="xb xw">${h2('PRUNED')}<div><p class="warn">${esc(T('The node has pruned the transactions of this block. The figures below come from the explorer history.'))}</p></div></section>` : '');
    const age = Date.now() / 1000 - b.time;
    const tileData = { ...b, fill: b.fill || 0, medianFee: b.medianFee || 0, feeRange: b.feeRange || [0, 0] };
    const reward = b.subsidy == null ? null : b.subsidy + (b.totalFees || 0);
    $('#b-boxes').innerHTML = note + `<div class="xb tilebox" aria-label="${esc(T('Block fill'))}">${tile('conf', tileData, 0)}</div>
      <section class="xb" aria-label="${esc(T('Summary'))}">${h2('SUMMARY')}<div>${[
        kv(T('mined'), stamp(b.time)), kv(T('age'), T('{t} ago', { t: dur(age) })), kv(T('median time'), stamp(b.medianTime)), kv(T('confirmations'), num(b.confirmations), b.confirmations >= 6 ? 'ok' : 'warn'),
        kv(T('transactions'), num(b.nTx)), kv(T('size'), b.size == null ? '-' : wbytes(b.size)), kv(T('weight'), b.weight == null ? '-' : num(b.weight) + ' WU'),
      ].join('')}${meter(b.fill || 0, 24)}${kv(T('fill'), b.fill == null ? '-' : pct(b.fill))}</div></section>
      <section class="xb" aria-label="${esc(T('Mining'))}">${h2('MINING')}<div>${[
        kv(T('subsidy'), elek(b.subsidy)), kv(T('fees'), elek(b.totalFees)), kv(T('reward'), elek(reward), 'hl'), kv(T('median fee'), b.medianFee == null ? '-' : rate(b.medianFee) + ' l/vB'),
        kv(T('fee range'), b.feeRange ? `${rate(b.feeRange[0])} - ${rate(b.feeRange[1])} l/vB` : '-'), kv(T('average fee'), b.avgFee == null ? '-' : rate(b.avgFee) + ' l/vB'),
        b.pool ? kv(T('mining pool'), `<span class="poolname">${esc(b.pool)}</span> <em class="regtag" title="${esc(T('the pool confirmed this block itself, see the Elektron Net registry'))}">${esc(T('REGISTRY'))}</em>`, 'hl') : '',
        b.coinbase && b.coinbase.tag ? kv(T('miner tag'), `<span class="hash">${esc(b.coinbase.tag)}</span>`) : '',
      ].join('')}</div></section>` + headerBox() + (b.pq ? pqBox(b.pq) : '');
    paint($('#b-boxes'));
  }

  function coinbase() {
    const c = b.coinbase;
    if (!c) return;
    $('#b-cb').hidden = false;
    $('#b-cbbody').innerHTML = `${c.tag ? `<p class="dim">${esc(T('tag'))} <span class="hash">${esc(c.tag)}</span></p>` : ''}<ul class="outs cbo">${c.outputs.map(outputLi).join('')}</ul>`;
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
      $('#b-count').textContent = `${num(shown)} ${T('of')} ${num(total)}`;
      btn.hidden = shown >= total;
      btn.textContent = T('LOAD NEXT {n}', { n: Math.min(p.page, total - shown) });
    } catch (e) {
      $('#b-txs').insertAdjacentHTML('beforeend', `<p class="${e.status === 410 ? 'warn' : 'err'}">${esc(e.status === 410 ? T('the node has pruned the transactions of this block') : T('could not load the transactions') + ' (' + e.message + ')')}</p>`);
    }
    btn.disabled = false;
    loading = false;
  }


  const FILTERS = [
    ['Features', [['rbf', 'RBF enabled', (f) => f & 1], ['norbf', 'RBF disabled', (f) => !(f & 1)], ['v1', 'Version 1', (f) => ((f >> 1) & 3) === 1], ['v2', 'Version 2', (f) => ((f >> 1) & 3) === 2], ['v3', 'Version 3', (f) => ((f >> 1) & 3) === 3]]],
    ['Address types', [['p2pk', 'P2PK', (f) => f & (1 << 3)], ['multisig', 'Bare multisig', (f) => f & (1 << 4)], ['p2pkh', 'P2PKH', (f) => f & (1 << 5)], ['p2sh', 'P2SH', (f) => f & (1 << 6)], ['p2wpkh', 'P2WPKH', (f) => f & (1 << 7)], ['p2wsh', 'P2WSH', (f) => f & (1 << 8)], ['p2tr', 'Taproot', (f) => f & (1 << 9)]]],
    ['Behavior', [['cons', 'Consolidation', (f) => f & (1 << 12)], ['batch', 'Batch payment', (f) => f & (1 << 13)]]],
    ['Data', [['opret', 'OP_RETURN', (f) => f & (1 << 10)]]],
    ['Post-quantum', [['pq', 'PQ', (f) => f & (1 << 11)]]],
  ];
  const TESTS = Object.fromEntries(FILTERS.flatMap(([, l]) => l.map(([id, , fn]) => [id, fn])));
  const sel = new Set();
  let mode = 'all', cells = null, rects = [], ro = null, stripList = [];

  const matches = (f) => {
    if (!sel.size) return true;
    const hits = [...sel].map((id) => !!TESTS[id](f));
    return mode === 'all' ? hits.every(Boolean) : mode === 'any' ? hits.some(Boolean) : !hits.some(Boolean);
  };

  function filterPanel() {
    const modes = [['all', 'All'], ['any', 'Any'], ['none', 'None']];
    $('#b-filter').innerHTML = `<div class="fm"><span>${esc(T('Match'))}</span>${modes.map(([m, l]) => `<button type="button" class="fb${mode === m ? ' on' : ''}" data-mode="${m}">${esc(T(l))}</button>`).join('')}<button type="button" class="fb" data-clear="1">${esc(T('Clear'))}</button></div>`
      + FILTERS.map(([g, l]) => `<div class="fg"><span>${esc(T(g))}</span>${l.map(([id, name]) => `<button type="button" class="fb${sel.has(id) ? ' on' : ''}" data-f="${id}" aria-pressed="${sel.has(id)}">${esc(T(name))}</button>`).join('')}</div>`).join('');
  }

  function drawMap() {
    const c = $('#b-tm');
    if (!c || !cells) return;
    const key = mode + [...sel].sort().join(',');
    rects = Treemap.draw(c, cells.cells, { key, dim: (cell) => !matches(cell[3]), cap: Ex.mapCap(cells.cells.reduce((s, c) => s + c[1], 0), 3992000) });
    const n = sel.size ? cells.cells.filter((x) => matches(x[3])).length : cells.cells.length;
    $('#b-mapn').textContent = (sel.size ? num(n) + ' ' + T('of') + ' ' : '') + num(cells.cells.length) + (cells.total > cells.cells.length ? ' (' + T('the largest {n} of {m} transactions are drawn', { n: num(cells.cells.length), m: num(cells.total) }) + ')' : '');
  }

  function chips(f) {
    const out = [(f & 1) ? 'RBF enabled' : 'RBF disabled'];
    if ((f >> 1) & 3) out.push('Version ' + ((f >> 1) & 3));
    FILTERS.slice(1).forEach(([, l]) => l.forEach(([id, name, fn]) => { if (fn(f)) out.push(name); }));
    return out.map((x) => `<em class="mchip">${esc(T(x))}</em>`).join('');
  }

  function mapTip(r, e, pinned) {
    const tip = $('#b-mtip'), wrap = tip.parentElement.getBoundingClientRect();
    const t = r.it;
    tip.innerHTML = `${kv(T('Transaction'), `<a href="/tx/${esc(t.id)}?block=${esc(b.hash)}">${esc(short(t.id, 8, 8))}</a>`)}${kv(T('Amount'), `${esc(amt(t.out))} ${esc(unitName())}`)}${kv(T('fee'), `${esc(amt(t.fee))} ${esc(unitName())}`)}${kv(T('fee rate'), `${esc(rate(t.rate))} l/vB`)}${kv(T('virtual size'), `${num(Math.ceil(t.a / 4))} vB`)}<div class="mchips">${chips(t.f || 0)}</div>`;
    tip.hidden = false;
    const x = e.clientX - wrap.left, y = e.clientY - wrap.top;
    tip.style.left = Math.max(4, Math.min(wrap.width - tip.offsetWidth - 4, x + 14)) + 'px';
    tip.style.top = Math.max(4, Math.min(wrap.height - tip.offsetHeight - 4, y + 14)) + 'px';
    tip.classList.toggle('pin', !!pinned);
  }

  async function map() {
    let d;
    try { d = await get(`/block/${encodeURIComponent(id)}/cells`); } catch (_) { return; }
    if (!d.cells.length) return;
    cells = d;
    $('#b-map').hidden = false;
    const c = $('#b-tm'), tip = $('#b-mtip');
    const at = (e) => { const r = c.getBoundingClientRect(); return Treemap.hit(rects, e.clientX - r.left, e.clientY - r.top); };
    c.addEventListener('pointermove', (e) => { if (e.pointerType !== 'mouse') return; const r = at(e); if (r) mapTip(r, e); else tip.hidden = true; });
    c.addEventListener('pointerleave', () => { if (!tip.classList.contains('pin')) tip.hidden = true; });
    c.addEventListener('click', (e) => {
      const r = at(e);
      if (!r) { tip.hidden = true; tip.classList.remove('pin'); return; }
      if (e.pointerType === 'mouse' || e.pointerType === undefined) SPA.go(`/tx/${r.it.id}?block=${b.hash}`);
      else mapTip(r, e, true);
    });
    if (window.ResizeObserver) { ro = new ResizeObserver(drawMap); ro.observe(c.parentElement); }
    $('#b-fbtn').addEventListener('click', () => {
      const f = $('#b-filter');
      f.hidden = !f.hidden;
      $('#b-fbtn').setAttribute('aria-expanded', String(!f.hidden));
      if (!f.hidden) filterPanel();
    });
    $('#b-filter').addEventListener('click', (e) => {
      const t = e.target.closest('button');
      if (!t) return;
      if (t.dataset.mode) mode = t.dataset.mode;
      else if (t.dataset.clear) sel.clear();
      else if (sel.has(t.dataset.f)) sel.delete(t.dataset.f);
      else sel.add(t.dataset.f);
      filterPanel();
      drawMap();
    });
    drawMap();
  }

  const stripDraw = () => {
    const el = $('#b-strip');
    if (!el || !b) return;
    $('#b-stripsec').hidden = false;
    const older = stripList.length && stripList[stripList.length - 1].height > 0 ? `<button type="button" class="tile older" id="b-older">${esc(T('LOAD OLDER'))}</button>` : '';
    el.innerHTML = stripList.map((x) => Ex.tile('conf', x)).join('') + older;
    paint(el);
    const cur = el.querySelector(`a.tile[href="/block/${b.hash}"]`);
    if (cur) { el.classList.add('hascur'); cur.classList.add('cur'); el.scrollLeft = cur.offsetLeft - (el.clientWidth - cur.offsetWidth) / 2; }
    if (!el.dataset.drag) { el.dataset.drag = '1'; Ex.stripDrag(el); }
    const ob = $('#b-older');
    if (ob) ob.addEventListener('click', async () => {
      ob.disabled = true;
      try { stripList = stripList.concat(await get('/blocks/' + (stripList[stripList.length - 1].height - 1))); } catch (_) { ob.disabled = false; return; }
      const keep = el.scrollLeft;
      stripDraw();
      $('#b-strip').scrollLeft = keep;
    });
  };

  async function strip() {
    const h = b.height;
    const have = stripList.some((x) => x.height === h);
    if (!have) {
      try { stripList = await get('/blocks/' + (h + 6)); } catch (_) { stripList = []; }
      if (!stripList.some((x) => x.height === h)) { try { stripList = await get('/blocks/' + h); } catch (_) { return; } }
    }
    stripDraw();
  }

  async function load() {
    try {
      b = await get('/block/' + encodeURIComponent(id));
    } catch (e) {
      $('#b-head').innerHTML = `<h1 class="xh"><span>${esc(T('BLOCK'))}</span></h1><p class="${e.status === 404 ? 'warn' : 'err'}">${esc(e.status === 404 ? T('this block does not exist (yet)') : T('the explorer does not answer') + ' (' + e.message + ')')}</p>`;
      return;
    }
    document.title = pageTitle(T('Block') + ' ' + num(b.height));
    head();
    boxes();
    coinbase();
    const i = Modules.info || {};
    $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc(i.network || '')}</b></span><span>${esc(T('block'))} <b>${num(b.height)}</b></span><span>txs <b>${num(b.nTx)}</b></span><span>${esc(T('confirmations'))} <b>${num(b.confirmations)}</b></span>`;
    strip();
    if (!b.pruned) { more(); map(); }
  }

  function mount(root) {
    chrome();
    id = decodeURIComponent(location.pathname.split('/')[2] || '');
    b = null; shown = 0; total = 0; loading = false; cells = null; rects = [];
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    copyHandler(root, offs);
    $('#b-more').addEventListener('click', more);
    Modules.ready.then(load);
  }
  function unmount() { if (ro) { ro.disconnect(); ro = null; } timers.splice(0).forEach(clearInterval); offs.splice(0).forEach((f) => f()); }
  return { mount, unmount };
})();

/* ---------- transaction ---------- */
Views.tx = (() => {
  const offs = [], timers = [];
  let t = null, proj = null, id = '', hint = '', dtOpen = false;

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <div id="t-head"></div>
      <section class="xb xw" id="t-flow" hidden aria-label="${esc(T('Inputs and outputs'))}">${h2('INPUTS AND OUTPUTS', '', 't-io')}<div id="t-flowbody"></div></section>
      <div class="xg" id="t-boxes"></div>
      <section class="xb xw" id="t-raw" hidden aria-label="${esc(T('Scripts and raw data'))}">${h2('SCRIPTS AND RAW DATA')}<div id="t-rawbody"></div></section>
    </main>`;

  // the first projected block whose lowest fee rate this transaction reaches
  function eta() {
    if (!proj || t.feeRate == null) return '';
    const i = proj.blocks.findIndex((b) => t.feeRate >= b.feeRange[0]);
    if (i < 0) return `<p class="warn">${esc(T('The fee rate is below what the projected blocks hold, so the transaction waits in the backlog until blocks have room.'))}</p>`;
    return `<p class="hl">${esc(T('Likely in projected block {b}, in about {t}.', { b: i === 0 ? T('NEXT') : '+' + i, t: dur((i + 1) * 60) }))} ${lnk('/mempool-block/' + i, T('OPEN') + ' >')}</p>`;
  }

  function head() {
    const s = t.status;
    const state = s.confirmed ? `<span class="state ok">${esc(T('CONFIRMED'))}</span> <span class="dim">${esc(T('{n} confirmations', { n: num(s.confirmations) }))}</span>` : `<span class="state warn pulse">${esc(T('UNCONFIRMED'))}</span> <span class="dim">${esc(T('in the mempool'))}</span>`;
    const where = s.confirmed ? `<p>${esc(T('in block'))} ${lnk('/block/' + s.hash, '#' + num(s.height))} <span class="dim">${esc(stamp(s.time))}</span></p>` : '';
    $('#t-head').innerHTML = `<h1 class="xh"><span>${esc(T('TRANSACTION'))}</span>${t.pq ? pqTag() : ''}</h1>${hashRow('txid', t.txid)}<p class="watch">${Alerts.button('tx', t.txid)}</p><p class="stat">${state}</p>${where}${s.confirmed ? '' : eta()}`;
  }

  function flowBox() {
    $('#t-flow').hidden = false;
    $('#t-io').textContent = `${t.inputs.length} ${T('in')}, ${t.outputs.length} ${T('out')}`;
    const sumIn = t.coinbase ? null : t.inputs.reduce((a, i) => (a == null || i.value == null ? null : a + i.value), 0);
    const dia = sankey(t);
    const hid = localStorage.getItem('photon-flow') === '0';
    $('#t-flowbody').innerHTML = (dia ? `<div class="skwrap"><button type="button" class="csv" id="t-skbtn">${esc(hid ? T('Show diagram') : T('Hide diagram'))}</button><div id="t-sk"${hid ? ' hidden' : ''}>${dia}</div></div>` : '') + `<div id="t-fl">${flow(t, 50)}</div>` + `<div class="totals">${[sumIn == null ? '' : kv(T('total in'), elek(sumIn)), kv(T('total out'), elek(t.totalOut)), t.fee == null ? '' : kv(T('fee'), elek(t.fee), 'hl')].join('')}</div>`;
    $('#t-flowbody').insertAdjacentHTML('beforeend', `<p class="dtl"><button type="button" class="csv" id="t-dtbtn">${esc(T('Details'))}</button></p><div id="t-dt"${dtOpen ? '' : ' hidden'}>${ioDetails(t)}</div>`);
    $('#t-fl').hidden = dtOpen;
    $('#t-dtbtn').addEventListener('click', () => { const d = $('#t-dt'); d.hidden = !d.hidden; dtOpen = !d.hidden; $('#t-fl').hidden = dtOpen; });
    const sk = $('#t-sk');
    if (sk) {
      const tip = document.createElement('div');
      tip.className = 'sktip';
      tip.hidden = true;
      sk.parentElement.append(tip);
      const hide = () => { tip.hidden = true; sk.querySelectorAll('.hv').forEach((e) => e.classList.remove('hv')); sk.classList.remove('hov'); };
      const move = (e) => {
        const p = e.target.closest && e.target.closest('path[data-tip]');
        if (!p) return hide();
        if (tip._p !== p) { sk.querySelectorAll('.hv').forEach((x) => x.classList.remove('hv')); p.classList.add('hv'); tip.innerHTML = p.dataset.tip; tip._p = p; }
        sk.classList.add('hov');
        tip.hidden = false;
        const r = sk.parentElement.getBoundingClientRect();
        tip.style.left = Math.min(r.width - tip.offsetWidth - 4, Math.max(4, e.clientX - r.left + 14)) + 'px';
        tip.style.top = Math.max(4, e.clientY - r.top + 14) + 'px';
      };
      sk.addEventListener('pointermove', move);
      sk.addEventListener('pointerleave', () => { hide(); tip._p = null; });
    }
    const sb = $('#t-skbtn');
    if (sb) sb.addEventListener('click', () => { const d = $('#t-sk'); d.hidden = !d.hidden; localStorage.setItem('photon-flow', d.hidden ? '0' : '1'); sb.textContent = d.hidden ? T('Show diagram') : T('Hide diagram'); });
  }

  function boxes() {
    const m = t.mempool;
    const rel = (list) => (list && list.length ? list.map((x) => `<div>${lnk('/tx/' + x, x, 'hash')}</div>`).join('') : span('dim', T('none')));
    $('#t-boxes').innerHTML = `<section class="xb" aria-label="${esc(T('Details'))}">${h2('DETAILS')}<div>${[
      kv(T('size'), `${num(t.size)} B`), kv(T('virtual size'), `${num(t.vsize)} vB`), kv(T('weight'), `${num(t.weight)} WU`),
      t.fee == null ? '' : kv(T('fee'), `${elek(t.fee)} (${num(t.fee)} lepton)`, 'hl'),
      t.feeRate == null ? '' : kv(T('fee rate'), `<span class="chip" data-h="${hueOf(t.feeRate)}">${rate(t.feeRate)} l/vB</span>`),
      kv(T('version'), esc(t.version)), kv('locktime', num(t.locktime)), kv(T('witness id'), `<span class="hash">${esc(t.wtxid)}</span>`),
    ].join('')}</div></section>` + (m ? `<section class="xb" aria-label="Mempool">${h2('MEMPOOL')}<div>${[
      kv(T('first seen'), stamp(m.firstSeen) + ' (' + T('{t} ago', { t: dur(Date.now() / 1000 - m.firstSeen) }) + ')'), kv(T('replaceable (RBF)'), m.replaceable ? T('yes') : T('no'), m.replaceable ? 'warn' : ''),
      kv(T('ancestors'), `${num(m.ancestors.count)} (${num(m.ancestors.size)} vB)`), kv(T('descendants'), `${num(m.descendants.count)} (${num(m.descendants.size)} vB)`),
    ].join('')}<p class="dim">${esc(T('depends on'))}</p>${rel(m.depends)}<p class="dim">${esc(T('spent by'))}</p>${rel(m.spentBy)}</div></section>` : '') + (t.pq ? pqBox(t.pq, t.flags) : '') + cpfpBox() + replacesBox();
    paint($('#t-boxes'));
    paint($('#t-head'));
  }

  function raw() {
    $('#t-raw').hidden = false;
    const ins = t.inputs.map((i, n) => `<div class="kv"><span class="k">${esc(T('input'))} ${n}</span><span class="v hash">${i.coinbase ? 'coinbase ' + esc(i.script) : `${esc(i.script || T('(empty)'))}, ${i.witness} ${esc(T('witness items'))}${i.witnessSizes && i.witnessSizes.length ? ' (' + i.witnessSizes.map((s) => num(s) + ' B').join(', ') + ')' : ''}`}</span></div>`).join('');
    const outs = t.outputs.map((o) => `<div class="kv"><span class="k">${esc(T('output'))} ${o.n}</span><span class="v hash">${esc(o.type || '')} ${esc(o.script || '')}</span></div>`).join('');
    $('#t-rawbody').innerHTML = `${ins}${outs}<details><summary>${esc(T('raw transaction hex'))}</summary><p class="hash raw">${esc(t.hex || '')}</p>${t.hex ? copyBtn(t.hex) : ''}</details>`;
  }

  const pctMore = (a, b) => (a > 0 ? '+' + Math.round((b / a - 1) * 100) + '%' : '');
  const frate = (f, v) => (v > 0 ? rate(f / v) + ' l/vB' : '-');

  function replacedView() {
    const r = t.replaced;
    document.title = pageTitle(T('Transaction') + ' ' + short(t.txid, 8, 4));
    $('#t-head').innerHTML = `<h1 class="xh"><span>${esc(T('TRANSACTION'))}</span></h1>${hashRow('txid', t.txid)}<p class="stat"><span class="state err">${esc(T('REPLACED'))}</span> <span class="dim">${esc(T('{t} ago', { t: dur(Date.now() / 1000 - r.time) }))}</span></p>`;
    $('#t-boxes').innerHTML = `<section class="xb xw stale">${h2('REPLACED TRANSACTION')}<div><p class="warn">${esc(T('The mempool dropped this transaction because another one spends the same inputs and pays more.'))}</p>${[
      kv(T('replaced by'), `<span class="hash">${lnk('/tx/' + r.by, r.by)}</span>`),
      kv(T('old fee rate'), `${frate(r.fee, r.vsize)} (${elek(r.fee)})`), kv(T('new fee rate'), `<span class="hl">${frate(r.byFee, r.byVsize)} (${elek(r.byFee)})</span> ${esc(pctMore(r.fee / Math.max(1, r.vsize), r.byFee / Math.max(1, r.byVsize)))}`),
      kv(T('signalled RBF'), r.signalled ? T('yes') : T('no, replaced under full RBF'), r.signalled ? '' : 'warn'),
    ].join('')}</div></section>`;
    $('#t-flow').hidden = true;
    $('#t-raw').hidden = true;
    $('#statusline').innerHTML = `<span class="err">${esc(T('status'))} <b>${esc(T('replaced'))}</b></span>`;
  }

  function cpfpBox() {
    const c = t.mempool && t.mempool.cluster;
    if (!c || (!c.ancestors.length && !c.descendants.length)) return '';
    const row = (kind, x) => `<tr><td data-label="txid">${lnk('/tx/' + x.txid, short(x.txid, 10, 8))}</td><td data-label="${esc(T('relation'))}">${esc(T(kind))}</td><td data-label="${esc(T('fee rate'))}">${esc(rate(x.rate))} l/vB</td><td data-label="${esc(T('virtual size'))}">${num(x.vsize)} vB</td></tr>`;
    const rows = c.ancestors.map((x) => row('ancestor', x)).join('') + c.descendants.map((x) => row('descendant', x)).join('');
    const pkg = (v) => (v == null ? '-' : rate(v) + ' l/vB');
    return `<section class="xb xw" aria-label="CPFP">${h2('CPFP', 'package of parents and children in the mempool')}<div>${[
      kv(T('own fee rate'), pkg(c.ownRate)), c.ancestors.length ? kv(T('with its ancestors'), pkg(c.ancestorRate)) : '', c.descendants.length ? kv(T('with its descendants'), pkg(c.descendantRate)) : '',
      kv(T('effective fee rate'), `<span class="hl">${pkg(c.effectiveRate)}</span> <em class="dim">${esc(T('(approximate, what a miner sees)'))}</em>`),
    ].join('')}<table class="xt"><thead><tr><th>txid</th><th>${esc(T('relation'))}</th><th>${esc(T('fee rate'))}</th><th>${esc(T('virtual size'))}</th></tr></thead><tbody>${rows}</tbody></table></div></section>`;
  }

  function replacesBox() {
    if (!t.replaces || !t.replaces.length) return '';
    const rows = t.replaces.map((r) => `<tr><td data-label="txid">${lnk('/tx/' + r.txid, short(r.txid, 10, 8))}</td><td data-label="${esc(T('old fee rate'))}">${frate(r.fee, r.vsize)}</td><td data-label="${esc(T('new fee rate'))}">${frate(r.byFee, r.byVsize)}</td><td data-label="${esc(T('signalled RBF'))}">${r.signalled ? T('yes') : T('no')}</td></tr>`).join('');
    return `<section class="xb xw" aria-label="${esc(T('Replaced transactions'))}">${h2('REPLACES', 'transactions this one took the place of')}<div><table class="xt"><thead><tr><th>txid</th><th>${esc(T('old fee rate'))}</th><th>${esc(T('new fee rate'))}</th><th>${esc(T('signalled RBF'))}</th></tr></thead><tbody>${rows}</tbody></table></div></section>`;
  }

  function render() {
    if (t.replaced) { replacedView(); return; }
    document.title = pageTitle(T('Transaction') + ' ' + short(t.txid, 8, 4));
    head();
    flowBox();
    boxes();
    raw();
    const i = Modules.info || {};
    $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc(i.network || '')}</b></span><span class="${t.status.confirmed ? 'ok' : 'warn'}">${esc(T('status'))} <b>${esc(t.status.confirmed ? T('confirmed') : T('unconfirmed'))}</b></span>${t.fee == null ? '' : `<span>${esc(T('fee'))} <b>${num(t.fee)} lepton</b></span>`}`;
    paint($('#t-flow'));
  }

  async function load(first) {
    try {
      const q = hint ? '?block=' + encodeURIComponent(hint) : '';
      t = await get('/tx/' + encodeURIComponent(id) + q);
      if (t.status && !t.status.confirmed) { try { proj = await get('/mempool/blocks'); } catch (_) { proj = null; } }
      render();
    } catch (e) {
      if (first) {
        $('#t-head').innerHTML = `<h1 class="xh"><span>${esc(T('TRANSACTION'))}</span></h1>${hashRow('txid', id)}<p class="${e.status === 404 ? 'warn' : 'err'}">${esc(e.status === 404 ? T('not found: the transaction is not in the mempool, and the explorer only reads the newest blocks without an index (older blocks are pruned by the node). Open it from its block page.') : e.status === 400 ? e.message : T('the explorer does not answer') + ' (' + e.message + ')')}</p>`;
      }
    }
  }

  function mount(root) {
    chrome();
    id = decodeURIComponent(location.pathname.split('/')[2] || '');
    hint = new URLSearchParams(location.search).get('block') || '';
    t = null; proj = null; dtOpen = false;
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    copyHandler(root, offs);
    Modules.ready.then(() => load(true));
    // an unconfirmed or young transaction follows the chain
    timers.push(setInterval(() => { if (t && !t.replaced && (!t.status.confirmed || t.status.confirmations < 6)) keepOpen(() => load(false)); }, 10000));
  }
  function unmount() { timers.splice(0).forEach(clearInterval); offs.splice(0).forEach((f) => f()); }
  return { mount, unmount };
})();

/* ---------- address ---------- */
Views.address = (() => {
  const offs = [], timers = [];
  let addr = '', shown = 0, last = null, loading = false, incomplete = false, lastN = null, nodeBal = null, lastA = null;
  const isPq = (a) => /^[a-z]+1z/.test(a);

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <div id="a-head"></div>
      <p class="warn" id="a-note" hidden></p>
      <div class="xg" id="a-boxes"></div>
      <section class="xb xw" id="a-pend" hidden aria-label="${esc(T('Unconfirmed transactions'))}">${h2('UNCONFIRMED', 'in the mempool, not in a block yet', 'a-pcount')}<div id="a-ptxs"></div></section>
      <section class="xb xw" id="a-txsec" hidden aria-label="${esc(T('Transactions'))}">${h2('TRANSACTIONS', '', 'a-count')}<div id="a-txs"></div><div class="more"><button type="button" id="a-more" hidden>${esc(T('LOAD MORE'))}</button> <a class="csv" id="a-csv" href="#" download>CSV</a></div></section>
      <section class="xb xw" id="a-chk" hidden aria-label="${esc(T('Check against the node'))}">${h2('CHECK AGAINST THE NODE')}<div><p class="dim">${esc(T('The node scans its whole set of unspent outputs for this address and the result is compared with the index.'))}</p><p id="a-chkres" role="status"></p><button type="button" id="a-chkbtn">${esc(T('CHECK'))}</button></div></section>
      <section class="xb xw" id="a-usec" hidden aria-label="${esc(T('Unspent outputs'))}">${h2('UNSPENT OUTPUTS')}<div id="a-utxos"></div></section>
    </main>`;

  function summary(a) {
    const ix = a.index || {};
    const note = $('#a-note');
    incomplete = !ix.complete;
    note.hidden = false;
    note.textContent = ix.complete
      ? T('The index covers the blocks the node still has (from block {a} to {b}). Older history does not exist on the node.', { a: num(ix.from), b: num(ix.to) })
      : T('Indexing: {p} percent of the retained blocks read, history from block {a}. The figures can be incomplete until it is done.', { p: Math.round(ix.percent || 0), a: ix.from == null ? '-' : num(ix.from) });
    $('#a-boxes').innerHTML = `<section class="xb" aria-label="${esc(T('Balance'))}">${h2('BALANCE')}<div>${[
      kv(nodeBal ? T('balance (node)') : T('balance'), elek(nodeBal ? nodeBal.node.balance : a.balance), 'hl'), nodeBal && nodeBal.node.balance !== a.balance ? kv(T('indexed balance'), elek(a.balance), 'dim') : '', a.pending && a.pending.count ? kv(T('pending change'), (a.pending.delta > 0 ? '+' : a.pending.delta < 0 ? '-' : '') + elek(Math.abs(a.pending.delta)), a.pending.delta < 0 ? 'warn' : 'ok') : '', kv(T('received'), elek(a.received)), kv(T('spent'), elek(a.spent)), kv(T('transactions'), num(a.nTx)), kv(T('unspent outputs'), num(a.nUtxo)),
    ].join('')}</div></section>${isPq(a.address) ? `<section class="xb" aria-label="${esc(T('Post-quantum'))}">${h2('POST-QUANTUM', 'EIP-2')}<div><p>${esc(T('This is a post-quantum address (witness version 2). Spending from it needs an SLH-DSA signature of about 7.9 kB.'))}</p></div></section>` : ''}`;
  }

  const signed = (v) => `<span class="${v < 0 ? 'err' : v > 0 ? 'ok' : 'dim'}">${v > 0 ? '+' : v < 0 ? '-' : ''}${esc(amt(Math.abs(v)))}</span>`;
  function pendingBox(p) {
    const sec = $('#a-pend');
    sec.hidden = !p || !p.count;
    if (!p || !p.count) return;
    $('#a-pcount').textContent = num(p.count) + ' | ' + T('change') + ' ' + (p.delta > 0 ? '+' : p.delta < 0 ? '-' : '') + amt(Math.abs(p.delta));
    const rows = p.txs.map((t) => `<tr><td data-label="txid"><a href="/tx/${esc(t.txid)}">${esc(short(t.txid, 10, 8))}</a>${t.rbf ? ` <em class="regtag" title="${esc(T('replaceable (RBF)'))}">RBF</em>` : ''}</td><td data-label="${esc(T('first seen'))}">${t.time ? esc(T('{t} ago', { t: ago(t.time) })) : '-'}</td><td data-label="${esc(T('fee rate'))}">${esc(rate(t.rate))} l/vB</td><td data-label="${esc(T('change'))}">${signed(t.delta)}</td></tr>`).join('');
    $('#a-ptxs').innerHTML = `<table class="xt"><thead><tr><th>txid</th><th>${esc(T('first seen'))}</th><th>${esc(T('fee rate'))}</th><th>${esc(T('change'))}</th></tr></thead><tbody>${rows}</tbody></table>` +
      (p.complete ? '' : `<p class="warn">${esc(T('The explorer is still reading the mempool ({a} of {b} transactions), more may follow.', { a: num(p.tracked), b: num(p.total) }))}</p>`);
  }

  async function more() {
    if (loading) return;
    loading = true;
    const btn = $('#a-more');
    btn.disabled = true;
    let again = false;
    try {
      const p = await get(`/address/${encodeURIComponent(addr)}/txs` + (last ? `?after=${last.height}:${last.pos}` : ''));
      const rows = p.txs.map((t) => `<tr><td data-label="txid"><a href="/tx/${esc(t.txid)}">${esc(short(t.txid, 10, 8))}</a></td><td data-label="${esc(T('block'))}"><a href="/block/${esc(t.height)}">${num(t.height)}</a></td><td data-label="${esc(T('time'))}">${t.time ? esc(stamp(t.time)) : '-'}</td><td data-label="${esc(T('change'))}" class="${t.delta < 0 ? 'neg' : 'pos'}">${t.delta > 0 ? '+' : ''}${amt(t.delta)}</td></tr>`).join('');
      if (!last) $('#a-txs').innerHTML = `<table class="xt"><thead><tr><th>txid</th><th>${esc(T('block'))}</th><th>${esc(T('time'))}</th><th>${esc(T('change'))}</th></tr></thead><tbody id="a-rows"></tbody></table>`;
      $('#a-rows').insertAdjacentHTML('beforeend', rows);
      if (p.txs.length) last = p.txs[p.txs.length - 1];
      shown += p.txs.length;
      $('#a-txsec').hidden = !shown;
      $('#a-count').textContent = num(shown) + (p.more ? '+' : '');
      btn.hidden = !p.more;
      again = !!p.more;
    } catch (e) { $('#a-txs').insertAdjacentHTML('beforeend', `<p class="err">${esc(e.message)}</p>`); }
    btn.disabled = false;
    loading = false;
    return again;
  }

  const VERDICT = {
    match: ['ok', 'The index and the node agree: {b} {u} in {n} unspent outputs.'],
    older: ['ok', 'The node holds {d} {u} more than the index. That is expected when the address has unspent outputs older than the blocks the index covers.'],
    mismatch: ['err', 'The index holds {d} {u} more than the node reports. The index may have missed a spend; this should not happen.'],
    indexing: ['warn', 'The index is still being built, so the figures cannot be compared yet.'],
    behind: ['warn', 'The chain moved while checking. Check again in a moment.'],
  };

  async function check() {
    const btn = $('#a-chkbtn'), out = $('#a-chkres');
    btn.disabled = true;
    out.className = 'dim';
    out.textContent = T('scanning the unspent outputs ...');
    try {
      const r = await get(`/address/${encodeURIComponent(addr)}/check`);
      const [cls, text] = VERDICT[r.verdict] || ['warn', r.verdict];
      out.className = cls;
      out.textContent = T(text, { b: amt(r.node.balance), n: num(r.node.nUtxo), d: amt(Math.abs(r.difference)), u: unitName() }) + ' (' + T('node') + ': ' + amt(r.node.balance) + ', ' + T('index') + ': ' + amt(r.index.balance) + ')';
    } catch (e) {
      out.className = 'err';
      out.textContent = T('the check failed') + ' (' + e.message + ')';
    }
    btn.disabled = false;
  }

  function renderUtxos(u, total) {
      $('#a-usec').hidden = !u.length;
      $('#a-utxos').innerHTML = `<table class="xt"><thead><tr><th>${esc(T('output'))}</th><th>${esc(T('block'))}</th><th>${esc(T('value'))}</th></tr></thead><tbody>${u.map((o) => `<tr><td data-label="${esc(T('output'))}"><a href="/tx/${esc(o.txid)}">${esc(short(o.txid, 10, 8))}:${esc(o.n)}</a></td><td data-label="${esc(T('block'))}"><a href="/block/${esc(o.height)}">${num(o.height)}</a></td><td data-label="${esc(T('value'))}">${amt(o.value)}</td></tr>`).join('')}</tbody></table>`;
      if (total && total > u.length) $('#a-utxos').insertAdjacentHTML('beforeend', `<p class="dim">${esc(T('the newest {n} of {m} unspent outputs are listed', { n: num(u.length), m: num(total) }))}</p>`);
  }

  async function utxos() {
    if (nodeBal && nodeBal.unspents) return;
    try {
      const u = await get(`/address/${encodeURIComponent(addr)}/utxos`);
      renderUtxos(u, null);
    } catch (_) { /* the list is optional */ }
  }

  const status = (a) => { $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc((Modules.info || {}).network || '')}</b></span><span>${esc(T('balance'))} <b>${amt(nodeBal ? nodeBal.node.balance : a.balance)}</b></span><span>${esc(T('transactions'))} <b>${num(a.nTx)}</b></span>`; };

  // the node's set of unspent outputs is always complete, so its balance is shown while the index is still being built
  async function nodeBalance() {
    try {
      nodeBal = await get(`/address/${encodeURIComponent(addr)}/check`);
      if (nodeBal.unspents) renderUtxos(nodeBal.unspents, nodeBal.node.nUtxo);
      if (lastA) { summary(lastA); status(lastA); }
    } catch (_) { /* the index figure stays */ }
  }

  async function load(first) {
    try {
      const a = await get('/address/' + encodeURIComponent(addr));
      lastA = a;
      summary(a);
      pendingBox(a.pending);
      const changed = !first && lastN != null && a.nTx !== lastN;
      lastN = a.nTx;
      $('#a-chk').hidden = false;
      status(a);
      if (first) { more(); utxos(); nodeBalance(); }
      else if (changed || (a.index && !a.index.complete)) { const keep = shown; shown = 0; last = null; utxos(); let m; do { m = await more(); } while (m && shown < keep); }
    } catch (e) {
      if (first) $('#a-head').insertAdjacentHTML('beforeend', `<p class="${e.status === 400 ? 'warn' : 'err'}">${esc(e.status === 400 ? T(e.message) : T('the explorer does not answer') + ' (' + e.message + ')')}</p>`);
    }
  }

  function mount(root) {
    chrome();
    addr = decodeURIComponent(location.pathname.split('/')[2] || '');
    if (/^(t|r)?be1/i.test(addr)) addr = addr.toLowerCase();
    shown = 0; last = null; loading = false; incomplete = false; lastN = null; nodeBal = null; lastA = null;
    document.title = pageTitle(T('Address') + ' ' + short(addr, 8, 4));
    root.innerHTML = TEMPLATE();
    { const c = root.querySelector('#a-csv'); if (c) c.href = '/explorer/v1/export/address/' + encodeURIComponent(addr) + '/txs.csv'; }
    Ex.bindSearch(root);
    copyHandler(root, offs);
    $('#a-more').addEventListener('click', more);
    $('#a-chkbtn').addEventListener('click', check);
    $('#a-head').innerHTML = `<h1 class="xh"><span>${esc(T('ADDRESS'))}</span>${isPq(addr) ? pqTag() : ''}</h1>${hashRow(T('address'), addr)}<p class="watch">${Alerts.button('address', addr)}</p>`;
    Modules.ready.then(() => load(true));
    timers.push(setInterval(() => keepOpen(() => load(false)), 10000));
    timers.push(setInterval(nodeBalance, 60000));
  }
  function unmount() { timers.splice(0).forEach(clearInterval); offs.splice(0).forEach((f) => f()); }
  return { mount, unmount };
})();

/* ---------- replaced transactions ---------- */
Views.rbf = (() => {
  const offs = [], timers = [];
  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <h1 class="xh"><span>${esc(T('REPLACED TRANSACTIONS'))}</span></h1>
      <p class="dim">${esc(T('Transactions the mempool dropped because another one spends the same inputs and pays more (RBF). The explorer records them from the moment it runs.'))}</p>
      <section class="xb xw" aria-label="${esc(T('Replaced transactions'))}">${h2('REPLACED', 'newest first', 'r-count')}<div id="r-body"></div></section>
    </main>`;

  const frate = (f, v) => (v > 0 ? rate(f / v) : '-');
  async function load() {
    try {
      const list = await get('/rbf');
      $('#r-count').textContent = num(list.length);
      $('#r-body').innerHTML = list.length
        ? `<table class="xt"><thead><tr>${['old tx', 'replaced', 'new tx', 'old fee rate', 'new fee rate', 'fee gain', 'signalled RBF'].map((c) => `<th>${esc(T(c))}</th>`).join('')}</tr></thead><tbody>${list.map((r) => `<tr>
          <td data-label="${esc(T('old tx'))}">${lnk('/tx/' + r.txid, short(r.txid, 10, 8))}</td>
          <td data-label="${esc(T('replaced'))}">${esc(T('{t} ago', { t: ago(r.time) }))}</td>
          <td data-label="${esc(T('new tx'))}">${lnk('/tx/' + r.by, short(r.by, 10, 8))}</td>
          <td data-label="${esc(T('old fee rate'))}">${frate(r.fee, r.vsize)} l/vB</td>
          <td data-label="${esc(T('new fee rate'))}"><span class="hl">${frate(r.byFee, r.byVsize)} l/vB</span></td>
          <td data-label="${esc(T('fee gain'))}">+${amt(Math.max(0, (r.byFee || 0) - (r.fee || 0)))}</td>
          <td data-label="${esc(T('signalled RBF'))}">${r.signalled ? esc(T('yes')) : `<em class="regtag" title="${esc(T('replaced under full RBF'))}">FULL RBF</em>`}</td></tr>`).join('')}</tbody></table>`
        : `<p class="dim">${esc(T('no replaced transactions recorded yet'))}</p>`;
    } catch (e) { $('#r-body').innerHTML = `<p class="err">${esc(e.message)}</p>`; }
  }

  function mount(root) {
    chrome();
    document.title = pageTitle(T('Replaced transactions'));
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    Modules.ready.then(() => { const i = Modules.info || {}; $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc(i.network || '')}</b></span>`; load(); });
    timers.push(setInterval(load, 15000));
  }
  function unmount() { timers.splice(0).forEach(clearInterval); offs.splice(0).forEach((f) => f()); }
  return { mount, unmount };
})();

/* ---------- broadcast a signed transaction ---------- */
Views.broadcast = (() => {
  const offs = [];
  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <h1 class="xh"><span>${esc(T('BROADCAST TRANSACTION'))}</span></h1>
      <p class="dim">${esc(T('Send a signed transaction, as hex, to the network through this node. The node checks it with its own rules and refuses what it would not relay.'))}</p>
      <section class="xb xw" aria-label="${esc(T('Broadcast'))}">${h2('RAW TRANSACTION', 'hex', 'b-len')}
        <textarea id="b-hex" class="bx" rows="8" spellcheck="false" autocomplete="off" autocapitalize="off" aria-label="${esc(T('Signed transaction as hex'))}" placeholder="${esc(T('Signed transaction as hex'))}"></textarea>
        <div class="more"><button type="button" id="b-send" disabled>${esc(T('BROADCAST'))}</button></div>
        <div id="b-out" role="status" aria-live="polite"></div>
      </section>
    </main>`;

  const clean = (s) => s.replace(/\s+/g, '');
  const valid = (h) => h.length > 0 && h.length % 2 === 0 && /^[0-9a-fA-F]+$/.test(h);

  async function send() {
    const hex = clean($('#b-hex').value), out = $('#b-out'), btn = $('#b-send');
    btn.disabled = true;
    out.innerHTML = `<p class="dim">${esc(T('sending...'))}</p>`;
    try {
      const r = await fetch('/explorer/v1/tx', { method: 'POST', headers: { 'Content-Type': 'text/plain' }, body: hex });
      let j = {};
      try { j = await r.json(); } catch (_) { /* no JSON body */ }
      if (r.ok && j.txid) out.innerHTML = `<p class="ok">${esc(T('The node accepted the transaction.'))}</p><p>${lnk('/tx/' + j.txid, j.txid)}</p>`;
      else out.innerHTML = `<p class="err">${esc(r.status === 429 ? T('Too many requests, try again in a moment.') : j.error || 'HTTP ' + r.status)}${j.code ? ` <span class="dim">(${esc(String(j.code))})</span>` : ''}</p>`;
    } catch (e) { out.innerHTML = `<p class="err">${esc(e.message)}</p>`; }
    btn.disabled = !valid(clean($('#b-hex').value));
  }

  function mount(root) {
    chrome();
    document.title = pageTitle(T('Broadcast transaction'));
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    const ta = $('#b-hex'), btn = $('#b-send');
    ta.addEventListener('input', () => { const h = clean(ta.value); $('#b-len').textContent = h ? T('{n} bytes', { n: num(Math.floor(h.length / 2)) }) : ''; btn.disabled = !valid(h); });
    btn.addEventListener('click', send);
    Modules.ready.then(() => {
      const i = Modules.info || {};
      $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc(i.network || '')}</b></span>`;
      if (i.broadcast === false) { ta.disabled = true; $('#b-out').innerHTML = `<p class="err">${esc(T('Broadcasting is switched off on this instance.'))}</p>`; }
    });
  }
  function unmount() { offs.splice(0).forEach((f) => f()); }
  return { mount, unmount };
})();

/* ---------- block list ---------- */
Views.blocks = (() => {
  const offs = [];
  let list = [], loading = false;
  const cols = ['height', 'age', 'time', 'txs', 'size', 'fill', 'fees', 'median', 'range', 'reward'];

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <section class="xb xw" id="l-forks" aria-label="${esc(T('Forks'))}" hidden></section>
      <section class="xb xw" aria-label="${esc(T('Blocks'))}">${h2('BLOCKS', 'newest first', '')}<div id="l-body"></div><div class="more"><button type="button" id="l-more">${esc(T('LOAD OLDER'))}</button> <a class="csv" href="/explorer/v1/export/blocks.csv?count=100" download>CSV</a></div></section>
    </main>`;

  function render() {
    const rows = list.map((b) => {
      const cells = [num(b.height), T('{t} ago', { t: ago(b.time) }), stamp(b.time), num(b.nTx), wbytes(b.size), pct(b.fill), amt(b.totalFees), rate(b.medianFee) + ' l/vB', `${rate(b.feeRange[0])} - ${rate(b.feeRange[1])}`, amt(b.subsidy + b.totalFees)];
      return `<tr>${cells.map((c, n) => `<td data-label="${esc(T(cols[n]))}">${n === 0 ? `<a href="/block/${esc(b.hash)}">${esc(c)}</a>` : esc(c)}</td>`).join('')}</tr>`;
    }).join('');
    $('#l-body').innerHTML = `<table class="xt"><thead><tr>${cols.map((c) => `<th>${esc(T(c))}</th>`).join('')}</tr></thead><tbody>${rows}</tbody></table>`;
  }

  async function forks() {
    let d;
    try { d = await get('/chaintips'); } catch (_) { return; }
    const el = $('#l-forks');
    if (!el || (!d.tips.length && !d.stale.length)) return;
    const status = { 'valid-fork': T('valid fork'), 'valid-headers': T('headers only'), 'headers-only': T('headers only'), invalid: T('invalid') };
    const tipRows = d.tips.map((t) => `<tr><td data-label="${esc(T('height'))}">${num(t.height)}</td><td data-label="${esc(T('forked at'))}">${num(t.forkHeight)}</td><td data-label="${esc(T('length'))}">${num(t.branchLen)}</td><td data-label="${esc(T('status'))}">${esc(status[t.status] || t.status)}</td><td data-label="${esc(T('block'))}"><a href="/block/${esc(t.hash)}">${esc(short(t.hash, 10, 6))}</a></td></tr>`).join('');
    const onTip = new Set(d.tips.map((t) => t.hash));
    const staleRows = d.stale.filter((b) => !onTip.has(b.hash)).slice(0, 20).map((b) => `<tr><td data-label="${esc(T('height'))}">${num(b.height)}</td><td data-label="${esc(T('replaced'))}">${esc(T('{t} ago', { t: ago(b.replacedAt) }))}</td><td data-label="${esc(T('txs'))}">${num(b.nTx || 0)}</td><td data-label="${esc(T('miner'))}">${esc(b.tag || short(b.address, 10, 6) || '-')}</td><td data-label="${esc(T('block'))}"><a href="/block/${esc(b.hash)}">${esc(short(b.hash, 10, 6))}</a></td></tr>`).join('');
    el.hidden = false;
    el.innerHTML = h2('FORKS', 'branches next to the best chain and replaced blocks') +
      (tipRows ? `<table class="xt"><thead><tr>${['height', 'forked at', 'length', 'status', 'block'].map((c) => `<th>${esc(T(c))}</th>`).join('')}</tr></thead><tbody>${tipRows}</tbody></table>` : '') +
      (staleRows ? `<table class="xt"><thead><tr>${['height', 'replaced', 'txs', 'miner', 'block'].map((c) => `<th>${esc(T(c))}</th>`).join('')}</tr></thead><tbody>${staleRows}</tbody></table>` : '');
  }

  async function more() {
    if (loading) return;
    loading = true;
    try {
      const next = list.length ? await get('/blocks/' + (list[list.length - 1].height - 1)) : await get('/blocks');
      list = list.concat(next);
      render();
      $('#l-more').hidden = !next.length || list[list.length - 1].height === 0;
    } catch (e) { $('#l-body').insertAdjacentHTML('beforeend', `<p class="err">${esc(e.message)}</p>`); }
    loading = false;
  }

  function mount(root) {
    chrome();
    document.title = pageTitle(T('Blocks'));
    list = []; loading = false;
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    $('#l-more').addEventListener('click', more);
    Modules.ready.then(() => { const i = Modules.info || {}; $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc(i.network || '')}</b></span><span>${esc(T('height'))} <b>${num(i.tip ? i.tip.height : 0)}</b></span>`; more(); forks(); });
  }
  function unmount() { offs.splice(0).forEach((f) => f()); }
  return { mount, unmount };
})();

/* ---------- projected block ---------- */
Views.mblock = (() => {
  const offs = [], timers = [];
  let n = 0, data = null, rects = [], ro = null;

  const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
    <main class="ex">
      ${Ex.searchHtml()}
      <div id="m-head"></div>
      <section class="xb xw" aria-label="${esc(T('Projected block'))}">${h2('TRANSACTIONS', 'area is weight, color is fee rate')}<div class="pbk"><div class="tmwrap big"><canvas id="m-tm" aria-label="${esc(T('Transactions of the projected block, area is weight, color is fee rate'))}"></canvas></div><div class="tip" id="m-tip" role="status"></div>
        <div class="legend" aria-hidden="true"><span>${esc(T('cheap'))}</span><i></i><span>${esc(T('expensive'))}</span><b>${esc(T('gold: 8k WU or more, the size of a PQ payment'))}</b></div></div></section>
      <section class="xb xw" aria-label="${esc(T('Highest fee rates'))}">${h2('HIGHEST FEE RATES', 'first 50 transactions')}<div id="m-list"></div></section>
    </main>`;

  function draw() {
    const c = $('#m-tm');
    if (!c || !data) return;
    rects = Treemap.draw(c, data.cells, { cap: Ex.mapCap(data.weight, data.maxWeight) });
  }

  function render() {
    const fill = data.weight / data.maxWeight;
    $('#m-head').innerHTML = `<h1 class="xh"><span>${esc(T('PROJECTED BLOCK'))}</span> <b>${n === 0 ? esc(T('NEXT')) : '+' + n}</b><nav class="pn" aria-label="${esc(T('Neighbour blocks'))}">${n > 0 ? lnk('/mempool-block/' + (n - 1), '< ' + T('PREV'), 'nav') : `<span class="nav off">&lt; ${esc(T('PREV'))}</span>`}${lnk('/mempool-block/' + (n + 1), T('NEXT') + ' >', 'nav')}</nav></h1>
      <div class="big">${[[T('transactions'), num(data.nTx)], [T('weight'), num(data.weight) + ' WU'], [T('fill'), pct(fill)], [T('median fee'), rate(data.medianFee) + ' l/vB']].map(([k, v]) => `<div><span>${esc(k)}</span><b>${esc(v)}</b></div>`).join('')}</div>`;
    const top = data.cells.slice(0, 50).map((c) => {
      const r = (c[2] * 4) / Math.max(1, c[1]);
      return `<tr><td data-label="txid"><a href="/tx/${esc(c[0])}">${esc(short(c[0], 10, 8))}</a></td><td data-label="${esc(T('vsize'))}">${num(Math.ceil(c[1] / 4))} vB</td><td data-label="${esc(T('fee'))}">${amt(c[2])}</td><td data-label="${esc(T('fee rate'))}"><span class="chip" data-h="${hueOf(r)}">${rate(r)} l/vB</span></td></tr>`;
    }).join('');
    $('#m-list').innerHTML = `<table class="xt"><thead><tr><th>txid</th><th>${esc(T('vsize'))}</th><th>${esc(T('fee'))}</th><th>${esc(T('fee rate'))}</th></tr></thead><tbody>${top}</tbody></table>`;
    paint($('#m-list'));
    draw();
    $('#m-tip').textContent = data.nTx > data.cells.length ? T('the largest {n} of {m} transactions are drawn', { n: num(data.cells.length), m: num(data.nTx) }) : T('tap a transaction for its details');
    const i = Modules.info || {};
    $('#statusline').innerHTML = `<span>${esc(T('net'))} <b>${esc(i.network || '')}</b></span><span>${esc(T('projected block'))} <b>${n === 0 ? esc(T('NEXT')) : '+' + n}</b></span><span>txs <b>${num(data.nTx)}</b></span>`;
  }

  async function load() {
    try {
      data = await get('/mempool/blocks/' + n);
      render();
    } catch (e) {
      if (!data) $('#m-head').innerHTML = `<h1 class="xh"><span>${esc(T('PROJECTED BLOCK'))}</span></h1><p class="warn">${esc(e.status === 404 ? T('the mempool does not fill this many blocks') : T('the explorer does not answer') + ' (' + e.message + ')')}</p>`;
    }
  }

  function mount(root) {
    chrome();
    document.title = pageTitle(T('Projected block'));
    n = Number(location.pathname.split('/')[2]) || 0;
    data = null; rects = [];
    root.innerHTML = TEMPLATE();
    Ex.bindSearch(root);
    const c = $('#m-tm');
    const at = (e) => { const b = c.getBoundingClientRect(); return Treemap.hit(rects, e.clientX - b.left, e.clientY - b.top); };
    const tipFor = (r) => `<a href="/tx/${esc(r.it.id)}">${esc(short(r.it.id, 10, 6))}</a> | ${rate(r.it.rate)} l/vB | ${num(Math.ceil(r.it.a / 4))} vB | ${amt(r.it.fee)} ${unitName()}`;
    const ft = Ex.floatTip(c.parentElement);
    c.addEventListener('pointermove', (e) => { const r = at(e); if (e.pointerType !== 'mouse') return; if (r) { $('#m-tip').innerHTML = tipFor(r); ft.show(Ex.cellTip(r), e); } else ft.hide(); });
    c.addEventListener('pointerleave', () => ft.hide());
    c.addEventListener('click', (e) => { const r = at(e); if (r) $('#m-tip').innerHTML = tipFor(r); });
    if (window.ResizeObserver) { ro = new ResizeObserver(draw); ro.observe(c.parentElement); }
    Modules.ready.then(load);
    timers.push(setInterval(load, 10000));
  }
  function unmount() { if (ro) { ro.disconnect(); ro = null; } timers.splice(0).forEach(clearInterval); offs.splice(0).forEach((f) => f()); }
  return { mount, unmount };
})();
})();
