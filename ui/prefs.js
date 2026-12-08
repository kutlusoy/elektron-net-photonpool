'use strict';
// Display settings next to the language select: theme, amount unit and time zone. A change redraws the current view.
(() => {
  const T = (s) => window.T(s);
  const field = (id, label, options, current, apply) => {
    const sel = document.createElement('select');
    sel.id = id;
    sel.setAttribute('aria-label', label);
    sel.title = label;
    sel.innerHTML = options.map(([v, n]) => `<option value="${v}"${v === current ? ' selected' : ''}>${n}</option>`).join('');
    sel.addEventListener('change', () => { apply(sel.value); if (window.SPA) SPA.reload(); });
    return sel;
  };
  document.addEventListener('DOMContentLoaded', () => {
    const clock = document.getElementById('clock');
    if (!clock) return;
    const theme = field('theme', T('Theme'), Themes.list().map((i) => [i, i]), document.body.dataset.theme || 'cyan', (v) => Themes.set(v));
    const unit = field('unit', T('Amount unit'), [['elek', 'ELEK'], ['lepton', 'lepton']], Prefs.unit, (v) => Prefs.set('unit', v));
    const time = field('tz', T('Time zone'), [['utc', 'UTC'], ['local', T('local')]], Prefs.time, (v) => Prefs.set('time', v));
    clock.before(theme, unit, time);
    Modules.ready.then((m) => {
      if (!m.fiat) return;
      const o = document.createElement('option');
      o.value = 'fiat';
      o.textContent = m.fiat.currency;
      o.selected = Prefs.unit === 'fiat';
      unit.append(o);
    });
  });
})();
