/* The virtualized photo grid and its year bar. */
import { index } from './side-index.js';
import { state } from './state.js';
import { $, el, icon, isTouch, plural, thumbUrl } from './util.js';
import { updateSelectionBar } from './views.js';

/* ================================================================ Virtualized grid */
const CHUNK_ROWS = 8;

export class Grid {
  constructor(host, opts = {}) {
    this.opts = opts;
    this.el = el('div', 'grid-view' + (opts.scrubber ? '' : ' no-scrub'));
    this.scroller = el('div', 'scroller');
    this.content = el('div', 'g-content');
    this.content.style.position = 'relative';
    this.scroller.append(this.content);
    this.el.append(this.scroller);
    if (opts.scrubber) { this.scrub = new Scrubber(this); this.el.append(this.scrub.el); }
    host.append(this.el);

    this.sections = [];
    this.months = [];
    this.flat = [];
    this.sel = new Set();
    this.last = -1;
    this.width = 0;
    this.height = 0;

    this.io = new IntersectionObserver((entries) => {
      for (const e of entries) e.isIntersecting ? this.fill(e.target) : this.unfill(e.target);
    }, { root: this.scroller, rootMargin: '900px 0px' });

    let raf = 0;
    new ResizeObserver(() => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(() => {
        const w = this.content.clientWidth;
        const h = this.scroller.clientHeight;
        if (!w) return;
        if (w !== this.width) this.layout(this.anchor());
        else if (h !== this.height) { this.height = h; this.scrub?.build(); }
      });
    }).observe(this.scroller);

    let sraf = 0;
    this.scroller.addEventListener('scroll', () => {
      if (sraf) return;
      sraf = requestAnimationFrame(() => { sraf = 0; this.scrub?.update(true); if (state.grid === this) index.sync(); });
    }, { passive: true });

    this.content.addEventListener('click', (e) => this.onClick(e));
    this.setupLongPress();
  }

  setData(sections, { keepScroll = false } = {}) {
    this.raw = sections;
    this.render(keepScroll);
  }

  // Rebuilds the list with the current filter (all / photos / videos)
  refilter() { if (this.raw) this.render(true); }

  render(keepScroll) {
    // at the very top it stays at the top (so the year title is not lost)
    const anchor = keepScroll && this.width && this.scroller.scrollTop > 8 ? this.anchor() : null;
    const f = state.filter;
    const keep = f === 'video' ? (it) => it[1] : (it) => !it[1];
    const sections = this.raw
      .map((s) => ({ ...s, items: f === 'all' ? s.items : s.items.filter(keep) }))
      .filter((s) => s.items.length);
    // Each section is a day; days are grouped into months (with a title and a circle to
    // select the whole month) and, in the timeline, into years.
    const months = [];
    let prevY = null, prevM = null;
    sections.forEach((s, si) => {
      s.si = si;
      if (this.opts.yearHeaders) { s.yearTitle = s.year !== prevY ? String(s.year) : null; prevY = s.year; }
      if (s.monthKey == null) { s.mon = null; prevM = null; return; }
      if (s.monthKey !== prevM) months.push({ title: s.monthTitle, year: s.year, month: s.month, secs: [] });
      s.mon = months[months.length - 1];
      s.mon.secs.push(s);
      prevM = s.monthKey;
    });
    this.months = months;
    this.sections = sections;
    this.flat = [];
    this.index = new Map();
    for (const s of sections) {
      s.start = this.flat.length;
      for (const it of s.items) { this.index.set(it[0], this.flat.length); this.flat.push(it); }
    }
    for (const id of this.sel) if (!this.index.has(id)) this.sel.delete(id);
    if (!keepScroll) this.scroller.scrollTop = 0;
    this.width = 0;
    if (this.content.clientWidth) this.layout(anchor);
    this.emitSel();
  }

  layout(anchor) {
    const w = this.content.clientWidth;
    if (!w) return;
    this.width = w;
    this.height = this.scroller.clientHeight;
    const mobile = w < 700;
    const gap = mobile ? 2 : 4;
    const target = mobile ? 112 : 188;
    const cols = Math.max(3, Math.round((w + gap) / (target + gap)));
    const cell = (w - gap * (cols - 1)) / cols;
    Object.assign(this, { cols, gap, cell, rowH: cell + gap, headH: mobile ? 40 : 44 });

    this.io.disconnect();
    this.content.textContent = '';
    const frag = document.createDocumentFragment();
    if (this.opts.note) frag.append(this.opts.note);
    if (!this.sections.length) {
      if (this.opts.empty && (!this.raw || !this.raw.length)) frag.append(this.opts.empty);
      else if (this.raw && this.raw.length) frag.append(el('div', 'g-empty', state.filter === 'video' ? 'Aquí no hay vídeos' : 'Aquí no hay fotos'));
    }

    this.sections.forEach((s, si) => {
      s.yearEl = s.yearTitle ? el('div', 'g-year', s.yearTitle) : null;
      if (s.yearEl) frag.append(s.yearEl);
      s.monthEl = null;
      if (s.mon && s.mon.secs[0] === s) {
        const mh = el('div', 'g-month');
        const mc = el('button', 'sec-check month-check');
        mc.title = 'Seleccionar el mes entero';
        mc.append(icon('check'));
        mc.dataset.s = si;
        const n = s.mon.secs.reduce((a, x) => a + x.items.length, 0);
        mh.append(mc, el('h2', '', s.mon.title), el('span', 'muted', plural(n, 'elemento', 'elementos')));
        s.mon.check = mc;
        s.monthEl = mh;
        frag.append(mh);
      }
      const sec = el('div', 'g-sec');
      sec.style.paddingBottom = s.mon ? (mobile ? '6px' : '12px') : (mobile ? '10px' : '18px');
      s.hh = s.noHead ? 0 : this.headH;
      s.check = null;
      if (!s.noHead) {
        const head = el('div', 'g-head' + (s.mon ? ' day' : ''));
        const chk = el('button', 'sec-check');
        chk.title = s.mon ? 'Seleccionar el día' : 'Seleccionar todo';
        chk.append(icon('check'));
        chk.dataset.s = si;
        head.append(chk, el('h2', '', s.title));
        if (!s.mon) head.append(el('span', 'muted', s.sub || plural(s.items.length, 'elemento', 'elementos')));
        sec.append(head);
        s.check = chk;
      }
      const per = cols * CHUNK_ROWS;
      for (let a = 0; a < s.items.length; a += per) {
        const b = Math.min(a + per, s.items.length);
        const rows = Math.ceil((b - a) / cols);
        const ch = el('div', 'g-chunk');
        ch.style.height = rows * cell + (rows - 1) * gap + 'px';
        ch.style.marginBottom = gap + 'px';
        ch.style.gridTemplateColumns = `repeat(${cols}, ${cell}px)`;
        ch.style.gridAutoRows = cell + 'px';
        ch.style.gap = gap + 'px';
        ch._s = s; ch._a = a; ch._b = b;
        sec.append(ch);
      }
      s.el = sec;
      frag.append(sec);
    });
    this.content.append(frag);
    // top: where the day starts; at: where its titles (year / month) start, to tell what is on screen
    for (const s of this.sections) { s.top = s.el.offsetTop; s.at = (s.yearEl || s.monthEl || s.el).offsetTop; }
    this.content.querySelectorAll('.g-chunk').forEach((c) => this.io.observe(c));
    this.updateChecks();

    if (anchor) {
      let idx = this.index.get(anchor.id);
      if (idx == null) {
        // the item is gone (deleted or filtered out): go to the same date
        idx = this.flat.findIndex((it) => it[2] <= anchor.taken);
        if (idx < 0) idx = this.flat.length - 1;
        anchor.delta = 0;
      }
      if (idx >= 0) this.scroller.scrollTop = this.posOf(idx) + anchor.delta;
    }
    this.scrub?.build();
  }

  /** Scrolls to the start of a section (including its year title, if it has one). */
  scrollToSection(s) {
    this.scroller.scrollTop = (s.yearEl || s.monthEl || s.el).offsetTop;
    this.scrub?.update(true);
  }

  secAt(y) {
    const S = this.sections;
    let lo = 0, hi = S.length - 1, r = 0;
    while (lo <= hi) { const m = (lo + hi) >> 1; if (S[m].at <= y) { r = m; lo = m + 1; } else hi = m - 1; }
    return S[r];
  }
  posOf(i) {
    const s = this.sections.find((x) => i >= x.start && i < x.start + x.items.length);
    if (!s) return 0;
    return s.top + s.hh + Math.floor((i - s.start) / this.cols) * this.rowH;
  }
  indexAt(y) {
    const s = this.secAt(y);
    if (!s) return -1;
    const r = Math.max(0, Math.floor((y - s.top - s.hh) / this.rowH));
    return s.start + Math.min(s.items.length - 1, r * this.cols);
  }
  anchor() {
    if (!this.width || !this.flat.length) return null;
    const y = this.scroller.scrollTop;
    const idx = this.indexAt(y);
    if (idx < 0) return null;
    return { id: this.flat[idx][0], idx, taken: this.flat[idx][2], delta: y - this.posOf(idx) };
  }

  fill(ch) {
    if (ch._filled) return;
    ch._filled = true;
    const s = ch._s;
    const frag = document.createDocumentFragment();
    for (let k = ch._a; k < ch._b; k++) {
      const it = s.items[k];
      const c = el('div', 'cell');
      const gi = s.start + k;
      c.dataset.i = gi;
      if (this.sel.has(it[0])) c.classList.add('sel');
      const img = new Image();
      img.decoding = 'async';
      img.draggable = false;
      img.alt = '';
      img.onload = () => img.classList.add('ok');
      img.onerror = () => { if (img.getAttribute('src')) c.classList.add('err'); };
      img.src = thumbUrl(it[0]);
      c.append(img);
      if (it[1]) { c.classList.add('video'); const b = el('span', 'badge'); b.append(icon('play')); c.append(b); }
      const chk = el('button', 'check');
      chk.tabIndex = -1;
      chk.append(icon('check'));
      c.append(chk);
      frag.append(c);
    }
    ch.append(frag);
  }
  unfill(ch) {
    if (!ch._filled) return;
    ch._filled = false;
    ch.querySelectorAll('img').forEach((i) => { i.onerror = null; i.removeAttribute('src'); });
    ch.textContent = '';
  }

  cellEl(i) { return this.content.querySelector(`.cell[data-i="${i}"]`); }

  onClick(e) {
    const mc = e.target.closest('.month-check');
    if (mc) { this.toggleMonth(+mc.dataset.s); return; }
    const sc = e.target.closest('.sec-check');
    if (sc) { this.toggleSection(+sc.dataset.s); return; }
    const c = e.target.closest('.cell');
    if (!c) return;
    if (this.suppressClick) { this.suppressClick = false; return; }
    const i = +c.dataset.i;
    const selecting = e.target.closest('.check') || this.sel.size || e.ctrlKey || e.metaKey;
    if (selecting) {
      if (e.shiftKey && this.last >= 0) this.selectRange(this.last, i, true);
      else this.toggle(i);
      this.last = i;
      return;
    }
    this.last = i;
    this.opts.onOpen?.(this, i);
  }

  setupLongPress() {
    let t = 0, sx = 0, sy = 0;
    this.content.addEventListener('pointerdown', (e) => {
      if (e.pointerType === 'mouse') return;
      const c = e.target.closest('.cell');
      if (!c) return;
      sx = e.clientX; sy = e.clientY;
      clearTimeout(t);
      t = setTimeout(() => {
        const i = +c.dataset.i;
        this.toggle(i);
        this.last = i;
        this.suppressClick = true;
        navigator.vibrate?.(15);
      }, 450);
    });
    const cancel = () => clearTimeout(t);
    this.content.addEventListener('pointermove', (e) => { if (Math.hypot(e.clientX - sx, e.clientY - sy) > 10) cancel(); });
    this.content.addEventListener('pointerup', cancel);
    this.content.addEventListener('pointercancel', cancel);
    this.content.addEventListener('contextmenu', (e) => { if (isTouch && e.target.closest('.cell')) e.preventDefault(); });
  }

  secOf(i) { return this.sections.findIndex((x) => i >= x.start && i < x.start + x.items.length); }

  setSel(i, on) {
    const id = this.flat[i][0];
    if (on) this.sel.add(id); else this.sel.delete(id);
    this.cellEl(i)?.classList.toggle('sel', on);
  }
  toggle(i) {
    this.setSel(i, !this.sel.has(this.flat[i][0]));
    this.updateSecCheck(this.secOf(i));
    this.emitSel();
  }
  selectRange(a, b, on) {
    const [lo, hi] = a < b ? [a, b] : [b, a];
    for (let i = lo; i <= hi; i++) this.setSel(i, on);
    for (let s = this.secOf(lo); s <= this.secOf(hi); s++) this.updateSecCheck(s);
    this.emitSel();
  }
  toggleSection(si) {
    const s = this.sections[si];
    const all = this.allSel(s);
    for (let k = 0; k < s.items.length; k++) this.setSel(s.start + k, !all);
    this.updateSecCheck(si);
    this.emitSel();
  }
  toggleMonth(si) {
    const m = this.sections[si]?.mon;
    if (!m) return;
    const all = m.secs.every((s) => this.allSel(s));
    for (const s of m.secs) for (let k = 0; k < s.items.length; k++) this.setSel(s.start + k, !all);
    for (const s of m.secs) this.updateSecCheck(s.si, false);
    this.updateMonthCheck(m);
    this.emitSel();
  }
  allSel(s) { return this.sel.size > 0 && s.items.every((it) => this.sel.has(it[0])); }
  updateMonthCheck(m) { m?.check?.classList.toggle('on', m.secs.every((s) => this.allSel(s))); }
  updateSecCheck(si, month = true) {
    const s = this.sections[si];
    if (!s) return;
    s.check?.classList.toggle('on', this.allSel(s));
    if (month) this.updateMonthCheck(s.mon);
  }
  updateChecks() {
    for (const s of this.sections) s.check?.classList.toggle('on', this.allSel(s));
    for (const m of this.months) this.updateMonthCheck(m);
  }
  clearSel() {
    if (!this.sel.size) return;
    this.sel.clear();
    this.content.querySelectorAll('.cell.sel').forEach((c) => c.classList.remove('sel'));
    this.updateChecks();
    this.emitSel();
  }
  emitSel() { if (state.grid === this) updateSelectionBar(); }
}

/* ================================================================ Year bar */
class Scrubber {
  constructor(grid) {
    this.g = grid;
    this.el = el('div', 'scrub');
    this.marks = el('div');
    this.pos = el('div', 'pos');
    this.hover = el('div', 'hover');
    this.tip = el('div', 'tip');
    this.handle = el('div', 'handle', '⇅');
    this.el.append(this.marks, this.pos, this.hover, this.tip, this.handle);
    let drag = false;
    const y = (e) => e.clientY - this.el.getBoundingClientRect().top;
    this.el.addEventListener('pointerdown', (e) => {
      drag = true;
      this.el.setPointerCapture(e.pointerId);
      this.el.classList.add('drag');
      this.seek(y(e));
      e.preventDefault();
    });
    this.el.addEventListener('pointermove', (e) => { drag ? this.seek(y(e)) : this.hoverAt(y(e)); });
    const end = () => { drag = false; this.el.classList.remove('drag'); this.update(true); };
    this.el.addEventListener('pointerup', end);
    this.el.addEventListener('pointercancel', end);
  }
  get max() { return Math.max(1, this.g.scroller.scrollHeight - this.g.scroller.clientHeight); }
  get H() { return this.el.clientHeight; }
  toY(scroll) { const pad = 10; return pad + (scroll / this.max) * (this.H - pad * 2); }
  toScroll(y) { const pad = 10; return Math.min(1, Math.max(0, (y - pad) / (this.H - pad * 2))) * this.max; }
  build() {
    this.marks.textContent = '';
    const S = this.g.sections;
    const sc = this.g.scroller;
    this.el.hidden = S.length < 2 || sc.scrollHeight < sc.clientHeight * 2;
    if (this.el.hidden) return;
    let lastLabel = -99, lastDot = -99, prevYear = null;
    for (const s of S) {
      const y = this.toY(Math.min(s.at, this.max));
      if (s.year !== prevYear) {
        prevYear = s.year;
        if (s.year != null && y - lastLabel >= 18) {
          const l = el('div', 'yr', String(s.year));
          l.style.top = y + 'px';
          this.marks.append(l);
          lastLabel = y; lastDot = y;
          continue;
        }
      }
      if (y - lastDot >= 7 && y - lastLabel >= 9) {
        const d = el('div', 'dot');
        d.style.top = y + 'px';
        this.marks.append(d);
        lastDot = y;
      }
    }
    this.update(false);
  }
  label(scroll) { const s = this.g.secAt(scroll + 1); return s ? s.label || s.title : ''; }
  update(fromScroll) {
    const st = this.g.scroller.scrollTop;
    const y = this.toY(st);
    this.pos.style.top = y + 'px';
    this.handle.style.top = Math.min(Math.max(y, 22), this.H - 22) + 'px';
    if (this.el.classList.contains('drag')) return;
    if (fromScroll && isTouch) {
      this.el.classList.add('show');
      this.tip.textContent = this.label(st);
      this.tip.style.top = this.handle.style.top;
      clearTimeout(this.t);
      this.t = setTimeout(() => this.el.classList.remove('show'), 1400);
    }
  }
  hoverAt(y) {
    this.hover.style.top = y + 'px';
    this.tip.style.top = y + 'px';
    this.tip.textContent = this.label(this.toScroll(y));
  }
  seek(y) {
    const s = this.toScroll(y);
    this.g.scroller.scrollTop = s;
    this.tip.textContent = this.label(s);
    this.tip.style.top = (isTouch ? Math.min(Math.max(y, 22), this.H - 22) : y) + 'px';
    this.hover.style.top = y + 'px';
    this.update(false);
  }
}
