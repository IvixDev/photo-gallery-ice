/* "Buscar actualizaciones": looks for a newer version, installs it and follows the restart. PC only. */
import { api } from './api.js';
import { $, fmtSize } from './util.js';

let timer = 0;
const POLL = 400;

const isOpen = () => !$('#update-dialog').hidden;
const wait = (ms) => new Promise((r) => { timer = setTimeout(r, ms); });

function show(s) {
  const is = (...p) => p.includes(s.phase);
  const part = s.size ? Math.min(1, s.downloaded / s.size) : 0;
  $('#up-busy').hidden = !is('checking', 'restarting');
  $('#up-progress').hidden = !is('downloading');
  $('#up-progress').value = part;
  $('#up-note').hidden = !is('available', 'downloading');
  $('#up-install').hidden = !(is('available') || (is('failed') && s.latest));
  $('#up-page').hidden = !s.latest || is('restarting');
  $('#up-retry').hidden = !is('latest', 'failed');
  $('#up-text').textContent = {
    checking: 'Buscando una versión nueva…',
    latest: `Tienes la última versión (${s.current}).`,
    available: `Hay una versión nueva: ${s.latest} (${fmtSize(s.size)}). Tienes la ${s.current}.`,
    downloading: `Descargando la versión ${s.latest}… ${Math.floor(part * 100)} %`,
    restarting: `Instalada la versión ${s.latest}. Reiniciando la Galería…`,
    failed: s.error,
  }[s.phase] || '';
}

/** Follows a download until it ends, and the restart until the new version answers. */
async function follow(s) {
  clearTimeout(timer);
  const target = s.latest;
  while (s.phase === 'downloading' || s.phase === 'restarting') {
    show(s);
    await wait(POLL);
    try { s = await api.get('/api/update'); }
    catch { s = { ...s, phase: 'restarting' }; } // closed: it is starting again
    if (s.current === target) { location.reload(); return; }
  }
  show(s);
}

async function check() {
  show({ phase: 'checking' });
  try { show(await api.post('/api/update/check')); }
  catch (e) { show({ phase: 'failed', error: 'No se ha podido buscar: ' + e.message }); }
}

async function install() {
  try { await follow(await api.post('/api/update/install')); }
  catch (e) { show({ phase: 'failed', error: 'No se ha podido actualizar: ' + e.message }); }
}

export const updateDialog = {
  isOpen,
  async open() {
    $('#update-dialog').hidden = false;
    $('#up-close').focus();
    show({ phase: 'checking' });
    const s = await api.get('/api/update').catch(() => null);
    // closed and opened again during a download: carry on with it
    if (s && ['downloading', 'restarting'].includes(s.phase)) await follow(s);
    else await check();
  },
  close() { $('#update-dialog').hidden = true; },
  setup() {
    $('#btn-update').onclick = () => this.open();
    $('#up-close').onclick = () => this.close();
    $('#update-dialog').onclick = (e) => { if (e.target.id === 'update-dialog') this.close(); };
    $('#up-install').onclick = install;
    $('#up-retry').onclick = check;
    $('#up-page').onclick = () => api.post('/api/open', { what: 'release' }).catch(() => {});
  },
};
