'use strict';
/* Galería de Fotos: timeline, categories, viewer and trash. */

const $ = (s, el = document) => el.querySelector(s);
// visible month names
const MONTHS = ['Enero', 'Febrero', 'Marzo', 'Abril', 'Mayo', 'Junio', 'Julio', 'Agosto',
  'Septiembre', 'Octubre', 'Noviembre', 'Diciembre'];
const nf = new Intl.NumberFormat('es-ES');
const fmtLong = new Intl.DateTimeFormat('es-ES', { weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' });
const fmtTime = new Intl.DateTimeFormat('es-ES', { hour: '2-digit', minute: '2-digit' });
const fmtDay = new Intl.DateTimeFormat('es-ES', { day: 'numeric', month: 'long', year: 'numeric' });
const cap = (s) => s.charAt(0).toUpperCase() + s.slice(1);
const plural = (n, one, many) => `${nf.format(n)} ${n === 1 ? one : many}`;
const fmtSize = (b) => b > 1e9 ? (b / 1e9).toFixed(2) + ' GB' : b > 1e6 ? (b / 1e6).toFixed(1) + ' MB' : Math.round(b / 1e3) + ' KB';

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text != null) e.textContent = text;
  return e;
}
function icon(name) {
  const s = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  const u = document.createElementNS('http://www.w3.org/2000/svg', 'use');
  u.setAttribute('href', '#i-' + name);
  s.append(u);
  return s;
}

const api = {
  async get(url) {
    const r = await fetch(url, { cache: 'no-store' });
    if (!r.ok) throw new Error(r.status === 401 ? 'Sin acceso' : 'Error ' + r.status);
    return r.json();
  },
  async post(url, body) {
    const r = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body || {}) });
    if (!r.ok) {
      const j = await r.json().catch(() => null);
      throw new Error(j?.error || 'Error ' + r.status);
    }
    return r.json();
  },
};

const state = { lib: null, local: false, view: 'photos', grids: {}, grid: null, catId: null, filter: 'all', hiddenOpen: false };
// the version changes when the kind of thumbnail changes, so cached old ones are not used
const thumbUrl = (id) => '/thumb/' + id + '?v=2';
const isTouch = matchMedia('(pointer: coarse)').matches;

/* ================================================================ Virtualized grid */
const CHUNK_ROWS = 8;

class Grid {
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

function timelineSections(lib) {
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

function categorySections(items) {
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

function trashSections(items) {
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

/* ================================================================ Views */
function openViewer(grid, i) { viewer.open(grid, i); }

function ensureGrids() {
  if (state.grids.photos) return;
  state.grids.photos = new Grid($('#view-photos'), { scrubber: true, yearHeaders: true, onOpen: openViewer });
  state.grids.category = new Grid($('#view-category'), { scrubber: true, onOpen: openViewer });
  const note = el('div', 'g-note');
  note.append(icon('info'));
  const txt = el('div');
  txt.innerHTML = 'Lo que borras viene aquí y <b>sigue en el disco</b>. Selecciona fotos y pulsa <b>Restaurar</b> para devolverlas a su carpeta.';
  note.append(txt);
  const empty = el('div', 'g-empty');
  empty.append(icon('trash'), el('p', '', 'La papelera está vacía'));
  state.grids.trash = new Grid($('#view-trash'), { scrubber: false, onOpen: openViewer, note, empty, trash: true });
}

async function loadLibrary() {
  const lib = await api.get('/api/library');
  state.local = lib.local;
  document.body.classList.toggle('is-local', lib.local);
  // First run (or the folder is gone): screen to choose the folder
  document.body.classList.toggle('setup', !!lib.setup);
  $('#welcome').hidden = !lib.setup;
  if (lib.setup) {
    state.lib = null;
    $('#loading').hidden = true;
    const miss = $('#welcome-missing');
    miss.hidden = !lib.missing;
    miss.textContent = lib.missing ? `No se encuentra la carpeta ${lib.missing}. ¿Está conectado el disco?` : '';
    return false;
  }
  state.lib = lib;
  $('#lib-root').textContent = lib.root || '';
  $('#lib-root').title = lib.root || '';
  ensureGrids();
  state.grids.photos.setData(timelineSections(lib), { keepScroll: true });
  renderCategories(lib);
  $('#trash-count').textContent = lib.trashCount ? nf.format(lib.trashCount) : '';
  const vids = lib.timeline.reduce((n, g) => n + g.items.filter((i) => i[1]).length, 0);
  const inTl = lib.timeline.reduce((n, g) => n + g.items.length, 0);
  $('#lib-stats').textContent = `${plural(lib.total, 'elemento', 'elementos')} en total · ${nf.format(inTl)} en la cronología (${plural(vids, 'vídeo', 'vídeos')})`;
  $('#loading').hidden = true;
  updateTitle();
  return true;
}

/** Choose the library folder (opens the Windows folder picker on the PC). */
async function chooseFolder() {
  try {
    const r = await api.post('/api/setup/folder', {});
    if (r.cancelled) return;
    state.catId = null;
    state.cat = null;
    Object.values(state.grids).forEach((g) => g.clearSel());
    if (await loadLibrary()) {
      location.hash = '#/fotos';
      route();
      toast(`Carpeta elegida: ${plural(r.total, 'foto o vídeo', 'fotos y vídeos')}`);
    }
  } catch (e) { toast('No se ha podido abrir la carpeta: ' + e.message); }
}

function renderCategories(lib) {
  const root = $('#cat-list');
  root.textContent = '';
  const visible = lib.categories.filter((c) => !c.hidden);
  const hidden = lib.categories.filter((c) => c.hidden);
  const groups = [
    ['Colecciones', visible.filter((c) => c.kind === 'collection'), 'big'],
    ['Eventos y viajes', visible.filter((c) => c.kind === 'event'), ''],
  ];
  for (const [title, list, cls] of groups) {
    if (!list.length) continue;
    root.append(el('h3', '', title));
    root.append(catGrid(list, cls));
  }
  if (hidden.length) {
    // Collapsed by default: not even the covers load until it is opened
    const box = el('div', 'cat-hidden' + (state.hiddenOpen ? ' open' : ''));
    const btn = el('button', 'cat-toggle');
    btn.append(icon('next'), el('span', '', 'Ocultas'), el('em', '', String(hidden.length)));
    const body = el('div', 'cat-hidden-body');
    const fill = () => { body.textContent = ''; if (state.hiddenOpen) body.append(catGrid(hidden, '')); };
    btn.onclick = () => { state.hiddenOpen = !state.hiddenOpen; box.classList.toggle('open', state.hiddenOpen); fill(); };
    fill();
    box.append(btn, body);
    root.append(box);
  }
}

function catGrid(list, cls) {
  const grid = el('div', 'cat-grid ' + cls);
  for (const c of list) {
    const a = el('a', 'cat');
    a.href = '#/categoria/' + c.id;
    const cover = el('div', 'cover');
    const img = new Image();
    img.loading = 'lazy';
    img.alt = '';
    img.src = thumbUrl(c.cover);
    cover.append(img);
    const name = el('div', 'cname', c.name);
    if (c.note) name.append(el('span', 'cdate', c.note));
    a.append(cover, name, el('div', 'cmeta', plural(c.count, 'elemento', 'elementos')));
    grid.append(a);
  }
  return grid;
}

async function loadCategory(id, keepScroll = false) {
  const c = await api.get('/api/category/' + id);
  state.cat = c;
  state.grids.category.setData(categorySections(c.items), { keepScroll });
  updateTitle();
}

async function loadTrash(keepScroll = false) {
  const t = await api.get('/api/trash');
  state.trashFolder = t.folder;
  state.grids.trash.setData(trashSections(t.items), { keepScroll });
  $('#trash-count').textContent = t.items.length ? nf.format(t.items.length) : '';
  state.trashCount = t.items.length;
  updateTitle();
}

function updateTitle() {
  const v = state.view;
  let title = 'Fotos y vídeos', sub = '';
  const shown = (g) => { const n = g ? g.flat.length : 0; return state.filter === 'video' ? plural(n, 'vídeo', 'vídeos') : state.filter === 'image' ? plural(n, 'foto', 'fotos') : plural(n, 'elemento', 'elementos'); };
  if (v === 'photos' && state.lib) sub = shown(state.grids.photos);
  if (v === 'categories') { title = 'Categorías'; sub = state.lib ? plural(state.lib.categories.length, 'categoría', 'categorías') : ''; }
  if (v === 'category' && state.cat) { title = state.cat.name; sub = [state.cat.note, shown(state.grids.category)].filter(Boolean).join(' · '); }
  if (v === 'trash') { title = 'Papelera'; sub = state.trashCount ? shown(state.grids.trash) : ''; }
  $('#view-title').textContent = title;
  $('#view-sub').textContent = sub;
  $('#btn-back').hidden = v !== 'category';
  $('#btn-open-trash').hidden = v !== 'trash';
  $('#filter').hidden = v === 'categories';
  index.refresh();
  document.title = v === 'photos' ? 'Galería de Fotos' : `${title} · Galería de Fotos`;
}

function showView(name) {
  if (state.grid) state.grid.clearSel();
  state.view = name;
  document.querySelectorAll('.view').forEach((v) => v.classList.toggle('active', v.id === 'view-' + name));
  const nav = name === 'category' ? 'categories' : name;
  document.querySelectorAll('[data-nav]').forEach((a) => a.classList.toggle('active', a.dataset.nav === nav));
  document.body.className = document.body.className.replace(/\bview-\S+/g, '').trim() + ' view-' + name;
  state.grid = state.grids[name] || null;
  updateTitle();
  updateSelectionBar();
}

/** The URL hash stays in Spanish because it is visible: #/fotos, #/categorias, #/categoria/<id>, #/papelera. */
async function route() {
  const parts = (location.hash || '#/fotos').slice(2).split('/');
  try {
    if (parts[0] === 'categoria' && parts[1]) {
      if (state.catId !== parts[1]) { state.cat = null; state.grids.category.setData([]); }
      showView('category');
      if (state.catId !== parts[1]) { state.catId = parts[1]; await loadCategory(parts[1]); }
    } else if (parts[0] === 'categorias') showView('categories');
    else if (parts[0] === 'papelera') { showView('trash'); await loadTrash(); }
    else showView('photos');
  } catch (e) { toast('No se ha podido cargar: ' + e.message); }
}

/* ================================================================ Selection and trash */
function updateSelectionBar() {
  const n = state.grid ? state.grid.sel.size : 0;
  document.body.classList.toggle('selecting', n > 0);
  $('#sel-count').textContent = plural(n, 'seleccionado', 'seleccionados');
}

async function refreshAll() {
  await loadLibrary();
  if (state.catId && state.view === 'category') await loadCategory(state.catId, true).catch(() => { location.hash = '#/categorias'; });
  else state.catId = null;
  if (state.view === 'trash') await loadTrash(true);
  else {
    const t = await api.get('/api/trash').catch(() => null);
    if (t) { state.trashCount = t.items.length; $('#trash-count').textContent = t.items.length ? nf.format(t.items.length) : ''; }
  }
}

async function trashIds(ids) {
  if (!ids.length) return;
  try {
    const r = await api.post('/api/trash', { ids });
    if (r.errors.length) toast(`No se pudieron mover ${r.errors.length}: ${r.errors[0].error}`);
    else toast(`${plural(r.moved.length, 'elemento movido', 'elementos movidos')} a la papelera`, 'Deshacer', () => restoreIds(r.trashIds, true));
    state.grid?.clearSel();
    await refreshAll();
    return r;
  } catch (e) { toast('Error al mover a la papelera: ' + e.message); }
}

async function restoreIds(ids, isUndo = false) {
  if (!ids.length) return;
  try {
    const r = await api.post('/api/trash/restore', { ids });
    if (r.errors.length) toast(`No se pudieron restaurar ${r.errors.length}: ${r.errors[0].error}`);
    else toast(isUndo ? 'Hecho, se ha deshecho' : `${plural(r.restored.length, 'elemento restaurado', 'elementos restaurados')} a su carpeta`);
    state.grid?.clearSel();
    await refreshAll();
    return r;
  } catch (e) { toast('Error al restaurar: ' + e.message); }
}

/* ================================================================ Viewer */
const viewer = {
  el: $('#viewer'),
  open(grid, i) {
    this.grid = grid;
    this.trash = !!grid.opts.trash;
    this.list = grid.flat.slice();
    this.i = i;
    this.el.hidden = false;
    this.el.classList.toggle('in-trash', this.trash);
    $('#v-restore').hidden = !this.trash;
    $('#v-delete').hidden = this.trash;
    $('#v-move').hidden = this.trash;
    // each opening has its own history entry, so an old one (e.g. after a reload) is never mistaken for it
    this.hist = Date.now();
    history.pushState({ viewer: this.hist }, '');
    this.poke();
    this.show();
  },
  isOpen() { return !this.el.hidden; },
  close() { if (history.state?.viewer === this.hist) history.back(); else this.hide(); },
  hide() {
    if (this.el.hidden) return;
    const v = $('#v-video');
    v.pause(); v.removeAttribute('src'); v.load();
    $('#v-img').removeAttribute('src');
    $('#v-low').removeAttribute('src');
    document.querySelectorAll('.v-side img').forEach((i) => i.removeAttribute('src'));
    this.resetSwipe?.();
    this.el.hidden = true;
    // leave the grid at the photo that was being viewed
    const it = this.list[this.i];
    const gi = it ? this.grid.index.get(it[0]) : null;
    if (gi != null) {
      const y = this.grid.posOf(gi);
      const sc = this.grid.scroller;
      if (y < sc.scrollTop + 40 || y > sc.scrollTop + sc.clientHeight - 120) sc.scrollTop = y - sc.clientHeight / 3;
    }
  },
  /** Is there an item in that direction (1 = next, -1 = previous)? */
  has(d) { const n = this.i + d; return n >= 0 && n < this.list.length; },
  go(d) {
    if (!this.has(d)) return;
    this.i += d;
    this.show();
  },
  /** Neighbours beside the current item, ready to slide in: thumbnail first, then the full view. */
  fillSides() {
    for (const [sel, d] of [['#v-prev-slide', -1], ['#v-next-slide', 1]]) {
      const [low, hi] = document.querySelectorAll(sel + ' img');
      const n = this.list[this.i + d];
      if (!n) { low.removeAttribute('src'); hi.removeAttribute('src'); continue; }
      low.src = thumbUrl(n[0]);
      if (n[1]) hi.removeAttribute('src'); // video: its thumbnail is enough
      else hi.src = '/view/' + n[0];
    }
  },
  show() {
    const it = this.list[this.i];
    if (!it) return this.close();
    const [id, isVideo, taken] = it;
    const token = (this.token = Symbol());
    const img = $('#v-img'), low = $('#v-low'), vid = $('#v-video');
    $('#v-error').hidden = true;
    this.el.classList.toggle('is-video', !!isVideo);
    const d = new Date(taken);
    $('#v-date').textContent = cap(fmtLong.format(d)) + ' · ' + fmtTime.format(d);
    $('#v-name').textContent = '';
    $('#v-prev').style.visibility = this.i > 0 ? '' : 'hidden';
    $('#v-next').style.visibility = this.i < this.list.length - 1 ? '' : 'hidden';

    if (isVideo) {
      img.hidden = true; low.hidden = true;
      img.removeAttribute('src');
      vid.hidden = false;
      vid.poster = thumbUrl(id);
      vid.src = '/media/' + id;
      vid.play().catch(() => {});
    } else {
      vid.pause(); vid.removeAttribute('src'); vid.removeAttribute('poster'); vid.load();
      vid.hidden = true;
      // The thumbnail (same aspect ratio as the photo) stands in while the full image
      // loads; once the full image is painted, the stand-in is removed.
      low.hidden = false; img.hidden = false;
      img.classList.remove('ok');
      clearTimeout(this.lowT);
      low.src = thumbUrl(id);
      img.onload = () => {
        img.decode().catch(() => {}).then(() => {
          if (this.token !== token) return;
          img.classList.add('ok');
          this.lowT = setTimeout(() => { if (this.token === token) low.hidden = true; }, 200);
        });
      };
      img.src = '/view/' + id;
      // already loaded beside it (after a swipe): show it at once, with no blurry step
      if (img.complete && img.naturalWidth) { img.classList.add('ok'); low.hidden = true; }
    }
    this.fillSides();
    api.get('/api/item/' + id).then((info) => {
      if (this.token !== token) return;
      this.info = info;
      $('#v-name').textContent = info.name;
      this.renderInfo();
    }).catch(() => {});
  },
  renderInfo() {
    const box = $('#v-info');
    if (box.hidden || !this.info) return;
    const i = this.info;
    box.textContent = '';
    box.append(el('h3', '', 'Información'));
    const dl = el('dl');
    const row = (k, v) => { const w = el('div'); w.append(el('dt', '', k)); const dd = el('dd'); typeof v === 'string' ? (dd.textContent = v) : dd.append(v); w.append(dd); dl.append(w); };
    const d = new Date(i.taken);
    row('Fecha', cap(fmtLong.format(d)) + ' · ' + fmtTime.format(d));
    row('Archivo', i.name);
    row('Carpeta', i.folder);
    row('Tamaño', fmtSize(i.size));
    const img = $('#v-img');
    if (i.type === 'image' && img.naturalWidth) row('Dimensiones', `${img.naturalWidth} × ${img.naturalHeight}`);
    const vid = $('#v-video');
    if (i.type === 'video' && vid.videoWidth) row('Vídeo', `${vid.videoWidth} × ${vid.videoHeight} · ${Math.round(vid.duration)} s`);
    if (i.category) { const a = el('a', '', i.category.name); a.href = '#/categoria/' + i.category.id; a.onclick = () => this.hide(); row('Categoría', a); }
    if (i.deletedAt) row('Movido a la papelera', fmtDay.format(new Date(i.deletedAt)));
    box.append(dl);
  },
  toggleInfo() {
    const box = $('#v-info');
    box.hidden = !box.hidden;
    this.el.classList.toggle('has-info', !box.hidden);
    this.renderInfo();
  },
  async remove() {
    const it = this.list[this.i];
    if (!it) return;
    const fn = this.trash ? restoreIds : trashIds;
    const r = await fn([it[0]]);
    if (!r) return;
    this.list.splice(this.i, 1);
    if (!this.list.length) return this.close();
    if (this.i >= this.list.length) this.i = this.list.length - 1;
    this.show();
  },
  move() {
    const it = this.list[this.i];
    if (!it || this.trash) return;
    moveDialog.open([it[0]], () => {
      this.list.splice(this.i, 1);
      if (!this.list.length) return this.close();
      if (this.i >= this.list.length) this.i = this.list.length - 1;
      this.show();
    });
  },
  poke() {
    this.el.classList.remove('idle');
    clearTimeout(this.idleT);
    this.idleT = setTimeout(() => { if (!this.el.hidden && $('#v-info').hidden) this.el.classList.add('idle'); }, 2800);
  },
};

(function setupViewer() {
  const v = viewer.el;
  $('#v-close').onclick = () => viewer.close();
  $('#v-prev').onclick = () => viewer.go(-1);
  $('#v-next').onclick = () => viewer.go(1);
  $('#v-info-btn').onclick = () => viewer.toggleInfo();
  $('#v-delete').onclick = () => viewer.remove();
  $('#v-restore').onclick = () => viewer.remove();
  $('#v-reveal').onclick = () => { const it = viewer.list[viewer.i]; if (it) api.post('/api/open', { reveal: it[0] }); };
  $('#v-open-ext').onclick = () => { const it = viewer.list[viewer.i]; if (it) api.post('/api/open', { id: it[0] }); };
  $('#v-video').addEventListener('error', () => { if ($('#v-video').getAttribute('src')) $('#v-error').hidden = false; });
  $('#v-video').addEventListener('loadedmetadata', () => viewer.renderInfo());
  $('#v-img').addEventListener('load', () => viewer.renderInfo());
  v.addEventListener('pointermove', (e) => { if (e.pointerType === 'mouse') viewer.poke(); });
  setupSwipe();
})();

/**
 * Touch gestures in the viewer.
 * - Sideways: the photo follows the finger 1:1 with its neighbour beside it; on release it
 *   finishes at the speed of the flick, or snaps back if the swipe was too short.
 * - Down: the photo follows the finger and the background fades; far or fast enough closes.
 * - Tap: shows or hides the controls.
 */
function setupSwipe() {
  const GAP = 16; // px between slides, as in the CSS
  const v = viewer.el;
  const stage = $('#v-stage');
  const track = $('#v-track');
  const EASE = 'cubic-bezier(.22, .61, .36, 1)';
  let g = null; // the gesture in progress
  let settling = null; // { x, timer, done } while the track animates after a release
  const pointers = new Set();

  const setX = (x) => { track.style.transform = x ? `translate3d(${x}px, 0, 0)` : ''; };
  const animate = (transform, ms, done) => {
    track.style.transition = `transform ${ms}ms ${EASE}`;
    track.style.transform = transform;
    return setTimeout(() => { track.style.transition = ''; done(); }, ms);
  };
  /** Current horizontal offset of the track, also mid-animation. */
  const currentX = () => new DOMMatrixReadOnly(getComputedStyle(track).transform).m41;
  const velocity = (samples) => {
    const last = samples[samples.length - 1];
    const first = samples.find((s) => last.t - s.t <= 100) || samples[0];
    return last.t > first.t ? (last.p - first.p) / (last.t - first.t) : 0; // px per ms
  };

  stage.addEventListener('pointerdown', (e) => {
    if (e.pointerType === 'mouse') return;
    pointers.add(e.pointerId);
    if (pointers.size > 1) { cancel(); return; } // a second finger (pinch) is not a swipe
    if (e.target.closest('button')) return;
    // leave the bottom of a video to its own controls (seek bar, volume…)
    if (e.target.tagName === 'VIDEO' && e.clientY > stage.getBoundingClientRect().bottom - 90) return;
    let base = 0;
    if (settling) {
      // caught mid-animation: carry on from where the photo is now
      clearTimeout(settling.timer);
      base = currentX();
      track.style.transition = '';
      setX(base);
      settling = null;
    }
    g = { id: e.pointerId, x0: e.clientX, y0: e.clientY, t0: performance.now(), base, axis: base ? 'x' : null, samples: [] };
    try { stage.setPointerCapture(e.pointerId); } catch { /* the pointer is already gone */ }
  });

  stage.addEventListener('pointermove', (e) => {
    if (!g || e.pointerId !== g.id) return;
    const dx = e.clientX - g.x0, dy = e.clientY - g.y0;
    if (!g.axis) {
      if (Math.hypot(dx, dy) < 10) return;
      g.axis = Math.abs(dx) > Math.abs(dy) ? 'x' : dy > 0 ? 'y' : 'none';
      if (g.axis === 'y') v.classList.add('drag-down');
    }
    const t = performance.now();
    if (g.axis === 'x') {
      let x = g.base + dx;
      // nothing on that side: resist like a rubber band instead of stopping dead
      if ((x < 0 && !viewer.has(1)) || (x > 0 && !viewer.has(-1))) x *= 0.3;
      g.samples.push({ t, p: x });
      setX(x);
    } else if (g.axis === 'y') {
      const y = Math.max(0, dy);
      const k = Math.min(1, y / (stage.clientHeight * 0.7));
      g.samples.push({ t, p: y });
      track.style.transform = `translate3d(${dx * 0.4}px, ${y}px, 0) scale(${1 - k * 0.25})`;
      v.style.backgroundColor = `rgba(0, 0, 0, ${1 - k * 0.85})`;
    }
  });

  const release = (e) => {
    pointers.delete(e.pointerId);
    if (!g || e.pointerId !== g.id) return;
    const gesture = g;
    g = null;
    const w = stage.clientWidth + GAP;
    if (gesture.axis === 'x') {
      const x = gesture.samples.length ? gesture.samples[gesture.samples.length - 1].p : gesture.base;
      const vx = gesture.samples.length > 1 ? velocity(gesture.samples) : 0;
      // a flick counts even if short; otherwise it has to be dragged a fair way
      let dir = Math.abs(vx) > 0.35 ? (vx < 0 ? 1 : -1) : Math.abs(x) > w * 0.22 ? (x < 0 ? 1 : -1) : 0;
      if (dir && !viewer.has(dir)) dir = 0;
      const target = -dir * w;
      const ms = dir ? Math.round(Math.min(320, Math.max(160, Math.abs(target - x) / Math.max(Math.abs(vx), 0.8)))) : 200;
      settling = { timer: animate(`translate3d(${target}px, 0, 0)`, ms, () => {
        settling = null;
        setX(0);
        if (dir) viewer.go(dir);
      }) };
    } else if (gesture.axis === 'y') {
      const y = gesture.samples.length ? gesture.samples[gesture.samples.length - 1].p : 0;
      const vy = gesture.samples.length > 1 ? velocity(gesture.samples) : 0;
      if (y > stage.clientHeight * 0.18 || vy > 0.5) {
        v.style.transition = 'background-color .18s';
        v.style.backgroundColor = 'rgba(0, 0, 0, 0)';
        animate(`translate3d(0, ${stage.clientHeight * 0.6}px, 0) scale(.7)`, 180, () => { resetDrag(); viewer.close(); });
      } else {
        v.style.transition = 'background-color .2s';
        v.style.backgroundColor = '';
        animate('', 200, resetDrag);
      }
    } else if (!gesture.axis && e.type === 'pointerup' && performance.now() - gesture.t0 < 300 && e.target.tagName !== 'VIDEO') {
      v.classList.toggle('idle');
    }
  };
  function resetDrag() {
    v.classList.remove('drag-down');
    v.style.transition = '';
    v.style.backgroundColor = '';
    track.style.transition = '';
    setX(0);
  }
  function cancel() {
    if (!g) return;
    const axis = g.axis;
    g = null;
    if (axis === 'y') { v.style.backgroundColor = ''; animate('', 200, resetDrag); }
    else if (axis === 'x') animate('', 200, () => setX(0));
  }
  stage.addEventListener('pointerup', release);
  stage.addEventListener('pointercancel', release);
  viewer.resetSwipe = () => {
    if (settling) clearTimeout(settling.timer);
    settling = null;
    g = null;
    pointers.clear();
    resetDrag();
  };
}

/* ================================================================ Other devices (QR) */
async function openRemote() {
  $('#modal').hidden = false;
  $('#remote-copy').hidden = true;
  const list = $('#remote-list');
  list.innerHTML = '<div class="remote"><div class="spinner"></div></div>';
  try {
    const r = await api.get('/api/remote');
    list.textContent = '';
    $('#lan-toggle').checked = r.lan;
    $('#remote-help').hidden = !r.lan;
    $('#remote-off').hidden = r.lan;
    if (!r.lan) return;
    if (!r.urls.length) { list.append(el('p', 'remote', 'No se ha encontrado ninguna conexión wifi o de red en este PC.')); return; }
    state.remoteUrl = r.urls[0].url;
    $('#remote-copy').hidden = false;
    for (const u of r.urls.slice(0, 2)) {
      const box = el('div', 'remote');
      const img = new Image();
      img.src = u.qr;
      img.alt = 'Código QR';
      box.append(img, el('div', 'muted small', u.name), el('code', '', u.url));
      list.append(box);
    }
  } catch (e) { list.textContent = 'Error: ' + e.message; }
}

/* ================================================================ Side index (years and months) */
// On the PC it stays open beside the photos; on phones it slides over them and closes after a pick.
const index = {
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

/** Copies the link with the key, to paste into the other PC's browser. */
async function copyRemoteLink() {
  const url = state.remoteUrl;
  if (!url) return;
  try { await navigator.clipboard.writeText(url); }
  catch {
    const t = el('textarea'); t.value = url; document.body.append(t); t.select();
    document.execCommand('copy'); t.remove();
  }
  toast('Enlace copiado. Pégalo en el navegador del otro PC o envíatelo.');
}

/* ================================================================ Move to a category */
const moveDialog = {
  /** Opens the dialog to choose where to move `ids`. `done` is called if they are moved. */
  open(ids, done) {
    if (!ids.length || !state.lib) return;
    this.ids = ids;
    this.done = done;
    this.hiddenOpen = false;
    $('#mv-title').textContent = `Mover ${plural(ids.length, 'elemento', 'elementos')} a…`;
    $('#mv-form').hidden = true;
    $('#mv-error').textContent = '';
    $('#mv-name').value = '';
    this.setKind('event');
    this.render();
    $('#move-dialog').hidden = false;
    $('#move-dialog').classList.remove('busy');
  },
  close() { $('#move-dialog').hidden = true; },
  isOpen() { return !$('#move-dialog').hidden; },
  setKind(k) {
    this.kind = k;
    document.querySelectorAll('#mv-kind button').forEach((b) => b.classList.toggle('on', b.dataset.k === k));
    $('#mv-kind-help').textContent = k === 'event'
      ? 'Se guarda dentro de su año, como un viaje o una celebración.'
      : 'Una carpeta aparte, sin fecha (por ejemplo, Favoritas).';
  },
  render() {
    const list = $('#mv-list');
    list.textContent = '';
    const here = state.view === 'category' ? state.catId : null;
    const row = (cls, iconName, cover, name, note, onClick) => {
      const b = el('button', 'mv-row ' + cls);
      const pic = el('span', 'mv-pic');
      if (cover) { const img = new Image(); img.alt = ''; img.loading = 'lazy'; img.src = thumbUrl(cover); pic.append(img); }
      else pic.append(icon(iconName));
      const txt = el('span', 'mv-txt');
      txt.append(el('b', '', name));
      if (note) txt.append(el('small', '', note));
      b.append(pic, txt);
      b.onclick = onClick;
      return b;
    };
    if (here) list.append(row('out', 'photos', null, 'Fotos y vídeos', 'Sacar de la categoría y volver a la cronología', () => this.send({ target: 'timeline' }, 'Fotos y vídeos')));
    list.append(row('new', 'plus', null, 'Nueva categoría', 'Crear una y mover aquí', () => {
      $('#mv-form').hidden = false;
      $('#mv-name').focus();
    }));
    const cats = state.lib.categories.filter((c) => c.id !== here);
    const visible = cats.filter((c) => !c.hidden);
    const hidden = cats.filter((c) => c.hidden);
    if (visible.length) list.append(el('h4', '', 'Categorías'));
    for (const c of visible) list.append(row('', '', c.cover, c.name, c.note, () => this.send({ target: c.id }, c.name)));
    if (hidden.length) {
      const t = el('button', 'mv-hidden' + (this.hiddenOpen ? ' open' : ''));
      t.append(icon('next'), el('span', '', 'Ocultas'), el('em', '', String(hidden.length)));
      t.onclick = () => { this.hiddenOpen = !this.hiddenOpen; this.render(); };
      list.append(t);
      // collapsed: their covers do not even load until opened
      if (this.hiddenOpen) for (const c of hidden) list.append(row('', '', c.cover, c.name, c.note, () => this.send({ target: c.id }, c.name)));
    }
  },
  async send(body, name) {
    const box = $('#move-dialog');
    if (box.classList.contains('busy')) return;
    box.classList.add('busy');
    $('#mv-error').textContent = '';
    try {
      const r = await api.post('/api/move', { ids: this.ids, ...body });
      this.close();
      const dest = r.category?.name || name;
      const n = r.moved;
      if (r.errors.length) toast(`No se pudieron mover ${r.errors.length}: ${r.errors[0].error}`);
      else toast(body.target === 'timeline'
        ? `${plural(n, 'elemento devuelto', 'elementos devueltos')} a Fotos y vídeos`
        : `${plural(n, 'elemento movido', 'elementos movidos')} a ${dest}`, 'Deshacer', () => undoMove(r.undo));
      state.grid?.clearSel();
      await refreshAll();
      this.done?.(r);
    } catch (e) {
      if (body.newName != null) $('#mv-error').textContent = e.message;
      else { this.close(); toast('No se ha podido mover: ' + e.message); }
    } finally {
      box.classList.remove('busy');
    }
  },
  create() {
    this.send({ newName: $('#mv-name').value.trim(), newKind: this.kind }, $('#mv-name').value.trim());
  },
};

async function undoMove(undo) {
  try {
    const r = await api.post('/api/move/undo', { undo });
    toast(r.errors.length ? `No se pudieron devolver ${r.errors.length}` : 'Hecho, se ha deshecho');
    await refreshAll();
  } catch (e) { toast('No se ha podido deshacer: ' + e.message); }
}

/** Move the selection. */
function moveSelection() {
  if (state.view === 'trash' || !state.grid?.sel.size) return;
  moveDialog.open([...state.grid.sel]);
}
function takeOutSelection() {
  if (state.view !== 'category' || !state.grid?.sel.size) return;
  moveDialog.ids = [...state.grid.sel];
  moveDialog.done = null;
  moveDialog.send({ target: 'timeline' }, 'Fotos y vídeos');
}

/* ================================================================ Toast */
let toastT = 0;
function toast(text, action, fn) {
  const t = $('#toast');
  $('#toast-text').textContent = text;
  const b = $('#toast-action');
  b.textContent = action || '';
  b.onclick = () => { t.hidden = true; fn?.(); };
  t.hidden = false;
  clearTimeout(toastT);
  toastT = setTimeout(() => { t.hidden = true; }, action ? 7000 : 3500);
}

/* ================================================================ Startup */
function setup() {
  $('#sel-clear').onclick = () => state.grid?.clearSel();
  $('#filter').addEventListener('click', (e) => {
    const b = e.target.closest('button[data-f]');
    if (!b || b.dataset.f === state.filter) return;
    state.filter = b.dataset.f;
    document.querySelectorAll('#filter button').forEach((x) => x.classList.toggle('on', x === b));
    state.grid?.clearSel();
    Object.values(state.grids).forEach((g) => g.refilter());
    updateTitle();
  });
  $('#sel-trash').onclick = () => state.grid && trashIds([...state.grid.sel]);
  $('#sel-restore').onclick = () => state.grid && restoreIds([...state.grid.sel]);
  $('#sel-move').onclick = moveSelection;
  $('#sel-out').onclick = takeOutSelection;
  $('#mv-close').onclick = () => moveDialog.close();
  $('#move-dialog').onclick = (e) => { if (e.target.id === 'move-dialog') moveDialog.close(); };
  $('#mv-kind').onclick = (e) => { const b = e.target.closest('button[data-k]'); if (b) moveDialog.setKind(b.dataset.k); };
  $('#mv-form').onsubmit = (e) => { e.preventDefault(); moveDialog.create(); };
  $('#v-move').onclick = () => viewer.move();
  $('#remote-copy').onclick = copyRemoteLink;
  $('#lan-toggle').onchange = async (e) => {
    const on = e.target.checked;
    e.target.disabled = true;
    try { await api.post('/api/lan', { on }); } catch (err) { toast(err.message); }
    e.target.disabled = false;
    openRemote();
  };
  addEventListener('resize', () => index.apply());
  $('#btn-back').onclick = () => { location.hash = '#/categorias'; };
  $('#btn-remote').onclick = openRemote;
  $('#btn-index').onclick = () => index.toggle();
  $('#index-close').onclick = () => index.close();
  $('#index-scrim').onclick = () => index.close();
  // on the PC the index starts open (unless it was closed)
  index.open = innerWidth > 900 && localStorage.getItem('galeria.index') !== '0';
  $('#btn-remote-top').onclick = openRemote;
  $('#btn-folder').onclick = chooseFolder;
  $('#btn-welcome-folder').onclick = chooseFolder;
  $('#modal-close').onclick = () => { $('#modal').hidden = true; };
  $('#modal').onclick = (e) => { if (e.target.id === 'modal') $('#modal').hidden = true; };
  $('#btn-open-trash').onclick = () => api.post('/api/open', { what: 'trash' });
  $('#btn-rescan').onclick = async () => {
    const b = $('#btn-rescan');
    b.classList.add('spinning');
    try { await api.post('/api/rescan'); state.catId = state.view === 'category' ? state.catId : null; await refreshAll(); toast('Biblioteca actualizada'); }
    catch (e) { toast('Error: ' + e.message); }
    b.classList.remove('spinning');
  };

  window.addEventListener('hashchange', route);
  window.addEventListener('popstate', () => {
    if (index.open && !index.docked() && !history.state?.index) index.close(true);
    if (viewer.isOpen() && history.state?.viewer !== viewer.hist) viewer.hide();
  });

  document.addEventListener('keydown', (e) => {
    if (e.target.matches('input, textarea')) return;
    // F11: full screen for the app's window (PC only)
    if (e.key === 'F11' && state.local) { e.preventDefault(); api.post('/api/window', { action: 'fullscreen' }).catch(() => {}); return; }
    if (!$('#modal').hidden) { if (e.key === 'Escape') $('#modal').hidden = true; return; }
    if (moveDialog.isOpen()) { if (e.key === 'Escape') moveDialog.close(); return; }
    if (index.open && !index.docked() && e.key === 'Escape') { index.close(); return; }
    if (viewer.isOpen()) {
      if (e.key === 'ArrowRight') viewer.go(1);
      else if (e.key === 'ArrowLeft') viewer.go(-1);
      else if (e.key === 'Escape') viewer.close();
      else if (e.key === 'Delete') viewer.remove();
      else if (e.key === 'i' || e.key === 'I') viewer.toggleInfo();
      else if ((e.key === 'm' || e.key === 'M') && !viewer.trash) viewer.move();
      else return;
      e.preventDefault();
      return;
    }
    if (e.key === 'Escape') state.grid?.clearSel();
    else if (e.key === 'Delete' && state.grid?.sel.size && state.view !== 'trash') trashIds([...state.grid.sel]);
    else if ((e.key === 'm' || e.key === 'M') && state.grid?.sel.size) moveSelection();
  });
}

setup();
loadLibrary().then((ok) => ok && route()).catch((e) => {
  $('#loading').innerHTML = '';
  $('#loading').append(el('p', '', 'No se ha podido leer la biblioteca: ' + e.message));
});
