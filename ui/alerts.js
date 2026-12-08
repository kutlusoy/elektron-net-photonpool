'use strict';
// Watch a transaction or an address and get a browser notification when it confirms, is replaced or changes. Everything stays in this
// browser (localStorage); the page polls the public explorer API while a tab is open. Nothing is stored on the server.
window.Alerts = (() => {
  const KEY = 'photon-watch', LOG = 'photon-watch-log', MAX = 20, EVERY = 30000;
  let timer = null, busy = false;
  const read = (k) => { try { return JSON.parse(localStorage.getItem(k)) || []; } catch (_) { return []; } };
  const write = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch (_) { /* storage full or blocked */ } };
  const items = () => read(KEY);
  const id = (kind, ref) => kind + ':' + ref;
  const has = (kind, ref) => items().some((i) => i.id === id(kind, ref));
  const supported = () => 'Notification' in window;
  const label = (on) => (window.T ? T(on ? 'WATCHING' : 'WATCH') : on ? 'WATCHING' : 'WATCH');
  const fire = () => document.dispatchEvent(new CustomEvent('alerts'));

  function note(title, body, tag) {
    const log = read(LOG);
    log.unshift({ t: Math.floor(Date.now() / 1000), title, body });
    write(LOG, log.slice(0, 50));
    if (supported() && Notification.permission === 'granted') {
      try { new Notification(title, { body, tag, icon: '/favicon.ico' }); } catch (_) { /* some browsers refuse outside a service worker */ }
    }
    fire();
  }

  async function get(path) {
    const r = await fetch('/explorer/v1' + path, { cache: 'no-store' });
    if (r.status === 429) throw new Error('limit');
    return { status: r.status, body: r.ok ? await r.json() : null };
  }

  const money = (l) => amt(l) + ' ' + unitName();
  const short = (s) => (s.length > 16 ? s.slice(0, 8) + '...' + s.slice(-6) : s);

  async function checkTx(it) {
    const r = await get('/tx/' + it.ref);
    const was = it.state || '';
    if (r.status === 404) {
      if (was === 'pending') { it.state = 'missing'; note(T('Transaction dropped'), short(it.ref) + ': ' + T('no longer in the mempool and not found in a block'), it.id); }
      return;
    }
    if (!r.body) return;
    const t = r.body;
    if (t.replaced) {
      if (was !== 'replaced') { it.state = 'replaced'; note(T('Transaction replaced'), short(it.ref) + ' ' + T('replaced by') + ' ' + short(t.replaced.by), it.id); }
      return;
    }
    const s = t.status || {};
    if (!s.confirmed) { it.state = 'pending'; return; }
    const conf = s.confirmations || 1;
    if (was !== 'confirmed') { it.state = 'confirmed'; it.conf = conf; note(T('Transaction confirmed'), short(it.ref) + ' ' + T('in block {h}', { h: s.height }), it.id); }
    else if ((it.conf || 1) < 6 && conf >= 6) { it.conf = conf; note(T('Transaction final'), short(it.ref) + ': ' + T('{n} confirmations', { n: conf }), it.id); }
    else it.conf = conf;
  }

  async function checkAddress(it) {
    const r = await get('/address/' + it.ref);
    if (!r.body) return;
    const a = r.body, pend = a.pending || {};
    const print = [a.nTx, a.balance, pend.count || 0, pend.delta || 0].join('|');
    if (it.print && it.print !== print) {
      const d = pend.delta || 0;
      const body = (d > 0 ? T('incoming') + ' +' + money(d) : d < 0 ? T('outgoing') + ' -' + money(-d) : T('balance') + ' ' + money(a.balance)) + (pend.count ? ' (' + T('unconfirmed') + ')' : '');
      note(T('Address activity') + ' ' + short(it.ref), body, it.id);
    }
    it.print = print;
  }

  async function poll() {
    if (busy) return;
    busy = true;
    try {
      const list = items();
      for (const it of list) {
        try { await (it.kind === 'tx' ? checkTx(it) : checkAddress(it)); } catch (e) { if (e.message === 'limit') break; }
      }
      const now = items();
      write(KEY, now.map((n) => list.find((l) => l.id === n.id) || n));
      fire();
    } finally { busy = false; }
  }

  function run() {
    if (timer || !items().length) return;
    timer = setInterval(poll, EVERY);
    poll();
  }

  async function ask() {
    if (supported() && Notification.permission === 'default') { try { await Notification.requestPermission(); } catch (_) { /* denied */ } }
  }

  async function add(kind, ref) {
    const list = items();
    if (list.length >= MAX) return false;
    if (!list.some((i) => i.id === id(kind, ref))) list.push({ id: id(kind, ref), kind, ref, since: Math.floor(Date.now() / 1000) });
    write(KEY, list);
    await ask();
    run();
    poll();
    fire();
    return true;
  }

  function remove(kind, ref) {
    write(KEY, items().filter((i) => i.id !== id(kind, ref)));
    if (!items().length && timer) { clearInterval(timer); timer = null; }
    fire();
  }

  document.addEventListener('click', async (e) => {
    const b = e.target.closest && e.target.closest('[data-watch]');
    if (!b) return;
    const [kind, ...rest] = b.dataset.watch.split(':');
    const ref = rest.join(':');
    if (has(kind, ref)) remove(kind, ref); else if (!(await add(kind, ref))) { b.textContent = T('LIST FULL'); return; }
    b.textContent = label(has(kind, ref));
  });

  const button = (kind, ref) => `<button type="button" class="cp" data-watch="${esc(kind + ':' + ref)}" aria-pressed="${has(kind, ref)}" title="${esc(T('Notify me in this browser when it changes'))}">${esc(label(has(kind, ref)))}</button>`;

  run();
  return { button, items, log: () => read(LOG), clearLog: () => { write(LOG, []); fire(); }, remove, supported, ask, run, max: MAX };
})();

window.Views = window.Views || {};
(() => {
'use strict';
let off = null;

const TEMPLATE = () => `<div class="statusline" id="statusline" role="status" aria-live="off"></div>
  <main class="ex">
    ${Ex.searchHtml()}
    <h1 class="xh"><span>${esc(T('ALERTS'))}</span></h1>
    <p class="dim">${esc(T('Watch a transaction or an address with the WATCH button on its page. This browser then notifies you when a transaction confirms or is replaced, or when an address receives or spends. Nothing is stored on the server; the page checks every 30 seconds while a tab of this site is open.'))}</p>
    <section class="xb xw" aria-label="${esc(T('Notifications'))}"><h2><span>${esc(T('NOTIFICATIONS'))}</span></h2><div id="al-perm"></div></section>
    <section class="xb xw" aria-label="${esc(T('Watched'))}"><h2><span>${esc(T('WATCHED'))}</span><em id="al-n"></em></h2><div id="al-list"></div></section>
    <section class="xb xw" aria-label="${esc(T('History'))}"><h2><span>${esc(T('HISTORY'))}</span></h2><div id="al-log"></div><div class="more"><button type="button" id="al-clear">${esc(T('CLEAR'))}</button></div></section>
  </main>`;

function render() {
  const perm = !Alerts.supported() ? 'unsupported' : Notification.permission;
  $('#al-perm').innerHTML = perm === 'granted' ? `<p class="ok">${esc(T('Browser notifications are on.'))}</p>`
    : perm === 'denied' ? `<p class="warn">${esc(T('The browser blocks notifications for this site. Allow them in the site settings of the browser.'))}</p>`
    : perm === 'unsupported' ? `<p class="warn">${esc(T('This browser does not support notifications. Events are still listed below.'))}</p>`
    : `<p class="dim">${esc(T('Notifications are not enabled yet.'))}</p><button type="button" id="al-ask">${esc(T('ENABLE'))}</button>`;
  const list = Alerts.items();
  $('#al-n').textContent = list.length + ' / ' + Alerts.max;
  $('#al-list').innerHTML = list.length ? `<table class="xt"><tbody>${list.map((i) => `<tr><td>${esc(T(i.kind === 'tx' ? 'transaction' : 'address'))}</td><td><a href="/${i.kind === 'tx' ? 'tx' : 'address'}/${esc(i.ref)}">${esc(i.ref.length > 30 ? i.ref.slice(0, 14) + '...' + i.ref.slice(-10) : i.ref)}</a></td><td>${esc(i.state ? T(i.state) : '')}</td><td><button type="button" data-unwatch="${esc(i.id)}">${esc(T('REMOVE'))}</button></td></tr>`).join('')}</tbody></table>` : `<p class="dim">${esc(T('nothing watched yet'))}</p>`;
  const log = Alerts.log();
  $('#al-log').innerHTML = log.length ? `<table class="xt"><tbody>${log.map((l) => `<tr><td>${esc(fmtStamp(l.t))}</td><td>${esc(l.title)}</td><td>${esc(l.body)}</td></tr>`).join('')}</tbody></table>` : `<p class="dim">${esc(T('no events yet'))}</p>`;
}

function mount(root) {
  const i = Modules.info;
  if (i) $('#pool-name').textContent = i.name;
  $('#who').textContent = 'photon';
  const tag = $('#mode-tag');
  tag.textContent = 'LIVE';
  tag.className = 'tag live';
  root.innerHTML = TEMPLATE();
  Ex.bindSearch(root);
  render();
  const click = async (e) => {
    const t = e.target;
    if (t.id === 'al-ask') { await Alerts.ask(); render(); }
    else if (t.id === 'al-clear') Alerts.clearLog();
    else if (t.dataset && t.dataset.unwatch) { const [k, ...r] = t.dataset.unwatch.split(':'); Alerts.remove(k, r.join(':')); }
  };
  root.addEventListener('click', click);
  document.addEventListener('alerts', render);
  off = () => { root.removeEventListener('click', click); document.removeEventListener('alerts', render); };
}
function unmount() { if (off) off(); off = null; }
Views.alerts = { mount, unmount };
})();
