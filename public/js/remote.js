/* "Ver en otro dispositivo": network access, QR codes, the link and the key. */
import { api } from './api.js';
import { state } from './state.js';
import { toast } from './toast.js';
import { $, el } from './util.js';

/* ================================================================ Other devices (QR) */
export async function openRemote() {
  $('#modal').hidden = false;
  $('#remote-actions').hidden = true;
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
    $('#remote-actions').hidden = false;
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

/** Copies the link with the key, to paste into the other PC's browser. */
export async function copyRemoteLink() {
  const url = state.remoteUrl;
  if (!url) return;
  try { await navigator.clipboard.writeText(url); }
  catch {
    const t = el('textarea'); t.value = url; document.body.append(t); t.select();
    document.execCommand('copy'); t.remove();
  }
  toast('Enlace copiado. Pégalo en el navegador del otro PC o envíatelo.');
}

/** A new key: every device that had come in has to scan the new code. */
export async function newKey() {
  try {
    await api.post('/api/key/new');
    await openRemote();
    toast('Clave cambiada. Los demás dispositivos tendrán que escanear el código nuevo.');
  } catch (e) { toast('No se ha podido cambiar la clave: ' + e.message); }
}
