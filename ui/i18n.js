'use strict';
// Runtime translation of the explorer views: the English text is the key, a language file adds a dictionary, a missing entry falls back to English.
window.I18n = (() => {
  const dicts = {}, names = { en: 'English' };
  let lang = 'en';
  const add = (code, name, map) => { dicts[code] = map; names[code] = name; };
  const t = (s, vars) => {
    const d = dicts[lang];
    const r = (d && Object.prototype.hasOwnProperty.call(d, s) ? d[s] : s);
    return vars ? r.replace(/\{(\w+)\}/g, (m, k) => (vars[k] === undefined ? m : vars[k])) : r;
  };
  const stored = () => { try { return localStorage.getItem('lang'); } catch (_) { return null; } };
  function set(code, redraw) {
    lang = dicts[code] || code === 'en' ? code : 'en';
    try { localStorage.setItem('lang', lang); } catch (_) { /* private mode */ }
    document.documentElement.lang = lang;
    if (redraw && window.SPA) SPA.reload();
  }
  function init() {
    const wanted = stored() || (navigator.language || 'en').slice(0, 2).toLowerCase();
    lang = dicts[wanted] || wanted === 'en' ? wanted : 'en';
    document.documentElement.lang = lang;
    const clock = document.getElementById('clock');
    if (!clock || Object.keys(names).length < 2) return;
    const sel = document.createElement('select');
    sel.id = 'lang';
    sel.setAttribute('aria-label', 'Language');
    sel.innerHTML = Object.entries(names).map(([c, n]) => `<option value="${c}"${c === lang ? ' selected' : ''}>${c.toUpperCase()}</option>`.replace('>', ` title="${n}">`)).join('');
    sel.addEventListener('change', () => set(sel.value, true));
    clock.before(sel);
  }
  document.addEventListener('DOMContentLoaded', init);
  return { add, t, set, get lang() { return lang; } };
})();
window.T = I18n.t;
