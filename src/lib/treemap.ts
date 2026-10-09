export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/**
 * Squarified treemap layout (Bruls, Huizing & van Wijk). `items` must be sorted by
 * value, largest first. Returns one rect per item with a positive value.
 */
export function squarify<T>(items: T[], value: (t: T) => number, bounds: Rect): (Rect & { item: T })[] {
  const total = items.reduce((s, t) => s + value(t), 0);
  const out: (Rect & { item: T })[] = [];
  if (total <= 0 || bounds.w <= 0 || bounds.h <= 0) return out;

  const scale = (bounds.w * bounds.h) / total;
  const queue = items.filter((t) => value(t) > 0).map((item) => ({ item, area: value(item) * scale }));
  let { x, y, w, h } = bounds;

  const worst = (row: { area: number }[], side: number) => {
    const sum = row.reduce((s, r) => s + r.area, 0);
    const max = Math.max(...row.map((r) => r.area));
    const min = Math.min(...row.map((r) => r.area));
    return Math.max((side * side * max) / (sum * sum), (sum * sum) / (side * side * min));
  };

  let i = 0;
  while (i < queue.length) {
    const side = Math.min(w, h);
    const row = [queue[i++]];
    while (i < queue.length && worst([...row, queue[i]], side) <= worst(row, side)) {
      row.push(queue[i++]);
    }
    const sum = row.reduce((s, r) => s + r.area, 0);
    if (w >= h) {
      // Lay the row out as a column on the left.
      const colW = sum / h;
      let cy = y;
      for (const r of row) {
        const rh = r.area / colW;
        out.push({ item: r.item, x, y: cy, w: colW, h: rh });
        cy += rh;
      }
      x += colW;
      w -= colW;
    } else {
      // Lay the row out across the top.
      const rowH = sum / w;
      let cx = x;
      for (const r of row) {
        const rw = r.area / rowH;
        out.push({ item: r.item, x: cx, y, w: rw, h: rowH });
        cx += rw;
      }
      y += rowH;
      h -= rowH;
    }
  }
  return out;
}

/** Relative luminance of a #rrggbb color, for choosing label ink on a fill. */
export function luminance(hex: string): number {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex.trim());
  if (!m) return 0.5;
  const n = parseInt(m[1], 16);
  const ch = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * ch[0] + 0.7152 * ch[1] + 0.0722 * ch[2];
}
