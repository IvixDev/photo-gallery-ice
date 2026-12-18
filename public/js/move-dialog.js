/* Moving items to a category, or back to the timeline. */
import { api } from './api.js';
import { state } from './state.js';
import { toast } from './toast.js';
import { $, el, icon, plural, thumbUrl } from './util.js';
import { refreshAll } from './views.js';

/* ================================================================ Move to a category */
export const moveDialog = {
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
export function moveSelection() {
  if (state.view === 'trash' || !state.grid?.sel.size) return;
  moveDialog.open([...state.grid.sel]);
}
export function takeOutSelection() {
  if (state.view !== 'category' || !state.grid?.sel.size) return;
  moveDialog.ids = [...state.grid.sel];
  moveDialog.done = null;
  moveDialog.send({ target: 'timeline' }, 'Fotos y vídeos');
}
