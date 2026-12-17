/* The full-screen viewer and its touch gestures. */
import { api } from './api.js';
import { moveDialog } from './move-dialog.js';
import { $, cap, el, fmtDay, fmtLong, fmtSize, fmtTime, thumbUrl } from './util.js';
import { restoreIds, trashIds } from './views.js';

/* ================================================================ Viewer */
export const viewer = {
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

export function setupViewer() {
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
}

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
