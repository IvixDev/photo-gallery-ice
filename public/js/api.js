/* Talking to the local server. */

export const api = {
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
