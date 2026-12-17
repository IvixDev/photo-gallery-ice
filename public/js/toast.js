/* The small message at the bottom, with an optional action. */
import { $ } from './util.js';

/* ================================================================ Toast */
let toastT = 0;
export function toast(text, action, fn) {
  const t = $('#toast');
  $('#toast-text').textContent = text;
  const b = $('#toast-action');
  b.textContent = action || '';
  b.onclick = () => { t.hidden = true; fn?.(); };
  t.hidden = false;
  clearTimeout(toastT);
  toastT = setTimeout(() => { t.hidden = true; }, action ? 7000 : 3500);
}
