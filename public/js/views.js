/* The views (photos, categories, a category, trash), routing, selection and the trash actions. */
import { api } from './api.js';
import { Grid } from './grid.js';
import { categorySections, timelineSections, trashSections } from './sections.js';
import { index } from './side-index.js';
import { state } from './state.js';
import { toast } from './toast.js';
import { $, el, icon, nf, plural, thumbUrl } from './util.js';
import { viewer } from './viewer.js';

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

export async function loadLibrary() {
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
export async function chooseFolder() {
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

export function updateTitle() {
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
export async function route() {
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
export function updateSelectionBar() {
  const n = state.grid ? state.grid.sel.size : 0;
  document.body.classList.toggle('selecting', n > 0);
  $('#sel-count').textContent = plural(n, 'seleccionado', 'seleccionados');
}

export async function refreshAll() {
  await loadLibrary();
  if (state.catId && state.view === 'category') await loadCategory(state.catId, true).catch(() => { location.hash = '#/categorias'; });
  else state.catId = null;
  if (state.view === 'trash') await loadTrash(true);
  else {
    const t = await api.get('/api/trash').catch(() => null);
    if (t) { state.trashCount = t.items.length; $('#trash-count').textContent = t.items.length ? nf.format(t.items.length) : ''; }
  }
}

export async function trashIds(ids) {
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

export async function restoreIds(ids, isUndo = false) {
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
