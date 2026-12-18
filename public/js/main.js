/* Startup: wires the buttons and keys, then loads the library. */
import { api } from './api.js';
import { moveDialog, moveSelection, takeOutSelection } from './move-dialog.js';
import { copyRemoteLink, newKey, openRemote } from './remote.js';
import { index } from './side-index.js';
import { state } from './state.js';
import { toast } from './toast.js';
import { updateDialog } from './update.js';
import { $, el } from './util.js';
import { setupViewer, viewer } from './viewer.js';
import { chooseFolder, loadLibrary, refreshAll, restoreIds, route, trashIds, updateTitle } from './views.js';

/* ================================================================ Startup */
function setup() {
  setupViewer();
  updateDialog.setup();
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
  $('#remote-new-key').onclick = newKey;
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
    if (updateDialog.isOpen()) { if (e.key === 'Escape') updateDialog.close(); return; }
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
