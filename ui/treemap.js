'use strict';
// Squarified treemap of the transactions of a block: the area is the weight, the color is the fee rate, heavy transactions carry an outline.
window.Treemap = (() => {
  const HEAVY = 8000;

  function layout(items, W, H) {
    const total = items.reduce((s, i) => s + i.a, 0);
    if (!total || W <= 0 || H <= 0) return [];
    const k = (W * H) / total, rects = [];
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

  // cells: [txid, weight, fee]; returns the rectangles for hit testing
  function draw(canvas, cells) {
    const dpr = window.devicePixelRatio || 1, W = canvas.clientWidth, H = canvas.clientHeight;
    canvas.width = Math.max(1, Math.round(W * dpr));
    canvas.height = Math.max(1, Math.round(H * dpr));
    const g = canvas.getContext('2d');
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, W, H);
    const items = cells.map((c) => ({ id: c[0], a: c[1], fee: c[2], rate: (c[2] * 4) / Math.max(1, c[1]) })).sort((a, b) => b.a - a.a);
    const rects = layout(items, W, H);
    for (const r of rects) {
      const hue = Ex.hueOf(r.it.rate);
      g.fillStyle = `hsl(${hue} 100% 46% / .85)`;
      g.fillRect(r.x + .5, r.y + .5, Math.max(0, r.w - 1), Math.max(0, r.h - 1));
      if (r.w > 5 && r.h > 5) {
        g.strokeStyle = `hsl(${hue} 100% 74% / .75)`;
        g.lineWidth = 1;
        g.strokeRect(r.x + 1, r.y + 1, r.w - 2, r.h - 2);
      }
      if (r.it.a >= HEAVY && r.w > 4 && r.h > 4) {
        g.strokeStyle = '#ffc94d';
        g.lineWidth = 1.5;
        g.strokeRect(r.x + 1.5, r.y + 1.5, Math.max(0, r.w - 3), Math.max(0, r.h - 3));
      }
    }
    return rects;
  }

  const hit = (rects, x, y) => rects.find((r) => x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h);
  return { draw, hit, HEAVY };
})();
