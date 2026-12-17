/* Splitting items into the sections the grid shows (days, months, deletion dates). */
import { $, MONTHS, cap, fmtDay } from './util.js';

/* ================================================================ Sections */
const fmtDayHead = new Intl.DateTimeFormat('es-ES', { weekday: 'short', day: 'numeric', month: 'short' });

/** Splits a month's items (already sorted) into one group per day, like Google Photos. */
function daySections(items, base) {
  const out = [];
  let cur = null;
  for (const it of items) {
    const d = new Date(it[2]);
    const k = d.getFullYear() * 10000 + d.getMonth() * 100 + d.getDate();
    if (!cur || cur.dk !== k) {
      cur = { ...base, dk: k, key: `${base.monthKey}-${k}`, title: cap(fmtDayHead.format(d)), items: [] };
      out.push(cur);
    }
    cur.items.push(it);
  }
  return out;
}

export function timelineSections(lib) {
  const out = [];
  for (const g of lib.timeline) {
    const monthTitle = g.month ? MONTHS[g.month - 1] : 'Sin fecha';
    const base = { year: g.year, month: g.month, monthKey: g.key, monthTitle, label: `${monthTitle} ${g.year}` };
    // undated items are not split into days: their dates are not reliable
    if (!g.month) out.push({ ...base, key: g.key, title: '', noHead: true, items: g.items });
    else out.push(...daySections(g.items, base));
  }
  return out;
}

export function categorySections(items) {
  const out = [];
  let i = 0;
  while (i < items.length) {
    const d = new Date(items[i][2]);
    const y = d.getFullYear(), m = d.getMonth();
    let j = i;
    while (j < items.length) { const e = new Date(items[j][2]); if (e.getFullYear() !== y || e.getMonth() !== m) break; j++; }
    const title = `${MONTHS[m]} ${y}`;
    out.push(...daySections(items.slice(i, j), { year: y, month: m + 1, monthKey: `${y}-${m + 1}`, monthTitle: title, label: title }));
    i = j;
  }
  return out;
}

export function trashSections(items) {
  const groups = [];
  let cur = null;
  for (const it of items) {
    const day = new Date(it[3]).toDateString();
    if (!cur || cur.k !== day) {
      cur = { k: day, key: day, year: null, title: 'Movido el ' + fmtDay.format(new Date(it[3])), items: [] };
      cur.label = cur.title;
      groups.push(cur);
    }
    cur.items.push(it);
  }
  return groups;
}
