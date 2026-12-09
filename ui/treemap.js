'use strict';
// Squarified treemap of the transactions of a block: the area is the weight, the color is the fee rate, heavy transactions carry an outline.
window.Treemap = (() => {
  const HEAVY = 8000;

  function layout(items, W, H, cap) {
    const sum = items.reduce((s, i) => s + i.a, 0);
    if (!sum || W <= 0 || H <= 0) return [];
    if (cap > sum) {
      const area = (W * H * sum) / cap;
      let h2 = Math.min(H, Math.sqrt(area)), w2 = area / h2;
      if (w2 > W) { w2 = W; h2 = area / W; }
      W = w2; H = h2;
    }
    const k = (W * H) / sum, rects = [];
    const nodes = items.map((it) => ({ it, A: it.a * k }));
    let x = 0, y = 0, w = W, h = H, row = [], i = 0;
    const worst = (r, side) => {
      const s = r.reduce((a, b) => a + b.A, 0), mx = Math.max(...r.map((n) => n.A)), mn = Math.min(...r.map((n) => n.A));
      return Math.max((side * side * mx) / (s * s), (s * s) / (side * side * mn));
    };
    const place = (r) => {
      const s = r.reduce((a, b) => a + b.A, 0);
      if (w >= h) {
        const cw = s / h;
        let cy = y;
        r.forEach((n) => { const ch = n.A / cw; rects.push({ it: n.it, x, y: cy, w: cw, h: ch }); cy += ch; });
        x += cw; w -= cw;
      } else {
        const rh = s / w;
        let cx = x;
        r.forEach((n) => { const rw = n.A / rh; rects.push({ it: n.it, x: cx, y, w: rw, h: rh }); cx += rw; });
        y += rh; h -= rh;
      }
    };
    while (i < nodes.length) {
      const side = Math.min(w, h), cand = row.concat(nodes[i]);
      if (!row.length || worst(cand, side) <= worst(row, side)) { row = cand; i++; } else { place(row); row = []; }
    }
    if (row.length) place(row);
    return rects;
  }

  const reduced = () => window.matchMedia && matchMedia('(prefers-reduced-motion: reduce)').matches;
  const LIFE = 1400, MOVE = 450, BORN = 900, GONE = 600;
  const ease = (t) => 1 - Math.pow(1 - Math.min(1, Math.max(0, t)), 3);

  function cell(g, r, x, y, w, h, a, glow) {
    const hue = Ex.hueOf(r.it.rate);
    g.save();
    g.globalAlpha = Math.max(0, Math.min(1, a)) * (r.it.dim ? .14 : 1);
    if (glow > 0) { g.shadowColor = `hsl(${hue} 100% 70%)`; g.shadowBlur = 16 * glow; }
    const heavy = r.it.a >= HEAVY;
    g.fillStyle = heavy ? `hsl(44 100% ${50 + 30 * glow}% / .95)` : `hsl(${hue} 100% ${46 + 40 * glow}% / .85)`;
    g.fillRect(x + .5, y + .5, Math.max(0, w - 1), Math.max(0, h - 1));
    g.shadowBlur = 0;
    if (w > 5 && h > 5) {
      g.strokeStyle = heavy ? `hsl(48 100% ${80 + 15 * glow}% / .9)` : `hsl(${hue} 100% ${74 + 20 * glow}% / .75)`;
      g.lineWidth = 1;
      g.strokeRect(x + 1, y + 1, w - 2, h - 2);
    }
    g.restore();
  }

  // One frame at `now`: transactions that stayed glide to their new place, new ones materialize with a glow, gone ones dissolve,
  // and a scan line crosses the block once.
  function frame(canvas, st, now) {
    const g = canvas.getContext('2d'), { W, H } = st;
    g.setTransform(st.dpr, 0, 0, st.dpr, 0, 0);
    g.clearRect(0, 0, W, H);
    for (const gh of st.ghosts) {
      const p = (now - st.t0) / GONE;
      if (p >= 1) continue;
      const k = 1 - p, jx = Math.round(Math.sin(p * 40 + gh.x) * 3 * k);
      cell(g, gh, gh.x + gh.w * (1 - k) / 2 + jx, gh.y + gh.h * (1 - k) / 2, gh.w * k, gh.h * k, k, 0);
    }
    for (const r of st.rects) {
      const delay = r.delay || 0;
      if (r.born) {
        const p = (now - st.t0 - delay) / BORN;
        if (p <= 0) continue;
        const e = ease(p), s = .55 + .45 * e;
        cell(g, r, r.x + r.w * (1 - s) / 2, r.y + r.h * (1 - s) / 2, r.w * s, r.h * s, e, Math.max(0, 1 - p));
      } else if (r.from) {
        const e = ease((now - st.t0) / MOVE);
        cell(g, r, r.from.x + (r.x - r.from.x) * e, r.from.y + (r.y - r.from.y) * e, r.from.w + (r.w - r.from.w) * e, r.from.h + (r.h - r.from.h) * e, 1, 0);
      } else cell(g, r, r.x, r.y, r.w, r.h, 1, 0);
    }
    const sp = (now - st.t0) / (st.scan || LIFE);
    if (st.scan && sp < 1) {
      const x = sp * (W + 40) - 20, c = getComputedStyle(canvas).getPropertyValue('--c1').trim() || '#00e5ff';
      g.save();
      g.globalCompositeOperation = 'lighter';
      const grad = g.createLinearGradient(x - 28, 0, x, 0);
      grad.addColorStop(0, 'transparent'); grad.addColorStop(1, c);
      g.globalAlpha = .55 * (1 - sp);
      g.fillStyle = grad;
      g.fillRect(x - 28, 0, 28, H);
      g.fillStyle = '#fff';
      g.fillRect(x - 1, 0, 1.5, H);
      g.restore();
    }
  }

  // cells: [txid, weight, fee, flags, total out]; opts.dim(cell) fades a cell, opts.key names the filter so a change repaints; returns the rectangles for hit testing
  function draw(canvas, cells, opts = {}) {
    const dpr = window.devicePixelRatio || 1, W = canvas.clientWidth, H = canvas.clientHeight;
    const items = cells.map((c) => ({ id: c[0], a: c[1], fee: c[2], f: c[3], out: c[4], dim: opts.dim ? opts.dim(c) : false, rate: (c[2] * 4) / Math.max(1, c[1]) })).sort((a, b) => b.a - a.a);
    const rects = layout(items, W, H, opts.cap);
    const old = canvas._tm;
    const same = old && old.W === W && old.H === H && old.dpr === dpr;
    const prev = same ? old.final : null;
    const now = performance.now();
    const st = { key: opts.key || '', W, H, dpr, rects, ghosts: [], t0: now, scan: 0, final: new Map(rects.map((r) => [r.it.id, r])), raf: 0 };
    let moving = false;
    if (!reduced() && old) {
      // a resize (new size) or a first drawing only repaints, a refresh with other content animates the difference
      if (prev) {
        for (const r of rects) {
          const o = prev.get(r.it.id);
          if (!o) r.born = true;
          else if (Math.abs(o.x - r.x) + Math.abs(o.y - r.y) + Math.abs(o.w - r.w) + Math.abs(o.h - r.h) > 1) r.from = { x: o.x, y: o.y, w: o.w, h: o.h };
        }
        st.ghosts = [...prev.values()].filter((o) => !st.final.has(o.it.id)).slice(0, 400);
        moving = st.ghosts.length > 0 || rects.some((r) => r.born || r.from);
        st.scan = moving ? LIFE : 0;
      }
    } else if (!reduced() && !old) {
      // first drawing: the cells materialize one after the other, biggest first
      rects.forEach((r, i) => { r.born = true; r.delay = (i / Math.max(1, rects.length)) * 500; });
      moving = true;
      st.scan = LIFE;
    }
    // identical content at the same size: nothing to repaint, a running animation goes on
    if (same && !moving && old.key === st.key && !rects.some((r) => !prev.has(r.it.id))) return old.rects;
    if (old && old.raf) cancelAnimationFrame(old.raf);
    if (!same) {
      canvas.width = Math.max(1, Math.round(W * dpr));
      canvas.height = Math.max(1, Math.round(H * dpr));
    }
    canvas._tm = st;
    if (!moving) { frame(canvas, st, now + LIFE * 2); return rects; }
    const tick = (t) => {
      frame(canvas, st, t);
      if (t - st.t0 < LIFE + 600) st.raf = requestAnimationFrame(tick);
      else { st.raf = 0; frame(canvas, st, st.t0 + LIFE * 3); }
    };
    st.raf = requestAnimationFrame(tick);
    return rects;
  }

  const hit = (rects, x, y) => rects.find((r) => x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h);
  return { draw, hit, HEAVY };
})();
