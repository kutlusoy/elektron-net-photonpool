'use strict';
// Single-page shell of the public pages: one document with a persistent title bar (music player, clock), views for the pool and the
// engine, miner and operator views that are swapped in place, so the music keeps playing across pages. Paths: / (the mempool view where the
// explorer module runs, else the pool), /pool (the pool where the explorer module takes the start page), /engine, /miner and /miner/<address>,
// /block/<height or hash>, /tx/<txid>, /address/<address>, /blocks and /mempool-block/<n> (explorer module), /ops (operator view, only where the admin API answers, i.e. on the operator port). What runs is asked once at /explorer/v1/info.
window.SPA = (() => {
  let current = null, token = 0;
  // what runs is asked once (Modules in common.js); a pool-only instance has no explorer module
  const modules = Modules;
  const modulesReady = Modules.ready.then(() => {
    const show = (n, on) => document.querySelectorAll('[data-nav=' + n + ']').forEach((a) => { a.hidden = !on; });
    ['mempool', 'blocks', 'mblock', 'mining', 'graphs', 'rbf', 'difficulty', 'apidocs', 'alerts'].forEach((n) => show(n, modules.explorer));
    show('broadcast', modules.explorer && (modules.info || {}).broadcast !== false);
    ['pool', 'engine', 'miner'].forEach((n) => show(n, modules.pool));
    document.querySelector('[data-grp=mempool]').hidden = !modules.explorer;
    document.querySelectorAll('[data-nav=pool]').forEach((a) => { a.setAttribute('href', modules.explorer ? '/pool' : '/'); });
  });
  const homeView = () => (modules.explorer ? 'mempool' : 'pool');
  const routeOf = (path) => (/^\/block\/[^/]+$/.test(path) ? 'block' : path === '/blocks' ? 'blocks' : path === '/mining' ? 'mining' : path === '/graphs' ? 'graphs' : path === '/rbf' ? 'rbf' : path === '/broadcast' ? 'broadcast' : path === '/api-docs' ? 'apidocs' : path === '/alerts' ? 'alerts' : path === '/difficulty' ? 'difficulty' : /^\/mempool-block\/\d+$/.test(path) ? 'mblock' : /^\/tx\/[^/]+$/.test(path) ? 'tx' : /^\/address\/[^/]+$/.test(path) ? 'address' : /^\/miner(\.html|\/|$)/.test(path) ? 'miner' : path === '/engine' ? 'engine' : path === '/ops' ? 'ops' : path === '/pool' ? 'pool' : path === '/' ? homeView() : 'pool');
  // the operator view exists only where the admin API answers; its script is loaded on demand and never offered by the public listener
  const opsReady = (async () => {
    try {
      await Modules.ready;
      if (!modules.pool) return false;
      const r = await fetch('/api/v1/summary', { cache: 'no-store' });
      if (!r.ok) return false;
      await new Promise((ok, no) => { const sc = document.createElement('script'); sc.src = '/ops.js'; sc.onload = ok; sc.onerror = no; document.head.append(sc); });
      document.querySelectorAll('[data-nav=ops]').forEach((a) => { a.hidden = false; });
      return !!(window.Views && Views.ops);
    } catch (_) { return false; }
  })();
  const root = () => document.getElementById('view');

  function cascade(r) {
    const grid = r.querySelector('main.grid');
    if (!grid) return;
    [...grid.querySelectorAll('.pane')].forEach((p, i) => p.style.setProperty('--i', i));
    grid.classList.add('entering');
    setTimeout(() => grid.classList.remove('entering'), 1200);
  }

  async function show(path, instant) {
    const mine = ++token;
    await modulesReady;
    if (mine !== token) return;
    let name = routeOf(path);
    const explorerView = name === 'mempool' || name === 'block' || name === 'tx' || name === 'blocks' || name === 'mblock' || name === 'address' || name === 'mining' || name === 'graphs' || name === 'rbf' || name === 'broadcast' || name === 'difficulty' || name === 'apidocs' || name === 'alerts';
    if (explorerView && !modules.explorer) name = homeView();
    if (!modules.pool && !explorerView) { name = 'mempool'; history.replaceState(null, '', '/'); }
    if (name === 'ops' && !(await opsReady)) { name = homeView(); history.replaceState(null, '', '/'); }
    if (mine !== token) return;
    const swap = () => {
      if (mine !== token) return;
      if (current) { try { Views[current].unmount(); } catch (_) { /* view already gone */ } }
      if (typeof Depth !== 'undefined') Depth.detach();
      const r = root();
      r.textContent = '';
      r.className = 'view v-' + name;
      current = name;
      const group = ['pool', 'engine', 'miner', 'ops'].includes(name) ? 'pool' : 'mempool';
      document.querySelectorAll('[data-nav]').forEach((a) => a.classList.toggle('on', a.dataset.nav === name));
      document.querySelectorAll('[data-grp]').forEach((a) => a.classList.toggle('on', a.dataset.grp === group));
      document.querySelectorAll('[data-sub]').forEach((e) => { e.hidden = e.dataset.sub !== group; });
      document.getElementById('subnav').hidden = false;
      document.querySelectorAll('[data-t]').forEach((a) => { if (!a.dataset.en) a.dataset.en = a.textContent; a.textContent = window.T ? T(a.dataset.en) : a.dataset.en; });
      document.title = pageTitle(name === 'pool' ? (modules.explorer ? 'Pool' : '') : name === 'mempool' ? 'Mempool' : name === 'block' ? 'Block' : name === 'blocks' ? 'Blocks' : name === 'mining' ? 'Mining' : name === 'graphs' ? 'Graphs' : name === 'rbf' ? 'Replaced transactions' : name === 'broadcast' ? 'Broadcast transaction' : name === 'apidocs' ? 'API' : name === 'alerts' ? 'Alerts' : name === 'difficulty' ? 'Difficulty and halving' : name === 'mblock' ? 'Projected block' : name === 'tx' ? 'Transaction' : name === 'address' ? 'Address' : name === 'engine' ? 'Engine' : name === 'ops' ? 'Operator' : 'Miner');
      Views[name].mount(r);
      r.querySelectorAll('.pane > h2 > span, .pane > h2 > em').forEach((e) => { if (!e.children.length && !e.id) { if (!e.dataset.en) e.dataset.en = e.textContent; e.textContent = T(e.dataset.en); } });
      if (typeof Depth !== 'undefined') Depth.attach();
      cascade(r);
    };
    if (!instant && current && document.startViewTransition && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
      try { await document.startViewTransition(swap).finished; } catch (_) { /* transition skipped */ }
    } else swap();
  }

  function go(path, replace) {
    if (path === location.pathname + location.search) return;
    history[replace ? 'replaceState' : 'pushState'](null, '', path);
    show(path);
  }

  document.addEventListener('click', (e) => {
    const a = e.target.closest && e.target.closest('a[href]');
    if (!a || a.target || e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const u = new URL(a.href, location.href);
    if (u.origin !== location.origin || !(u.pathname === '/' || u.pathname === '/pool' || /^\/(miner|engine|ops|blocks$|mining$|graphs$|rbf$|broadcast$|api-docs$|alerts$|difficulty$|block\/|tx\/|address\/|mempool-block\/)/.test(u.pathname))) return;
    e.preventDefault();
    go(u.pathname + u.search);
  });
  addEventListener('popstate', () => show(location.pathname));
  document.addEventListener('DOMContentLoaded', () => {
    setInterval(() => { const c = document.getElementById('clock'); if (c) c.textContent = fmtClock(Math.floor(Date.now() / 1000)); }, 500);
    show(location.pathname, true);
  });
  return { go, reload: () => show(location.pathname, true) };
})();
