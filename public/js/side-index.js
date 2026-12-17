/* The side index of years and months. */
import { state } from './state.js';
import { $, MONTHS, el, icon, nf } from './util.js';

/* ================================================================ Side index (years and months) */
// On the PC it stays open beside the photos; on phones it slides over them and closes after a pick.
export const index = {
  open: false,
  expanded: new Set(),
  docked() { return innerWidth > 900; },
  available(g = state.grid) { return !!g && !g.opts.trash && g.months && g.months.length > 1; },
  toggle() { this.open ? this.close() : this.show(); },
  show() {
    const g = state.grid;
    if (!this.available(g)) return;
    this.open = true;
    const cur = g.secAt(g.scroller.scrollTop + 1);
    if (cur?.year != null) this.expanded.add(cur.year);
    if (this.docked()) localStorage.setItem('galeria.index', '1');
    else history.pushState({ index: true }, '');
    this.refresh();
  },
  close(fromHistory = false) {
    if (!this.open) return;
    this.open = false;
    if (this.docked()) localStorage.setItem('galeria.index', '0');
    else if (!fromHistory && history.state?.index) history.back();
    this.apply();
  },
  /** Shows or hides the panel for the current view (and rebuilds it if it is open). */
  refresh() {
    $('#btn-index').hidden = !this.available();
    this.apply();
    if (this.open && this.available()) this.render();
  },
  apply() {
    const on = this.open && this.available();
    $('#index').hidden = !on;
    $('#index-scrim').hidden = !on || this.docked();
    document.body.classList.toggle('index-open', on && this.docked());
    $('#btn-index').classList.toggle('on', on);
  },
  render() {
    const g = state.grid;
    const list = $('#index-list');
    list.textContent = '';
    this.g = g;
    this.cur = null;
    // the first time, expand the year on screen
    if (!this.expanded.size) { const y = g.secAt(g.scroller.scrollTop + 1)?.year; if (y != null) this.expanded.add(y); }
    const years = new Map();
    for (const m of g.months) {
      if (!years.has(m.year)) years.set(m.year, []);
      years.get(m.year).push(m);
    }
    for (const [year, months] of years) {
      const box = el('div', 'ix-y' + (this.expanded.has(year) ? ' open' : ''));
      const total = months.reduce((n, m) => n + m.secs.reduce((a, s) => a + s.items.length, 0), 0);
      const yb = el('button', 'ix-yb');
      yb.append(icon('next'), el('span', '', String(year)), el('em', '', nf.format(total)));
      yb.onclick = () => {
        const o = !box.classList.contains('open');
        box.classList.toggle('open', o);
        o ? this.expanded.add(year) : this.expanded.delete(year);
      };
      const ms = el('div', 'ix-ms');
      for (const m of months) {
        const b = el('button', 'ix-m');
        const n = m.secs.reduce((a, s) => a + s.items.length, 0);
        b.append(el('span', '', m.month ? MONTHS[m.month - 1] : 'Sin fecha'), el('em', '', nf.format(n)));
        b.onclick = () => {
          g.scrollToSection(m.secs[0]);
          if (!this.docked()) this.close();
          else this.sync();
        };
        m.ixBtn = b;
        m.ixBox = box;
        ms.append(b);
      }
      box.append(yb, ms);
      list.append(box);
    }
    this.sync(true);
  },
  /** Highlights the month on screen. */
  sync(center = false) {
    if (!this.open || $('#index').hidden || this.g !== state.grid) return;
    const g = state.grid;
    const m = g.secAt(g.scroller.scrollTop + 1)?.mon;
    if (!m || m === this.cur) return;
    if (this.cur) { this.cur.ixBtn?.classList.remove('cur'); this.cur.ixBox?.classList.remove('cur'); }
    this.cur = m;
    m.ixBtn?.classList.add('cur');
    m.ixBox?.classList.add('cur');
    const target = m.ixBox?.classList.contains('open') ? m.ixBtn : m.ixBox;
    target?.scrollIntoView({ block: center ? 'center' : 'nearest' });
  },
};
